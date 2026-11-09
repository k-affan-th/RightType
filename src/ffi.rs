//! C-ABI Foreign Function Interface (`extern "C"`) for cross-platform integration.
//!
//! Exposes the OS-free `sim::Engine` pipeline over a minimal, zero-allocation-per-key
//! C-ABI boundary so macOS (`CGEventTap` / Swift), Linux (`evdev` / IBus), or mobile
//! hosts can drive RightType's bilingual correction engine without duplicating any
//! policy, dictionary, or state-machine logic.

use std::ptr;
use std::slice;
use zeroize::Zeroize;

use crate::dict;
use crate::policy::InputLayout;
use crate::sim::Engine;

/// Opaque handle to a stateful, OS-free RightType engine instance.
pub struct RightTypeHandle {
    engine: Engine<'static>,
}

/// Summary of the most recent edit requested by the engine (`sim::Edit`).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RightTypeEditSummary {
    /// Number of characters before the cursor to delete via Backspace.
    pub backspaces: usize,
    /// UTF-8 byte length of the replacement text to insert.
    pub insert_bytes: usize,
    /// Whether the triggering keystroke itself was already absorbed into the insert.
    pub consumed: bool,
}

/// Allocates and initializes a new [`RightTypeHandle`].
///
/// - `thai_layout = false` starts on `InputLayout::UsQwerty`.
/// - `thai_layout = true` starts on `InputLayout::ThaiKedmanee`.
///
/// The caller owns the returned pointer and must release it with
/// [`righttype_engine_free`].
#[no_mangle]
pub extern "C" fn righttype_engine_new(thai_layout: bool) -> *mut RightTypeHandle {
    crate::english::warm();
    let en = dict::english();
    let th = dict::thai();
    let layout = if thai_layout {
        InputLayout::ThaiKedmanee
    } else {
        InputLayout::UsQwerty
    };
    let mut engine = Engine::new(en, th, layout);
    engine.screen.reserve(256);
    Box::into_raw(Box::new(RightTypeHandle { engine }))
}

/// Zeroizes internal buffers and frees a [`RightTypeHandle`] previously returned
/// by [`righttype_engine_new`]. Passing `NULL` is a safe no-op.
///
/// # Safety
///
/// `handle` must be either `NULL` or a valid, unreleased pointer returned by
/// [`righttype_engine_new`].
#[no_mangle]
pub unsafe extern "C" fn righttype_engine_free(handle: *mut RightTypeHandle) {
    if handle.is_null() {
        return;
    }
    let mut boxed = unsafe { Box::from_raw(handle) };
    boxed.engine.screen.zeroize();
    let mut pending = boxed.engine.take_edit();
    pending.insert.zeroize();
    drop(boxed);
}

/// Feeds one printable US-QWERTY keystroke (`0x21..=0x7E`) into the engine.
/// Returns `true` if the key was processed, or `false` if `handle` is `NULL` or
/// `ascii_key` is not a printable non-space ASCII byte.
///
/// # Safety
///
/// `handle` must be either `NULL` or a valid pointer to a [`RightTypeHandle`].
#[no_mangle]
pub unsafe extern "C" fn righttype_engine_key(
    handle: *mut RightTypeHandle,
    ascii_key: u8,
) -> bool {
    let Some(h) = (unsafe { handle.as_mut() }) else {
        return false;
    };
    if !(0x21..=0x7E).contains(&ascii_key) {
        return false;
    }
    h.engine.key(ascii_key as char);
    true
}

/// Feeds a word-boundary separator (`b' '`, `b'\n'`, or `b'\t'`) into the engine.
/// Returns `true` if processed, or `false` if `handle` is `NULL` or `sep` is not
/// a recognized boundary byte.
///
/// # Safety
///
/// `handle` must be either `NULL` or a valid pointer to a [`RightTypeHandle`].
#[no_mangle]
pub unsafe extern "C" fn righttype_engine_boundary(
    handle: *mut RightTypeHandle,
    sep: u8,
) -> bool {
    let Some(h) = (unsafe { handle.as_mut() }) else {
        return false;
    };
    if !matches!(sep, b' ' | b'\n' | b'\t') {
        return false;
    }
    h.engine.boundary(sep as char);
    true
}

