#![cfg(target_os = "macos")]
use anyhow::{Result, ensure};
use qr_core::{Control, Job, Settings, Source};
use std::ffi::{CStr, CString, c_char, c_void};
unsafe extern "C" {
    fn qr_call(
        input: *const c_char,
        context: *const c_void,
        cb: extern "C" fn(*const c_void, i32) -> i32,
    ) -> *mut c_char;
    fn qr_free(s: *mut c_char);
}
extern "C" fn status(ptr: *const c_void, code: i32) -> i32 {
    // SAFETY: qr_call is synchronous and the callback is detached before returning.
    let c = unsafe { &*ptr.cast::<Control>() };
    if code == 1 {
        c.start()
    } else if code >= 100 {
        c.set_level((code - 100).min(100) as u8)
    }
    if c.stopped() {
        2
    } else if c.paused() {
        1
    } else {
        0
    }
}
fn call(v: serde_json::Value, c: &Control) -> Result<String> {
    let input = CString::new(v.to_string())?;
    // SAFETY: the Swift bridge returns a strdup string and owns no Rust pointers
    // beyond this call. Use the matching allocator for disposal.
    unsafe {
        let raw = qr_call(input.as_ptr(), std::ptr::from_ref(c).cast(), status);
        ensure!(!raw.is_null(), "ScreenCaptureKit unavailable");
        let msg = CStr::from_ptr(raw).to_string_lossy().into_owned();
        qr_free(raw);
        if msg.starts_with("!Video write failed") {
            c.mark_encoder_failed();
        }
        ensure!(!msg.starts_with("!"), "{}", msg.trim_start_matches('!'));
        Ok(msg)
    }
}
pub fn microphones() -> Vec<String> {
    call(serde_json::json!({"op":"mics"}), &Control::default())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}
pub fn sources(window: bool) -> Result<Vec<Source>> {
    Ok(serde_json::from_str(&call(
        serde_json::json!({"op":"list","window":window}),
        &Control::default(),
    )?)?)
}
pub fn meter(s: Settings, c: Control) -> Result<()> {
    call(serde_json::json!({"op":"meter","settings":s}), &c)?;
    Ok(())
}
pub fn run(j: &Job, c: &Control) -> Result<()> {
    let crop = j.crop.checked(j.source.width, j.source.height)?;
    let (w, h, b) = qr_encoder::output(&j.settings, crop.width, crop.height);
    call(
        serde_json::json!({"op":"record","width":w,"height":h,"bits":b,"crop":crop,"settings":j.settings,"source":j.source,"path":j.path}),
        c,
    )?;
    Ok(())
}
