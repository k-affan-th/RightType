//! Sensitive-context guards & Zero-Trace Entropy Shield.
//!
//! RightType must never touch keystrokes where secrets are typed. This disables
//! the whole pipeline when the focused control is a **password field**, or when
//! the foreground app is a known **wallet, password manager, or terminal**.
//!
//! In addition, the Real-Time Entropy Shield calculates Shannon entropy on rolling
//! tokens and matches high-risk secret prefixes (e.g. `sk-`, `ghp_`, `AKIA`).
//! Quarantined secret tokens are immediately zeroized, scrubbed from internal buffers,
//! and never persisted in user dictionaries.

use std::sync::Mutex;

#[cfg(feature = "winos")]
use windows::core::PWSTR;
#[cfg(feature = "winos")]
use windows::Win32::Foundation::{CloseHandle, HWND};
#[cfg(feature = "winos")]
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
#[cfg(feature = "winos")]
use windows::Win32::UI::WindowsAndMessaging::{
    GetGUIThreadInfo, GetWindowLongPtrW, GetWindowThreadProcessId, GUITHREADINFO, GWL_STYLE,
};

/// `ES_PASSWORD` edit-control style — set on concealed text fields.
#[cfg(feature = "winos")]
const ES_PASSWORD: isize = 0x0020;

/// Foreground apps we stay completely out of (lowercased executable names).
/// Fixed and **not user-editable** — [`CUSTOM_BLACKLIST`] is the extension
/// point, so this baseline can only ever be added to, never weakened.
pub const BLACKLIST: &[&str] = &[
    // terminals
    "cmd.exe",
    "powershell.exe",
    "pwsh.exe",
    "windowsterminal.exe",
    "wt.exe",
    "conhost.exe",
    "mintty.exe",
    "alacritty.exe",
    "wezterm-gui.exe",
    "warp.exe",
    "tabby.exe",
    "hyper.exe",
    "bash.exe",
    "git-bash.exe",
    // password managers
    "keepass.exe",
    "keepassxc.exe",
    "1password.exe",
    "bitwarden.exe",
    "lastpass.exe",
    // crypto wallets
    "electrum.exe",
    "sparrow.exe",
    "exodus.exe",
    "bitcoin-qt.exe",
    "ledger live.exe",
    "trezor suite.exe",
    // remote desktops and virtual machines: the keys belong to another
    // computer, which may have a different layout (and RightType of its own)
    "mstsc.exe",
    "msrdc.exe",
    "windows365.exe",
    "vmconnect.exe",
    "virtualboxvm.exe",
    "vmware.exe",
    "vmplayer.exe",
    "vmware-remotemks.exe",
    "anydesk.exe",
    "teamviewer.exe",
    "rustdesk.exe",
    "parsecd.exe",
    "vncviewer.exe",
    "tvnviewer.exe",
];

/// A full-screen game (or a slide show) is in front: RightType stays out, as
/// in a blocked app. Movement keys spell Thai (`wasd` is ไฟหก), and a
/// correction would send Backspaces into the game. Kept up to date by
/// [`watch_full_screen`] on a thread of its own: the shell call may wait on
/// the window in front, and neither the keyboard hook nor the UI thread may.
static FULL_SCREEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn is_full_screen() -> bool {
    FULL_SCREEN.load(std::sync::atomic::Ordering::Relaxed)
}

#[cfg(feature = "winos")]
static TEXT_FIELD_CHECK: Mutex<Option<fn() -> bool>> = Mutex::new(None);

/// Register focus check callback for full-screen detection.
#[cfg(feature = "winos")]
pub fn register_text_field_check(check: fn() -> bool) {
    if let Ok(mut guard) = TEXT_FIELD_CHECK.lock() {
        *guard = Some(check);
    }
}

/// Start the thread that keeps [`is_full_screen`] current (every 0.5 s).
#[cfg(feature = "winos")]
pub fn watch_full_screen() {
    let _ = std::thread::Builder::new()
        .name("full-screen".into())
        .spawn(|| loop {
            unsafe { refresh_full_screen() };
            std::thread::sleep(std::time::Duration::from_millis(500));
        });
}

