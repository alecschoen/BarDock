//! Files dropped on the dock (Dock.cs OnDragOver/OnDrop): onto an app opens them with it, onto a stack moves them
//! into its folder, onto the Recycle Bin recycles them; folders dropped right of the divider become stacks, in a gap
//! that opens for them under "Keep “Documents” in the Dock".
//!
//! The window's IDropTarget is a small COM object made with the windows crate's `implement`.

use std::cell::RefCell;
use std::time::Instant;

use windows::core::implement;
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Ole::*;
use windows::Win32::System::SystemServices::{MK_SHIFT, MODIFIERKEYS_FLAGS};
use windows::Win32::UI::Shell::*;

use super::files::{self, same_path};
use super::items::{stack_of, sync_others};
use super::{change_settings, Dock, Kind, DOCKS, GAP};
use crate::settings::StackFolder;
use crate::ui;

thread_local! {
    /// The files being dragged over a dock (read once, when the drag comes in).
    static FILES: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// A dock window's drop target: COM keeps it alive while the window is registered.
#[implement(IDropTarget)]
struct Target { id: u32 }

/// The paths in a drag's data (CF_HDROP), if it carries files.
fn files_of(data: Option<&IDataObject>) -> Vec<String> {
    let Some(data) = data else { return Vec::new() };
    let fmt = FORMATETC { cfFormat: CF_HDROP.0, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
    // SAFETY: a TYMED_HGLOBAL medium for CF_HDROP holds an HDROP, which DragQueryFileW reads; each name goes into
    // a buffer one longer than its length, and the medium is released once, at the end.
    unsafe {
        let Ok(mut med) = data.GetData(&fmt) else { return Vec::new() };
        let drop = HDROP(med.u.hGlobal.0);
        let n = DragQueryFileW(drop, u32::MAX, None);
        let mut out = Vec::new();
        for i in 0..n {
            let len = DragQueryFileW(drop, i, None) as usize;
            let mut buf = vec![0u16; len + 1];
            let got = DragQueryFileW(drop, i, Some(&mut buf)) as usize;
            out.push(String::from_utf16_lossy(&buf[..got.min(len)]));
        }
        ReleaseStgMedium(&mut med);
        out
    }
}

/// Run `f` on the dock now (a drag waits for its answer); None while the docks are busy.
fn now<R>(id: u32, f: impl FnOnce(&mut Dock) -> R) -> Option<R> {
    DOCKS.with(|d| d.try_borrow_mut().ok().and_then(|mut docks| docks.iter_mut().find(|d| d.id == id).map(f)))
}

fn at(d: &Dock, pt: POINTL) -> (f32, f32) { ((pt.x - d.win.left) as f32 / d.scale, (pt.y - d.win.top) as f32 / d.scale) }

/// Tell Windows what a drop here would do.
fn answer(effect: *mut DROPEFFECT, e: DROPEFFECT) {
    // SAFETY: OLE passes a pointer to its DWORD for the answer (checked for null in case another caller doesn't).
    if !effect.is_null() { unsafe { *effect = e } }
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(&self, data: Option<&IDataObject>, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        let f = files_of(data);
        FILES.with(|x| *x.borrow_mut() = f);
        self.DragOver(keys, pt, effect)
    }

    fn DragOver(&self, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        let files = FILES.with(|x| x.borrow().clone());
        let shift = keys.0 & MK_SHIFT.0 != 0;
        let pt = *pt;
        answer(effect, now(self.id, |d| { let (x, y) = at(d, pt); d.drag_over(x, y, &files, shift) }).unwrap_or(DROPEFFECT_NONE));
        Ok(())
    }

    fn DragLeave(&self) -> windows::core::Result<()> {
        FILES.with(|x| x.borrow_mut().clear());
        super::with_dock(self.id, |d| { d.drop_item = None; d.drop_stack_at = -1; d.mouse = None; d.kick(); });
        Ok(())
    }

    fn Drop(&self, data: Option<&IDataObject>, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        let files = files_of(data);
        FILES.with(|x| x.borrow_mut().clear());
        let shift = keys.0 & MK_SHIFT.0 != 0;
        let pt = *pt;
        answer(effect, now(self.id, |d| { let (x, y) = at(d, pt); d.drop_files(x, y, files, shift) }).unwrap_or(DROPEFFECT_NONE));
        Ok(())
    }
}

/// Let files be dropped on a dock's window.
pub(super) fn register(hwnd: HWND, id: u32) {
    use std::sync::Once;
    static OLE: Once = Once::new();
    // SAFETY: OLE on this (the UI) thread, once; it stays for the app's life.
    OLE.call_once(|| { let _ = unsafe { OleInitialize(None) }; });
    let target: IDropTarget = Target { id }.into();
    // SAFETY: a live window of ours; OLE holds its own reference to the target until RevokeDragDrop.
    if let Err(e) = unsafe { RegisterDragDrop(hwnd, &target) } { crate::log(&format!("dock: RegisterDragDrop failed: {e}")); }
}

pub(super) fn revoke(hwnd: HWND) {
    // SAFETY: one of our dock windows that register() gave a drop target; a window without one just gets an error.
    unsafe { let _ = RevokeDragDrop(hwnd); }
}

impl Dock {
    /// The dock icon at a point that takes dropped files (an app, a stack or the Recycle Bin).
    fn drop_target(&self, x: f32, y: f32) -> Option<String> {
        if y < self.panel_top - self.s * 0.7 { return None; }
        self.items.iter().find(|it| matches!(it.kind, Kind::App | Kind::Stack | Kind::Trash) && x >= it.x - GAP / 2.0 && x < it.x + it.size + GAP / 2.0).map(|i| i.key.clone())
    }

    /// Folders dragged to the right of the divider become stacks (except onto the Recycle Bin, or onto a stack with
    /// Shift held, which moves them into it). Where among the dock's items the gap for them opens, or -1.
    fn stack_drop_index(&self, x: f32, y: f32, files: &[String], shift: bool) -> i32 {
        if y < self.panel_top - self.s * 0.7 { return -1; }
        if !files.iter().all(|f| std::path::Path::new(f).is_dir()) { return -1; }
        let Some(sep) = self.items.iter().position(|i| i.key == "sep2") else { return -1 };
        if x < self.items[sep].x { return -1; }
        let on = self.drop_target(x, y).and_then(|k| self.item(&k).map(|i| i.kind));
        if on == Some(Kind::Trash) || (on == Some(Kind::Stack) && shift) { return -1; }
        // Only folders that aren't in the dock already.
        let st = ui::settings();
        let dl = files::downloads();
        if files.iter().all(|f| same_path(f, &dl) || st.stacks.iter().any(|x| same_path(&x.path, f))) { return -1; }
        // Between the stacks on the right, by where the mouse is (but after Downloads, which stays first there).
        let right: Vec<usize> = (0..self.items.len()).filter(|&i| self.items[i].kind == Kind::Stack && self.items[i].pin.is_none()).collect();
        let mut c = right.iter().filter(|&&i| self.items[i].x + self.items[i].size / 2.0 < x).count();
        if !right.is_empty() && self.items[right[0]].key == "downloads" { c = c.max(1); }
        (if c < right.len() { right[c] } else if let Some(&last) = right.last() { last + 1 } else { sep + 1 }) as i32
    }

    fn drag_over(&mut self, x: f32, y: f32, files: &[String], shift: bool) -> DROPEFFECT {
        self.mouse = Some((x, y));
        let at = if files.is_empty() { -1 } else { self.stack_drop_index(x, y, files, shift) };
        let mut it = if !files.is_empty() && at < 0 { self.drop_target(x, y) } else { None };
        if let Some(k) = &it {
            if let Some(i) = self.item(k) { if i.kind == Kind::App && i.exe.is_none() && i.pin.is_none() { it = None; } }
        }
        let kind = it.as_ref().and_then(|k| self.item(k)).map(|i| i.kind);
        let hover = self.tile_at(x, y);
        if hover != self.hover { self.hover = hover; }
        self.drop_item = it;
        self.drop_stack_at = at;
        self.drop_stack_name = if at >= 0 {
            if files.len() == 1 { format!("\u{201C}{}\u{201D}", files::folder_name(&files[0])) } else { format!("{} folders", files.len()) }
        } else { String::new() };
        self.kick();
        if at >= 0 { DROPEFFECT_LINK } else {
            match kind { None => DROPEFFECT_NONE, Some(Kind::Trash | Kind::Stack) => DROPEFFECT_MOVE, _ => DROPEFFECT_COPY }
        }
    }

    fn drop_files(&mut self, x: f32, y: f32, files: Vec<String>, shift: bool) -> DROPEFFECT {
        let at = if files.is_empty() { -1 } else { self.stack_drop_index(x, y, &files, shift) };
        let it = if !files.is_empty() && at < 0 { self.drop_target(x, y) } else { None };
        self.drop_item = None;
        self.drop_stack_at = -1;
        self.mouse = None;
        self.kick();
        let st = ui::settings();
        if at >= 0 {
            // Keep the folders in the dock as stacks, where the gap opened.
            let at = at as usize;
            let mut stack_at = self.items.get(at).and_then(|i| stack_of(&st, &i.key)).and_then(|x| st.stacks.iter().position(|y| y == x)).unwrap_or(st.stacks.len());
            let dl = files::downloads();
            change_settings(|s| {
                for f in &files {
                    let mut path = f.trim_end_matches('\\').to_string();
                    if path.len() == 2 && path.as_bytes()[1] == b':' { path.push('\\'); } // a drive's root
                    if same_path(&path, &dl) || s.stacks.iter().any(|x| same_path(&x.path, &path)) { continue; }
                    let i = stack_at.min(s.stacks.len());
                    s.stacks.insert(i, StackFolder { path, ..Default::default() });
                    stack_at += 1;
                }
            });
            self.drop_gap.target = 0.0;
            self.drop_gap.snap(); // the new stack takes the gap's place
            self.items_key.clear();
            self.on_hub_changed();
            self.check_newest();
            sync_others(self.id);
            return DROPEFFECT_LINK;
        }
        let Some(key) = it else { return DROPEFFECT_NONE };
        let Some(item) = self.item(&key) else { return DROPEFFECT_NONE };
        let e = match item.kind {
            Kind::Trash => {
                // Recycled on a thread of its own, after this returns. "Copy" tells the app the files came from that
                // there's nothing for it to delete (a "move" answer lets a source delete what was moved; here that
                // would race the Recycle Bin).
                let id = self.id;
                files::recycle(files, move || super::with_dock(id, |d| d.check_bin()));
                DROPEFFECT_COPY
            }
            Kind::Stack => {
                // Into the folder, like dropping on it in Explorer. Windows shows the progress and any questions.
                let Some(folder) = item.folder.clone() else { return DROPEFFECT_NONE };
                files::move_into(files, folder);
                if let Some(i) = self.item_mut(&key) { i.bounce_start = Some(Instant::now()); }
                DROPEFFECT_MOVE
            }
            _ => {
                let exe = item.exe.clone().or_else(|| item.pin.as_ref().map(|p| files::target(&p.path).unwrap_or_else(|| p.path.clone())));
                let Some(exe) = exe else { return DROPEFFECT_NONE };
                let args = files.iter().map(|f| format!("\"{f}\"")).collect::<Vec<_>>().join(" ");
                files::launch(&exe, Some(&args));
                if let Some(i) = self.item_mut(&key) { i.bounce_start = Some(Instant::now()); }
                DROPEFFECT_COPY
            }
        };
        e
    }
}
