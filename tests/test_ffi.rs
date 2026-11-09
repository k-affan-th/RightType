//! Integration tests for the OS-free C-ABI FFI layer (`righttype::ffi`).

use std::ptr;

use righttype::ffi::{
    righttype_engine_backspace, righttype_engine_boundary, righttype_engine_copy_screen,
    righttype_engine_free, righttype_engine_is_thai_layout, righttype_engine_key,
    righttype_engine_new, righttype_engine_reset, righttype_engine_screen_len,
    righttype_engine_switch_layout,
};

unsafe fn read_screen(handle: *const righttype::ffi::RightTypeHandle) -> String {
    let len = unsafe { righttype_engine_screen_len(handle) };
    let mut buf = vec![0u8; len];
    let written = unsafe { righttype_engine_copy_screen(handle, buf.as_mut_ptr(), buf.len()) };
    assert_eq!(written, len);
    String::from_utf8(buf).expect("screen copy must be valid UTF-8")
}

#[test]
fn ffi_null_pointer_safety() {
    unsafe {
        righttype_engine_free(ptr::null_mut());
        assert!(!righttype_engine_key(ptr::null_mut(), b'a'));
        assert!(!righttype_engine_boundary(ptr::null_mut(), b' '));
        assert!(!righttype_engine_backspace(ptr::null_mut()));
        assert!(!righttype_engine_switch_layout(ptr::null_mut(), true));
        assert!(!righttype_engine_is_thai_layout(ptr::null()));
        assert!(!righttype_engine_reset(ptr::null_mut()));
        assert_eq!(righttype_engine_screen_len(ptr::null()), 0);
        let mut buf = [0u8; 16];
        assert_eq!(
            righttype_engine_copy_screen(ptr::null(), buf.as_mut_ptr(), buf.len()),
            0
        );
    }
}

#[test]
fn ffi_converts_wrong_layout_thai_and_english_runs() {
    unsafe {
        let handle = righttype_engine_new(false);
        assert!(!handle.is_null());
        assert!(!righttype_engine_is_thai_layout(handle));

        // Reject non-printable or space bytes in `righttype_engine_key`.
        assert!(!righttype_engine_key(handle, b' '));
        assert!(!righttype_engine_key(handle, 0));
        assert!(!righttype_engine_boundary(handle, b'a'));

        // Type `l;ylfu ` ("สวัสดี ") on US QWERTY.
        for &b in b"l;ylfu" {
            assert!(righttype_engine_key(handle, b));
        }
        assert!(righttype_engine_boundary(handle, b' '));
        assert_eq!(read_screen(handle), "สวัสดี ");
        assert!(righttype_engine_is_thai_layout(handle));

        // Truncated buffer copy never splits a 3-byte Thai UTF-8 character.
        let mut tiny = [0u8; 5];
        let n = righttype_engine_copy_screen(handle, tiny.as_mut_ptr(), tiny.len());
        assert_eq!(n, 3);
        assert_eq!(std::str::from_utf8(&tiny[..n]).unwrap(), "ส");

        // Reset clears the screen and preserves validity.
        assert!(righttype_engine_reset(handle));
        assert_eq!(righttype_engine_screen_len(handle), 0);

        righttype_engine_free(handle);
    }
}