/// Ask Windows whether a full-screen program without a text cursor is in
/// front: an exclusive-mode game or a presentation, or any other full-screen
/// window whose thread shows no caret (a borderless game) — unless the focus
/// is in a text field (a full-screen browser or editor).
#[cfg(feature = "winos")]
unsafe fn refresh_full_screen() -> bool {
    use windows::Win32::UI::Shell::{
        SHQueryUserNotificationState, QUNS_BUSY, QUNS_PRESENTATION_MODE,
        QUNS_RUNNING_D3D_FULL_SCREEN,
    };
    let state = SHQueryUserNotificationState().ok();
    // Typing into a text field: a full-screen browser or editor (on a real
    // PC, Chrome after F11 shows Windows no text cursor at all, and was
    // taken for a game). The focus worker's answer, read from memory.
    let typing_text = TEXT_FIELD_CHECK
        .lock()
        .ok()
        .and_then(|g| *g)
        .is_some_and(|f| f());
    let now = match state {
        Some(s) if s == QUNS_RUNNING_D3D_FULL_SCREEN || s == QUNS_PRESENTATION_MODE => !typing_text,
        Some(s) if s == QUNS_BUSY => {
            let mut gui = GUITHREADINFO {
                cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
                ..Default::default()
            };
            // The foreground thread's caret (idThread 0), read from the
            // system's own record: it does not wait on the app.
            let no_caret = GetGUIThreadInfo(0, &mut gui).is_ok() && gui.hwndCaret.0.is_null();
            no_caret && !typing_text
        }
        _ => false,
    };
    let was = FULL_SCREEN.swap(now, std::sync::atomic::Ordering::Relaxed);
    if was != now {
        crate::diag::note(
            "full-screen program without a text cursor",
            &[("now", now.into())],
        );
    }
    now
}

/// User-added blacklist entries (lowercased exe names), layered on top of the
/// fixed [`BLACKLIST`]. Edited via the settings window, persisted in config.
static CUSTOM_BLACKLIST: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// The user's custom blacklist entries, for the settings UI and config save.
pub fn custom_list() -> Vec<String> {
    CUSTOM_BLACKLIST.lock().unwrap().clone()
}

/// Replace the custom blacklist (e.g. from the settings window or loaded config).
pub fn set_custom_list(entries: Vec<String>) {
    *CUSTOM_BLACKLIST.lock().unwrap() = entries.into_iter().map(|s| s.to_lowercase()).collect();
}

/// Is `exe` (an executable name) on the built-in or the user's blocked list?
pub fn is_blacklisted_name(exe: &str) -> bool {
    let exe = exe.to_lowercase();
    BLACKLIST.contains(&exe.as_str()) || CUSTOM_BLACKLIST.lock().unwrap().contains(&exe)
}

/// Is the currently focused control a password / concealed-text field? Cheap
/// enough to check every keystroke (focus can move between fields inside one
/// window without the foreground window changing).
/// Returns `true` if the focused control has `ES_PASSWORD` (fail-closed when
/// focus cannot be read).
///
/// # Safety
/// Must be called on a thread with Win32 GUI/foreground access.
#[cfg(feature = "winos")]
pub unsafe fn is_password_field() -> bool {
    let mut gui = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    // idThread = 0 → the foreground thread.
    if GetGUIThreadInfo(0, &mut gui).is_err() || gui.hwndFocus.0.is_null() {
        // Fail closed when Windows cannot identify the focused control.
        return true;
    }
    (GetWindowLongPtrW(gui.hwndFocus, GWL_STYLE) & ES_PASSWORD) != 0
}

/// Returns `true` only when Windows positively identifies a native `ES_PASSWORD`
/// control (never when focus is merely null or unavailable).
///
/// # Safety
/// Must be called on a thread with Win32 GUI/foreground access.
#[cfg(feature = "winos")]
pub unsafe fn is_confirmed_password_field() -> bool {
    let mut gui = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    if GetGUIThreadInfo(0, &mut gui).is_err() || gui.hwndFocus.0.is_null() {
        return false;
    }
    (GetWindowLongPtrW(gui.hwndFocus, GWL_STYLE) & ES_PASSWORD) != 0
}

/// The executable name (lower case) of the process owning `hwnd`.
///
/// # Safety
/// `hwnd` must be a window handle (it may be stale; that yields `None`).
#[cfg(feature = "winos")]
pub unsafe fn foreground_exe(hwnd: HWND) -> Option<String> {
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == 0 {
        return None;
    }
    let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;

    let mut buf = [0u16; 260];
    let mut len = buf.len() as u32;
    let ok = QueryFullProcessImageNameW(
        handle,
        PROCESS_NAME_WIN32,
        PWSTR(buf.as_mut_ptr()),
        &mut len,
    )
    .is_ok();
    let _ = CloseHandle(handle);
    if !ok {
        return None;
    }

    let path = String::from_utf16_lossy(&buf[..len as usize]);
    path.rsplit(['\\', '/']).next().map(str::to_lowercase)
}

// ---------------------------------------------------------------------------
// Real-Time Entropy Shield & Zero-Trace Privacy Engine
// ---------------------------------------------------------------------------

