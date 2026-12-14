//! Late-bound COM (C#'s `dynamic`): calling scripting objects such as Shell.Application and ADODB.Connection by
//! name through IDispatch.

use windows::core::{Interface, BSTR, GUID, HSTRING, PCWSTR, VARIANT};
use windows::Win32::System::Com::*;
use crate::win::CoCreateInstance;

pub struct Disp(pub IDispatch);

const VT_NULL: u16 = 1;
const VT_DISPATCH: u16 = 9;
const VT_UNKNOWN: u16 = 13;

impl Disp {
    /// A new object from its ProgID ("Shell.Application").
    pub fn create(progid: &str) -> Option<Disp> {
        // SAFETY: the ProgID string outlives the call; the object, if made, is ours and handed over owned.
        unsafe {
            let clsid: GUID = CLSIDFromProgID(&HSTRING::from(progid)).ok()?;
            let d: IDispatch = CoCreateInstance(&clsid, None, CLSCTX_INPROC_SERVER | CLSCTX_LOCAL_SERVER).ok()?;
            Some(Disp(d))
        }
    }

    pub fn from_unknown(u: &windows::core::IUnknown) -> Option<Disp> { u.cast::<IDispatch>().ok().map(Disp) }

    fn dispid(&self, name: &str) -> windows::core::Result<i32> {
        let w = HSTRING::from(name);
        let names = [PCWSTR(w.as_ptr())];
        let mut id = 0i32;
        // SAFETY: one name, as the count says: `names` points at `w`, which outlives the call; one id goes into `id`.
        unsafe { self.0.GetIDsOfNames(&GUID::zeroed(), names.as_ptr(), 1, 0x0400, &mut id)?; }
        Ok(id)
    }

    fn invoke(&self, name: &str, flags: DISPATCH_FLAGS, args: &[VARIANT]) -> windows::core::Result<VARIANT> {
        let id = self.dispid(name)?;
        // Arguments go in reverse order.
        let mut rev: Vec<VARIANT> = args.iter().rev().cloned().collect();
        let params = DISPPARAMS { rgvarg: if rev.is_empty() { std::ptr::null_mut() } else { rev.as_mut_ptr() }, rgdispidNamedArgs: std::ptr::null_mut(), cArgs: rev.len() as u32, cNamedArgs: 0 };
        let mut out = VARIANT::default();
        // SAFETY: rgvarg points into `rev`, cArgs long (or null with none), and `rev` and `out` outlive the call.
        unsafe { self.0.Invoke(id, &GUID::zeroed(), 0x0400, flags, &params, Some(&mut out), None, None)?; }
        Ok(out)
    }

    /// A property.
    pub fn get(&self, name: &str) -> windows::core::Result<VARIANT> { self.invoke(name, DISPATCH_PROPERTYGET | DISPATCH_METHOD, &[]) }
    /// A method (or a property with arguments, like Item(i)).
    pub fn call(&self, name: &str, args: &[VARIANT]) -> windows::core::Result<VARIANT> { self.invoke(name, DISPATCH_METHOD | DISPATCH_PROPERTYGET, args) }

    /// A property that is an object.
    pub fn obj(&self, name: &str) -> Option<Disp> { self.get(name).ok().and_then(|v| as_obj(&v)) }
    pub fn call_obj(&self, name: &str, args: &[VARIANT]) -> Option<Disp> { self.call(name, args).ok().and_then(|v| as_obj(&v)) }
    /// A property as text ("" when it's empty or null).
    pub fn str(&self, name: &str) -> String { self.get(name).map(|v| as_str(&v)).unwrap_or_default() }
}

fn vt(v: &VARIANT) -> u16 {
    // SAFETY: every VARIANT starts with its vt tag, so this union field is always initialised.
    unsafe { v.as_raw().Anonymous.Anonymous.vt }
}

/// The object in a VARIANT.
pub fn as_obj(v: &VARIANT) -> Option<Disp> {
    // SAFETY: the tag says the value is an IDispatch or IUnknown pointer (pdispVal and punkVal share one slot, and
    // IDispatch starts with IUnknown); it's checked for null and only borrowed, the cast taking its own reference.
    unsafe {
        let t = vt(v);
        if t != VT_DISPATCH && t != VT_UNKNOWN { return None; }
        let p = v.as_raw().Anonymous.Anonymous.Anonymous.punkVal;
        if p.is_null() { return None; }
        let unk = windows::core::IUnknown::from_raw_borrowed(&p)?;
        unk.cast::<IDispatch>().ok().map(Disp)
    }
}

pub fn as_str(v: &VARIANT) -> String {
    if v.is_empty() || vt(v) == VT_NULL { return String::new(); }
    BSTR::try_from(v).map(|b| b.to_string()).unwrap_or_default()
}

pub fn as_bool(v: &VARIANT) -> bool { bool::try_from(v).unwrap_or(false) }
pub fn as_i32(v: &VARIANT) -> i32 { i32::try_from(v).unwrap_or(0) }
