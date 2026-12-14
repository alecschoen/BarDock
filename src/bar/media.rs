//! What is playing right now (MediaWatcher.cs), from the Windows media controls the volume flyout uses, plus
//! play/pause, next, previous and seek. Windows calls in on its own threads; everything is brought over to the UI
//! thread (`rt::post`). Reading a song's details and its cover happens on a worker thread, so a slow player never
//! holds up the bar.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use windows::Foundation::TypedEventHandler;
use windows::Media::Control::*;
use windows::Storage::Streams::DataReader;

use super::rt;
use crate::gfx::Icon;
use crate::win::{CoCreateInstance, CoInitializeEx};

#[derive(Default)]
pub struct Media {
    pub has_media: bool,
    pub playing: bool,
    pub title: String,
    pub artist: String,
    pub source: String,
    pub cover: Option<Rc<Icon>>,
    pub position: Duration,
    pub duration: Duration,
    pub can_seek: bool,
    start_ticks: i64,
    /// When `position` was true (Windows' clock, 100 ns ticks since 1601).
    position_at: i64,
    cover_gen: u32,
    gen: u32,
}

struct Watch {
    mgr: Option<GlobalSystemMediaTransportControlsSessionManager>,
    session: Option<GlobalSystemMediaTransportControlsSession>,
    tokens: Option<(windows::Foundation::EventRegistrationToken, windows::Foundation::EventRegistrationToken, windows::Foundation::EventRegistrationToken)>,
    listeners: Vec<Rc<dyn Fn()>>,
}

thread_local! {
    static M: RefCell<Media> = RefCell::new(Media::default());
    static W: RefCell<Watch> = const { RefCell::new(Watch { mgr: None, session: None, tokens: None, listeners: Vec::new() }) };
}