/// Processes a Backspace keystroke in the engine.
/// Returns `false` if `handle` is `NULL`.
///
/// # Safety
///
/// `handle` must be either `NULL` or a valid pointer to a [`RightTypeHandle`].
#[no_mangle]
pub unsafe extern "C" fn righttype_engine_backspace(handle: *mut RightTypeHandle) -> bool {
    let Some(h) = (unsafe { handle.as_mut() }) else {
        return false;
    };
    h.engine.backspace();
    true
}

/// Notifies the engine that the typist or host OS switched keyboard layout.
///
/// # Safety
///
/// `handle` must be either `NULL` or a valid pointer to a [`RightTypeHandle`].
#[no_mangle]
pub unsafe extern "C" fn righttype_engine_switch_layout(
    handle: *mut RightTypeHandle,
    thai_layout: bool,
) -> bool {
    let Some(h) = (unsafe { handle.as_mut() }) else {
        return false;
    };
    let target = if thai_layout {
        InputLayout::ThaiKedmanee
    } else {
        InputLayout::UsQwerty
    };
    h.engine.switch_layout(target);
    true
}

/// Returns `true` if the engine's current active layout is `ThaiKedmanee`, or
/// `false` if `UsQwerty` (or `handle` is `NULL`).
///
/// # Safety
///
/// `handle` must be either `NULL` or a valid pointer to a [`RightTypeHandle`].
#[no_mangle]
pub unsafe extern "C" fn righttype_engine_is_thai_layout(
    handle: *const RightTypeHandle,
) -> bool {
    let Some(h) = (unsafe { handle.as_ref() }) else {
        return false;
    };
    h.engine.layout() == InputLayout::ThaiKedmanee
}

/// Resets the engine's in-flight word state and zeroizes the simulated screen.
///
/// # Safety
///
/// `handle` must be either `NULL` or a valid pointer to a [`RightTypeHandle`].
#[no_mangle]
pub unsafe extern "C" fn righttype_engine_reset(handle: *mut RightTypeHandle) -> bool {
    let Some(h) = (unsafe { handle.as_mut() }) else {
        return false;
    };
    h.engine.caret_moved();
    h.engine.screen.zeroize();
    h.engine.screen.clear();
    let mut pending = h.engine.take_edit();
    pending.insert.zeroize();
    true
}

/// Returns the current UTF-8 byte length of the simulated screen buffer, or `0`
/// if `handle` is `NULL`.
///
/// # Safety
///
/// `handle` must be either `NULL` or a valid pointer to a [`RightTypeHandle`].
#[no_mangle]
pub unsafe extern "C" fn righttype_engine_screen_len(handle: *const RightTypeHandle) -> usize {
    let Some(h) = (unsafe { handle.as_ref() }) else {
        return 0;
    };
    h.engine.screen.len()
}

/// Copies up to `cap` bytes of valid UTF-8 from the simulated screen buffer into
/// `buf` (never splitting a multi-byte UTF-8 codepoint) and returns the number of
/// bytes written. Returns `0` if `handle` or `buf` is `NULL` or `cap == 0`.
///
/// # Safety
///
/// - `handle` must be either `NULL` or a valid pointer to a [`RightTypeHandle`].
/// - If `buf` is non-null and `cap > 0`, `buf` must be valid for writes of at
///   least `cap` bytes.
#[no_mangle]
pub unsafe extern "C" fn righttype_engine_copy_screen(
    handle: *const RightTypeHandle,
    buf: *mut u8,
    cap: usize,
) -> usize {
    let Some(h) = (unsafe { handle.as_ref() }) else {
        return 0;
    };
    if buf.is_null() || cap == 0 {
        return 0;
    }
    let screen = h.engine.screen.as_str();
    let mut n = screen.len().min(cap);
    while n > 0 && !screen.is_char_boundary(n) {
        n -= 1;
    }
    if n == 0 {
        return 0;
    }
    unsafe {
        ptr::copy_nonoverlapping(screen.as_ptr(), buf, n);
        let out = slice::from_raw_parts(buf, n);
        debug_assert!(std::str::from_utf8(out).is_ok());
    }
    n
}