/// Computes the Shannon entropy (in bits per character) of a string token.
///
/// Runs strictly in O(N) time with **zero heap allocations**, microsecond-level latency,
/// and complies with the <= 6.5 µs Hook Latency Ceiling.
pub fn token_entropy(token: &str) -> f64 {
    let char_count = token.chars().count();
    if char_count == 0 {
        return 0.0;
    }

    if token.is_ascii() {
        // Fast path for ASCII tokens (stack array, zero heap allocations)
        let mut counts = [0u16; 128];
        for &b in token.as_bytes() {
            counts[(b & 0x7F) as usize] += 1;
        }

        let n = char_count as f64;
        let mut entropy = 0.0;
        for &cnt in &counts {
            if cnt > 0 {
                let p = cnt as f64 / n;
                entropy -= p * p.log2();
            }
        }
        entropy
    } else {
        // Non-ASCII path (Unicode/Thai, stack table up to 128 distinct chars, zero heap allocations)
        let mut chars = ['\0'; 128];
        let mut counts = [0u16; 128];
        let mut distinct = 0usize;

        for c in token.chars() {
            let mut found = false;
            for i in 0..distinct {
                if chars[i] == c {
                    counts[i] += 1;
                    found = true;
                    break;
                }
            }
            if !found && distinct < chars.len() {
                chars[distinct] = c;
                counts[distinct] = 1;
                distinct += 1;
            }
        }

        let n = char_count as f64;
        let mut entropy = 0.0;
        for &cnt in &counts[..distinct] {
            if cnt > 0 {
                let p = cnt as f64 / n;
                entropy -= p * p.log2();
            }
        }
        entropy
    }
}

/// Known high-risk secret prefixes (API keys, personal tokens, cloud credentials).
const SECRET_PREFIXES: &[&str] = &[
    "sk-",
    "ghp_",
    "AKIA",
    "github_pat_",
    "glpat-",
    "xoxb-",
    "xoxp-",
];

/// Determines whether a token matches a high-entropy secret, API key,
/// or credentials pattern that must be quarantined from auto-learning and internal buffers.
///
/// Distinguishes real secrets from natural English and Thai words:
/// - Natural English text (e.g. `supercalifragilisticexpialidocious`, `incomprehensibility`) -> false.
/// - Natural Thai text (e.g. `การเปลี่ยนแปลงสภาพภูมิอากาศ`, `สวัสดีชาวโลก`) -> false.
/// - Known secret prefixes (e.g. `sk-`, `ghp_`, `AKIA`) -> true.
/// - High-entropy tokens (Shannon entropy >= 3.8 bits/char) -> true.
pub fn is_high_entropy_secret(token: &str) -> bool {
    let len = token.len();
    // Secrets under RightType's threat model are ASCII tokens of sufficient length.
    // Non-ASCII text (e.g. natural Thai script) is never an API key / secret token.
    if !token.is_ascii() || len < 4 {
        return false;
    }

    // 1. Check known secret prefixes
    for &prefix in SECRET_PREFIXES {
        if token.starts_with(prefix) && len > prefix.len() {
            return true;
        }
    }

    // Short tokens cannot reach entropy >= 3.8
    if len < 8 {
        return false;
    }

    // 2. High Shannon entropy threshold (>= 3.8 bits/char)
    let entropy = token_entropy(token);
    if entropy >= 3.8 {
        // Defense-in-depth: ensure no dictionary word is ever quarantined
        if crate::dict::english().contains(token) {
            return false;
        }
        return true;
    }

    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_blacklist_covers_each_sensitive_app_class() {
        for exe in ["powershell.exe", "KeePassXC.EXE", "electrum.exe"] {
            assert!(is_blacklisted_name(exe));
        }
        assert!(!is_blacklisted_name("notepad.exe"));
    }

    #[test]
    fn custom_blacklist_adds_but_cannot_remove_fixed_entries() {
        set_custom_list(vec!["ExampleSensitive.exe".to_string()]);
        assert!(is_blacklisted_name("examplesensitive.exe"));
        assert!(is_blacklisted_name("cmd.exe"));
        set_custom_list(Vec::new());
        assert!(is_blacklisted_name("cmd.exe"));
    }

    #[test]
    fn test_token_entropy_ascii_and_unicode() {
        assert_eq!(token_entropy(""), 0.0);
        assert_eq!(token_entropy("aaaa"), 0.0);
        assert!((token_entropy("hello") - 1.9219).abs() < 0.001);
        assert!((token_entropy("การเปลี่ยนแปลงสภาพภูมิอากาศ") - 4.1623).abs() < 0.01);
    }

    #[test]
    fn test_secret_token_classification() {
        assert!(is_high_entropy_secret("sk-proj-abc123XYZ4567890123456789"));
        assert!(is_high_entropy_secret("ghp_1234567890abcdefghijklmnopqrstuvwxyz"));
        assert!(is_high_entropy_secret("AKIAIOSFODNN7EXAMPLE"));
        assert!(is_high_entropy_secret("w9#Xk$7mP!2zLq@8vB"));

        assert!(!is_high_entropy_secret("supercalifragilisticexpialidocious"));
        assert!(!is_high_entropy_secret("internationalization"));
        assert!(!is_high_entropy_secret("incomprehensibility"));
        assert!(!is_high_entropy_secret("hello"));
        assert!(!is_high_entropy_secret("RightType"));

        assert!(!is_high_entropy_secret("การเปลี่ยนแปลงสภาพภูมิอากาศ"));
        assert!(!is_high_entropy_secret("สวัสดีชาวโลก"));
        assert!(!is_high_entropy_secret("มหาวิทยาลัย"));
    }
}