pub fn with<R>(f: impl FnOnce(&Media) -> R) -> R { M.with(|m| f(&m.borrow())) }
pub fn on_change(f: impl Fn() + 'static) { W.with(|w| w.borrow_mut().listeners.push(Rc::new(f))); }

fn changed() {
    let ls: Vec<Rc<dyn Fn()>> = W.with(|w| w.borrow().listeners.clone());
    for f in ls { f(); }
}

fn now_ticks() -> i64 {
    // SAFETY: GetSystemTimeAsFileTime takes no pointers and has no preconditions; it just returns the time.
    let ft = unsafe { windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime() };
    ((ft.dwHighDateTime as i64) << 32) | ft.dwLowDateTime as i64
}

pub fn start() {
    std::thread::spawn(|| {
        let Ok(op) = GlobalSystemMediaTransportControlsSessionManager::RequestAsync() else { return };
        match op.get() {
            Ok(mgr) => {
                let _ = mgr.CurrentSessionChanged(&TypedEventHandler::new(|_, _| { rt::post(attach); Ok(()) }));
                rt::post(move || { W.with(|w| w.borrow_mut().mgr = Some(mgr)); attach(); });
            }
            Err(e) => crate::log(&format!("media: {e}")),
        }
    });
}

/// The playback position now, moving on smoothly between updates from the app.
pub fn live_position() -> Duration {
    with(|m| {
        if !m.playing || m.position_at == 0 { return m.position; }
        let ahead = Duration::from_nanos(((now_ticks() - m.position_at).max(0) as u64) * 100);
        let p = m.position + ahead;
        if m.duration > Duration::ZERO && p > m.duration { m.duration } else { p }
    })
}

fn attach() {
    W.with(|w| {
        let mut w = w.borrow_mut();
        let tokens = w.tokens.take();
        if let (Some(s), Some((a, b, c))) = (&w.session, tokens) {
            let _ = s.RemoveMediaPropertiesChanged(a);
            let _ = s.RemovePlaybackInfoChanged(b);
            let _ = s.RemoveTimelinePropertiesChanged(c);
        }
        w.session = w.mgr.as_ref().and_then(|m| m.GetCurrentSession().ok());
        if let Some(s) = &w.session {
            let a = s.MediaPropertiesChanged(&TypedEventHandler::new(|_, _| { rt::post(read_props); Ok(()) })).unwrap_or_default();
            let b = s.PlaybackInfoChanged(&TypedEventHandler::new(|_, _| { rt::post(|| { read_playback(); changed(); }); Ok(()) })).unwrap_or_default();
            let c = s.TimelinePropertiesChanged(&TypedEventHandler::new(|_, _| { rt::post(|| { read_timeline(); changed(); }); Ok(()) })).unwrap_or_default();
            w.tokens = Some((a, b, c));
        }
    });
    let src = W.with(|w| w.borrow().session.as_ref().and_then(|s| s.SourceAppUserModelId().ok()).map(|h| h.to_string()));
    match src {
        None => {
            M.with(|m| { let mut m = m.borrow_mut(); m.has_media = false; m.playing = false; m.title.clear(); m.artist.clear(); m.cover = None; m.gen += 1; });
            changed();
        }
        Some(src) => {
            M.with(|m| { let mut m = m.borrow_mut(); m.source = src; m.gen += 1; });
            read_playback();
            read_timeline();
            read_props();
        }
    }
}

fn session() -> Option<GlobalSystemMediaTransportControlsSession> { W.with(|w| w.borrow().session.clone()) }

fn read_playback() {
    let info = session().and_then(|s| s.GetPlaybackInfo().ok());
    let playing = info.as_ref().and_then(|i| i.PlaybackStatus().ok()) == Some(GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing);
    let seek = info.and_then(|i| i.Controls().ok()).and_then(|c| c.IsPlaybackPositionEnabled().ok()).unwrap_or(false);
    M.with(|m| { let mut m = m.borrow_mut(); m.playing = playing; m.can_seek = seek; });
}

fn read_timeline() {
    let Some(t) = session().and_then(|s| s.GetTimelineProperties().ok()) else { return };
    let (Ok(pos), Ok(start), Ok(end), Ok(at)) = (t.Position(), t.StartTime(), t.EndTime(), t.LastUpdatedTime()) else { return };
    let d = |ticks: i64| Duration::from_nanos((ticks.max(0) as u64) * 100);
    M.with(|m| {
        let mut m = m.borrow_mut();
        m.position = d(pos.Duration - start.Duration);
        m.duration = d(end.Duration - start.Duration);
        m.start_ticks = start.Duration;
        m.position_at = at.UniversalTime;
    });
}

/// The song's names and cover, read on a worker thread.
fn read_props() {
    let Some(s) = session() else { return };
    let gen = M.with(|m| m.borrow().gen);
    let read = READS.with(|r| { r.set(r.get().wrapping_add(1)); r.get() });
    std::thread::spawn(move || {
        let r = (|| -> windows::core::Result<(String, String, Option<(u32, u32, Vec<u8>)>, bool)> {
            let p = s.TryGetMediaPropertiesAsync()?.get()?;
            let title = p.Title().map(|h| h.to_string()).unwrap_or_default();
            let mut artist = p.Artist().map(|h| h.to_string()).unwrap_or_default();
            if artist.is_empty() { artist = p.AlbumTitle().map(|h| h.to_string()).unwrap_or_default(); }
            let mut cover = None;
            let mut has_thumb = false;
            if let Ok(th) = p.Thumbnail() {
                // Artwork that can't be read leaves the title and artist standing (as if there were none).
                let bytes = (|| -> windows::core::Result<Vec<u8>> {
                    let stream = th.OpenReadAsync()?.get()?;
                    let size = stream.Size()? as u32;
                    let reader = DataReader::CreateDataReader(&stream)?;
                    reader.LoadAsync(size)?.get()?;
                    let mut bytes = vec![0u8; size as usize];
                    reader.ReadBytes(&mut bytes)?;
                    Ok(bytes)
                })();
                if let Ok(bytes) = bytes { has_thumb = true; cover = decode(&bytes, 160); }
            }
            Ok((title, artist, cover, has_thumb))
        })();
        rt::post(move || {
            // Two reads close together can finish the wrong way round: only the newest counts.
            if READS.with(|n| n.get()) == read { props_read(gen, r.map_err(|e| e.code().0)); }
        });
    });
}

type Props = (String, String, Option<(u32, u32, Vec<u8>)>, bool);

thread_local! { static READS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) }; }

