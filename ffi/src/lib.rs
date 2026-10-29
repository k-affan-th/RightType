//! C ABI over `righttype::sim::Engine` (the Auto pipeline, OS-free).
//!
//! The caller feeds keys and gets back what changed on screen as
//! (backspaces, replacement text). Nothing here touches the network or disk.
//! No panic crosses the ABI; NULL or invalid UTF-8 returns an error code.

use std::ffi::{c_char, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr;

use righttype::dict;
use righttype::policy::InputLayout;
use righttype::sim::Engine;
use zeroize::Zeroize;

pub const RT_OK: i32 = 0;
pub const RT_ERR_NULL: i32 = 1;
pub const RT_ERR_UTF8: i32 = 2;
pub const RT_ERR_ARG: i32 = 3;
pub const RT_ERR_PANIC: i32 = 4;

pub const RT_MODE_AUTO: i32 = 0;
pub const RT_MODE_SUGGEST: i32 = 1;
pub const RT_MODE_MANUAL: i32 = 2;

pub const RT_LAYOUT_US: i32 = 0;
pub const RT_LAYOUT_THAI: i32 = 1;

/// What to do to the text box: delete `backspaces` characters, then type `text`.
#[repr(C)]
pub struct RtCorrection {
    pub backspaces: u32,
    /// Nonzero: do not deliver the original key (`text` already carries it).
    pub consumed: i32,
    /// NUL-terminated UTF-8, or NULL when there is nothing to type.
    /// Release with `rt_correction_free`.
    pub text: *mut c_char,
}

/// Opaque engine handle.
pub struct RtEngine {
    engine: Engine<'static>,
    mode: i32,
    live_typing: bool,
}

/// Keep the stand-in text box short; the engine only edits the current word.
const SCREEN_KEEP: usize = 128;
const SCREEN_MAX: usize = 512;

fn guard(f: impl FnOnce() -> i32) -> i32 {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or(RT_ERR_PANIC)
}

/// Exactly one char from `p[..len]`.
unsafe fn one_char(p: *const c_char, len: usize) -> Result<char, i32> {
    if p.is_null() {
        return Err(RT_ERR_NULL);
    }
    let bytes = std::slice::from_raw_parts(p as *const u8, len);
    let s = std::str::from_utf8(bytes).map_err(|_| RT_ERR_UTF8)?;
    let mut it = s.chars();
    match (it.next(), it.next()) {
        (Some(c), None) => Ok(c),
        _ => Err(RT_ERR_ARG),
    }
}

unsafe fn clear_out(out: *mut RtCorrection) {
    if !out.is_null() {
        (*out).backspaces = 0;
        (*out).consumed = 0;
        (*out).text = ptr::null_mut();
    }
}

/// Run `act` on the engine and report the shell action it asks for.
unsafe fn apply(
    h: &mut RtEngine,
    out: *mut RtCorrection,
    act: impl FnOnce(&mut Engine<'static>),
) -> i32 {
    let _ = h.engine.take_edit();
    act(&mut h.engine);
    let mut edit = h.engine.take_edit();
    // The simulated text box is not needed here; keep it from growing.
    if h.engine.screen.chars().count() > SCREEN_MAX {
        let n = h.engine.screen.chars().count();
        let keep: String = h.engine.screen.chars().skip(n - SCREEN_KEEP).collect();
        h.engine.screen.zeroize();
        h.engine.screen = keep;
    }
    let result = if out.is_null() {
        RT_OK
    } else {
        let text = if edit.insert.is_empty() {
            Ok(ptr::null_mut())
        } else {
            CString::new(edit.insert.as_str()).map(CString::into_raw)
        };
        match text {
            Ok(text) => {
                (*out).backspaces = edit.backspaces as u32;
                (*out).consumed = edit.consumed as i32;
                (*out).text = text;
                RT_OK
            }
            Err(_) => RT_ERR_ARG,
        }
    };
    edit.insert.zeroize();
    result
}

/// Create an engine (Auto, live typing on, US layout active). NULL on failure.
#[no_mangle]
pub extern "C" fn rt_engine_new() -> *mut RtEngine {
    catch_unwind(|| {
        Box::into_raw(Box::new(RtEngine {
            engine: Engine::new(dict::english(), dict::thai(), InputLayout::UsQwerty),
            mode: RT_MODE_AUTO,
            live_typing: true,
        }))
    })
    .unwrap_or(ptr::null_mut())
}

/// Free an engine and set `*engine` to NULL, so calling it again is harmless.
///
/// # Safety
/// `engine` is NULL or points to a handle from `rt_engine_new` (or NULL).
#[no_mangle]
pub unsafe extern "C" fn rt_engine_free(engine: *mut *mut RtEngine) {
    if engine.is_null() || (*engine).is_null() {
        return;
    }
    let h = Box::from_raw(*engine);
    *engine = ptr::null_mut();
    let _ = catch_unwind(AssertUnwindSafe(move || {
        let mut h = h;
        h.engine.screen.zeroize();
    }));
}

/// Free a correction's text and set it to NULL (safe to call twice).
///
/// # Safety
/// `c` is NULL or a correction filled by this library.
#[no_mangle]
pub unsafe extern "C" fn rt_correction_free(c: *mut RtCorrection) {
    if c.is_null() || (*c).text.is_null() {
        return;
    }
    let s = CString::from_raw((*c).text);
    (*c).text = ptr::null_mut();
    (*c).backspaces = 0;
    (*c).consumed = 0;
    let mut bytes = s.into_bytes();
    bytes.zeroize();
}

/// Auto = the engine corrects as it goes. Suggest and Manual make it pass
/// keys through untouched (the shell asks for fixes itself).
///
/// # Safety
/// `engine` is NULL or a live handle.
#[no_mangle]
pub unsafe extern "C" fn rt_set_mode(engine: *mut RtEngine, mode: i32) -> i32 {
    guard(|| {
        let Some(h) = engine.as_mut() else {
            return RT_ERR_NULL;
        };
        if !(RT_MODE_AUTO..=RT_MODE_MANUAL).contains(&mode) {
            return RT_ERR_ARG;
        }
        if mode != RT_MODE_AUTO {
            // Drop the word in progress before going quiet.
            h.engine.switch_layout(h.engine.layout());
        }
        h.mode = mode;
        h.engine.enabled = mode == RT_MODE_AUTO;
        RT_OK
    })
}

/// Show Thai while a word is typed (on by default); drives `Engine::live`.
///
/// # Safety
/// `engine` is NULL or a live handle.
#[no_mangle]
pub unsafe extern "C" fn rt_set_live_typing(engine: *mut RtEngine, on: i32) -> i32 {
    guard(|| {
        let Some(h) = engine.as_mut() else {
            return RT_ERR_NULL;
        };
        h.live_typing = on != 0;
        h.engine.live = h.live_typing;
        RT_OK
    })
}

/// The layout that is active (the shell reports its input source).
///
/// # Safety
/// `engine` is NULL or a live handle.
#[no_mangle]
pub unsafe extern "C" fn rt_set_layout(engine: *mut RtEngine, layout: i32) -> i32 {
    guard(|| {
        let Some(h) = engine.as_mut() else {
            return RT_ERR_NULL;
        };
        let to = match layout {
            RT_LAYOUT_US => InputLayout::UsQwerty,
            RT_LAYOUT_THAI => InputLayout::ThaiKedmanee,
            _ => return RT_ERR_ARG,
        };
        h.engine.switch_layout(to);
        RT_OK
    })
}

/// One printable key: the character it types on US QWERTY, as UTF-8
/// (`utf8`, `len` bytes, exactly one character). `shift` upper-cases a
/// lower-case letter; `caps` is CapsLock's state. `out` receives the change.
///
/// # Safety
/// `engine` is NULL or a live handle; `utf8` points to `len` readable bytes;
/// `out` is NULL or writable.
#[no_mangle]
pub unsafe extern "C" fn rt_key(
    engine: *mut RtEngine,
    utf8: *const c_char,
    len: usize,
    shift: i32,
    caps: i32,
    out: *mut RtCorrection,
) -> i32 {
    clear_out(out);
    guard(|| {
        let Some(h) = engine.as_mut() else {
            return RT_ERR_NULL;
        };
        let mut c = match one_char(utf8, len) {
            Ok(c) => c,
            Err(e) => return e,
        };
        if shift != 0 && c.is_ascii_lowercase() {
            c = c.to_ascii_uppercase();
        }
        apply(h, out, |e| {
            if e.caps != (caps != 0) {
                e.toggle_caps();
            }
            e.key(c)
        })
    })
}

/// A word boundary (space, Enter, Tab); `utf8` is the character it types.
///
/// # Safety
/// As for `rt_key`.
#[no_mangle]
pub unsafe extern "C" fn rt_boundary(
    engine: *mut RtEngine,
    utf8: *const c_char,
    len: usize,
    out: *mut RtCorrection,
) -> i32 {
    clear_out(out);
    guard(|| {
        let Some(h) = engine.as_mut() else {
            return RT_ERR_NULL;
        };
        let c = match one_char(utf8, len) {
            Ok(c) => c,
            Err(e) => return e,
        };
        apply(h, out, |e| e.boundary(c))
    })
}

/// Backspace.
///
/// # Safety
/// `engine` is NULL or a live handle; `out` is NULL or writable.
#[no_mangle]
pub unsafe extern "C" fn rt_backspace(engine: *mut RtEngine, out: *mut RtCorrection) -> i32 {
    clear_out(out);
    guard(|| {
        let Some(h) = engine.as_mut() else {
            return RT_ERR_NULL;
        };
        apply(h, out, |e| e.backspace())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CStr;

    fn empty() -> RtCorrection {
        RtCorrection {
            backspaces: 0,
            consumed: 0,
            text: ptr::null_mut(),
        }
    }

    /// Apply a correction to a simulated text box and free it.
    unsafe fn land(typed: &mut String, out: &mut RtCorrection, key: &str) {
        for _ in 0..out.backspaces {
            typed.pop();
        }
        if !out.text.is_null() {
            typed.push_str(CStr::from_ptr(out.text).to_str().unwrap());
        }
        if out.consumed == 0 {
            typed.push_str(key);
        }
        rt_correction_free(out);
    }

    #[test]
    fn null_and_bad_utf8() {
        unsafe {
            let mut out = empty();
            let a = b"a".as_ptr() as *const c_char;
            assert_eq!(rt_key(ptr::null_mut(), a, 1, 0, 0, &mut out), RT_ERR_NULL);
            let mut h = rt_engine_new();
            assert_eq!(rt_key(h, ptr::null(), 1, 0, 0, &mut out), RT_ERR_NULL);
            let bad = [0xffu8, 0xfe];
            assert_eq!(rt_key(h, bad.as_ptr() as _, 2, 0, 0, &mut out), RT_ERR_UTF8);
            assert_eq!(rt_key(h, b"ab".as_ptr() as _, 2, 0, 0, &mut out), RT_ERR_ARG);
            assert_eq!(rt_set_mode(h, 9), RT_ERR_ARG);
            assert_eq!(rt_set_mode(ptr::null_mut(), 0), RT_ERR_NULL);
            assert_eq!(rt_backspace(ptr::null_mut(), &mut out), RT_ERR_NULL);
            rt_engine_free(&mut h);
        }
    }

    #[test]
    fn wrong_layout_word_is_corrected() {
        unsafe {
            let mut h = rt_engine_new();
            let mut out = empty();
            let mut typed = String::new();
            for ch in "l;ylfu".chars() {
                let s = ch.to_string();
                assert_eq!(rt_key(h, s.as_ptr() as _, s.len(), 0, 0, &mut out), RT_OK);
                land(&mut typed, &mut out, &s);
            }
            assert_eq!(rt_boundary(h, b" ".as_ptr() as _, 1, &mut out), RT_OK);
            land(&mut typed, &mut out, " ");
            assert_eq!(typed, "สวัสดี ");
            rt_engine_free(&mut h);
        }
    }

    #[test]
    fn free_twice_is_safe() {
        unsafe {
            let mut h = rt_engine_new();
            rt_engine_free(&mut h);
            assert!(h.is_null());
            rt_engine_free(&mut h);
            rt_engine_free(ptr::null_mut());
            let mut c = RtCorrection {
                backspaces: 1,
                consumed: 0,
                text: CString::new("x").unwrap().into_raw(),
            };
            rt_correction_free(&mut c);
            rt_correction_free(&mut c);
            assert!(c.text.is_null());
        }
    }

    #[test]
    fn manual_mode_passes_keys_through() {
        unsafe {
            let mut h = rt_engine_new();
            assert_eq!(rt_set_mode(h, RT_MODE_MANUAL), RT_OK);
            assert_eq!(rt_set_live_typing(h, 0), RT_OK);
            let mut out = empty();
            let mut typed = String::new();
            for ch in "l;ylfu".chars() {
                let s = ch.to_string();
                rt_key(h, s.as_ptr() as _, s.len(), 0, 0, &mut out);
                land(&mut typed, &mut out, &s);
            }
            rt_boundary(h, b" ".as_ptr() as _, 1, &mut out);
            land(&mut typed, &mut out, " ");
            assert_eq!(typed, "l;ylfu ");
            rt_engine_free(&mut h);
        }
    }
}