fn props_read(gen: u32, r: Result<Props, i32>) {
    if M.with(|m| m.borrow().gen) != gen { return; }
    match r {
        Ok((title, artist, cover, has_thumb)) => {
            let icon = cover.and_then(|(w, h, px)| crate::ui::gfx().icon_from_bgra(w, h, &px)).map(Rc::new);
            let keep_for_now = M.with(|m| {
                let mut m = m.borrow_mut();
                let old_title = std::mem::replace(&mut m.title, title);
                m.artist = artist;
                m.has_media = !m.title.is_empty();
                // Players often send a new song's name first and its artwork a moment later. Keep the old cover
                // until then rather than flashing the placeholder; drop it if no artwork follows.
                let new_song = m.title != old_title;
                if icon.is_some() { m.cover_gen += 1; m.cover = icon; None }
                else if !has_thumb && new_song && m.cover.is_some() { m.cover_gen += 1; Some(m.cover_gen) }
                else { if !has_thumb && new_song { m.cover = None; } None }
            });
            if let Some(cg) = keep_for_now {
                crate::ui::after(1500, move || {
                    let drop = M.with(|m| { let mut m = m.borrow_mut(); if m.cover_gen == cg && m.gen == gen { m.cover = None; true } else { false } });
                    if drop { changed(); }
                });
            }
        }
        Err(code) => {
            // The player closed or moved on while we read it: its COM object answers "disconnected".
            if ![0x80010108u32 as i32, 0x800706BAu32 as i32, 0x80010012u32 as i32].contains(&code) {
                crate::log(&format!("media properties: 0x{code:08X}"));
            }
        }
    }
    changed();
}

/// Jump to a point in the song. Shown straight away; the app confirms with a timeline update.
pub fn seek(to: Duration) {
    let Some(s) = session() else { return };
    let start = M.with(|m| {
        let mut m = m.borrow_mut();
        if !m.can_seek { return None; }
        let to = if m.duration > Duration::ZERO { to.min(m.duration) } else { to };
        m.position = to;
        m.position_at = now_ticks();
        Some(m.start_ticks + (to.as_nanos() / 100) as i64)
    });
    let Some(ticks) = start else { return };
    changed();
    std::thread::spawn(move || { if let Ok(op) = s.TryChangePlaybackPositionAsync(ticks) { let _ = op.get(); } });
}

fn control(f: fn(&GlobalSystemMediaTransportControlsSession) -> windows::core::Result<windows::Foundation::IAsyncOperation<bool>>) {
    let Some(s) = session() else { return };
    std::thread::spawn(move || { if let Ok(op) = f(&s) { let _ = op.get(); } });
}

pub fn play_pause() { control(|s| s.TryTogglePlayPauseAsync()); }
pub fn next() { control(|s| s.TrySkipNextAsync()); }
pub fn previous() { control(|s| s.TrySkipPreviousAsync()); }

/// Decode an image to BGRA pixels `width` wide (as WPF's DecodePixelWidth), keeping its shape.
pub(crate) fn decode(bytes: &[u8], width: u32) -> Option<(u32, u32, Vec<u8>)> {
    use windows::Win32::Graphics::Imaging::*;
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
    // SAFETY: all the WIC objects are locals dropped before `bytes`' borrow ends, so the memory stream never outlives the bytes
    // it reads; CopyPixels gets `px` as a slice, so WIC knows its size and won't write past it.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let st = f.CreateStream().ok()?;
        st.InitializeFromMemory(bytes).ok()?;
        let dec = f.CreateDecoderFromStream(&st, std::ptr::null(), WICDecodeMetadataCacheOnLoad).ok()?;
        let frame = dec.GetFrame(0).ok()?;
        let (mut w0, mut h0) = (0, 0);
        frame.GetSize(&mut w0, &mut h0).ok()?;
        if w0 == 0 || h0 == 0 { return None; }
        let h = ((h0 as f64 * width as f64 / w0 as f64).round() as u32).max(1);
        let sc = f.CreateBitmapScaler().ok()?;
        sc.Initialize(&frame, width, h, WICBitmapInterpolationModeHighQualityCubic).ok()?;
        let conv = f.CreateFormatConverter().ok()?;
        conv.Initialize(&sc, &GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
        let mut px = vec![0u8; (width * h * 4) as usize];
        conv.CopyPixels(std::ptr::null(), width * 4, &mut px).ok()?;
        Some((width, h, px))
    }
}

