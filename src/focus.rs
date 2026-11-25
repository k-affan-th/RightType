//! Focus-based password-field detection via UI Automation — Windows only.
//!
//! `ES_PASSWORD` (in `safety`) only sees native edit controls; password fields in
//! browsers, Electron, and UWP apps are not Win32 controls, so the user's question
//! "how do you even know it's a password box in a browser?" is exactly right — by
//! style alone, we can't. UI Automation *does* expose their `IsPassword` property,
//! but UIA is far too slow to call per keystroke. So we install a **WinEvent focus
//! hook** and query UIA only when focus moves, caching the answer in an atomic the
//! keyboard hook reads for free.
//!
//! Failure is conservative: if COM/UIA init or a query fails, the cache remains
//! `UNKNOWN` and the keyboard pipeline treats the field as protected until UIA
//! explicitly reports a safe focus.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, AtomicU8, Ordering};

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
    COINIT_MULTITHREADED,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, SetWinEventHook, UIA_DataItemControlTypeId,
    UIA_ListItemControlTypeId, UIA_MenuItemControlTypeId, UIA_TreeItemControlTypeId,
    UnhookWinEvent, HWINEVENTHOOK, UIA_CONTROLTYPE_ID,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EVENT_OBJECT_FOCUS, EVENT_SYSTEM_FOREGROUND, WINEVENT_OUTOFCONTEXT,
};

const FIELD_UNKNOWN: u8 = 0;
const FIELD_SAFE: u8 = 1;
const FIELD_PASSWORD: u8 = 2;

/// Cached UIA result, read cheaply by the keyboard hook on every keystroke.
static FIELD_STATUS: AtomicU8 = AtomicU8::new(FIELD_UNKNOWN);
/// The focused field completes what is typed in place — a browser address
/// bar, which selects its suggestion after the caret. See [`completes_inline`].
static INLINE_COMPLETION: AtomicBool = AtomicBool::new(false);
/// The focused element is a place to type text (UI Automation says Edit or
/// Document). Lets a full-screen browser or editor be told from a game even
/// where Windows shows no text cursor for it.
static TEXT_FIELD: AtomicBool = AtomicBool::new(false);

/// Is the focused element a text field (per UI Automation)?
pub fn is_text_field() -> bool {
    TEXT_FIELD.load(Ordering::Relaxed)
}

/// Changes whenever Windows reports that the focused UI element changed.  The
/// keyboard hook uses this to invalidate text that belongs to an old caret,
/// including two controls inside the same top-level window.
static FOCUS_GENERATION: AtomicU64 = AtomicU64::new(0);

/// The focused field's identity (a hash of its UI Automation runtime id; 0
/// when unknown), for "Off in this field".
static FIELD_KEY: AtomicU64 = AtomicU64::new(0);
static OWN_FOCUSED_HWND: AtomicIsize = AtomicIsize::new(0);

/// Focused control HWND when focus is in one of RightType's own windows (`0`
/// otherwise). Updated on focus moves without touching UI Automation.
pub fn own_focused_hwnd() -> isize {
    OWN_FOCUSED_HWND.load(Ordering::Relaxed)
}

fn own_field_key(hwnd: isize) -> u64 {
    OWN_FIELD | (((hwnd as usize as u64) & 0x7FFF_FFFF_FFFF_FFFF) << 1)
}
/// Fields RightType was switched off in (palette → "Off in this field").
/// Identities only, in memory: gone when RightType exits.
static FIELDS_OFF: std::sync::Mutex<Vec<u64>> = std::sync::Mutex::new(Vec::new());
/// At most this many fields are remembered as off; the oldest goes first.
const MAX_FIELDS_OFF: usize = 32;

/// The focused field's identity, or 0 when UI Automation does not say.
pub fn field_key() -> u64 {
    FIELD_KEY.load(Ordering::Relaxed)
}

/// Is RightType switched off in the focused field?
pub fn field_is_off() -> bool {
    is_off(field_key())
}

/// Is RightType switched off in the field `key`?
pub fn is_off(key: u64) -> bool {
    key != 0 && FIELDS_OFF.lock().is_ok_and(|f| f.contains(&key))
}

/// Switch RightType off (or back on) in the field `key`.
pub fn set_field_off(key: u64, off: bool) {
    if key == 0 {
        return;
    }
    let Ok(mut fields) = FIELDS_OFF.lock() else {
        return;
    };
    fields.retain(|&k| k != key);
    if off {
        if fields.len() == MAX_FIELDS_OFF {
            fields.remove(0);
        }
        fields.push(key);
    }
}

/// A field's identity: its runtime id, hashed (FNV-1a). Unique while the
/// element exists; a page that rebuilds its fields gives them new ones.
unsafe fn runtime_key(element: &IUIAutomationElement) -> u64 {
    use windows::Win32::System::Ole::{
        SafeArrayDestroy, SafeArrayGetElement, SafeArrayGetLBound, SafeArrayGetUBound,
    };
    let Ok(sa) = element.GetRuntimeId() else {
        return 0;
    };
    if sa.is_null() {
        return 0;
    }
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    if let (Ok(lo), Ok(hi)) = (SafeArrayGetLBound(sa, 1), SafeArrayGetUBound(sa, 1)) {
        for i in lo..=hi {
            let mut v = 0i32;
            if SafeArrayGetElement(sa, &i, &mut v as *mut i32 as *mut _).is_ok() {
                for b in v.to_le_bytes() {
                    hash = (hash ^ u64::from(b)).wrapping_mul(0x100_0000_01b3);
                }
            }
        }
    }
    let _ = SafeArrayDestroy(sa);
    hash.max(1)
}

thread_local! {
    static UIA: RefCell<Option<IUIAutomation>> = const { RefCell::new(None) };
    static HOOK: RefCell<Option<HWINEVENTHOOK>> = const { RefCell::new(None) };
    /// The element that last took focus as a field (see [`moves_to_another_field`]).
    static FIELD: RefCell<Option<IUIAutomationElement>> = const { RefCell::new(None) };
}

/// Where the focused password field is on screen (for the TH / CAPS tag
/// next to it); set when focus moves into one.
static PASSWORD_BOX: std::sync::Mutex<Option<windows::Win32::Foundation::RECT>> =
    std::sync::Mutex::new(None);

/// The focused password field's box, when focus is in one and the app
/// said where it is.
pub fn password_box() -> Option<windows::Win32::Foundation::RECT> {
    if FIELD_STATUS.load(Ordering::Relaxed) != FIELD_PASSWORD {
        return None;
    }
    *PASSWORD_BOX.lock().unwrap()
}

/// Is the currently focused element a password field (per UIA)?
pub fn is_password_field() -> bool {
    status_is_protected(FIELD_STATUS.load(Ordering::Relaxed))
}

/// Is the currently focused element confirmed to be `FIELD_PASSWORD` (not
/// merely `FIELD_UNKNOWN`)?
pub fn is_confirmed_password_field() -> bool {
    FIELD_STATUS.load(Ordering::Relaxed) == FIELD_PASSWORD
}

fn status_is_protected(status: u8) -> bool {
    status != FIELD_SAFE
}

/// Does the focused field fill in the rest of what is typed and select it
/// (a browser address bar with a matching history entry)? The first
/// Backspace of a correction would then only remove that selection and leave
/// one mistyped character behind, so [`crate::inject`] clears it first.
pub fn completes_inline() -> bool {
    INLINE_COMPLETION.load(Ordering::Relaxed)
}

/// The kind of field the focus is in, for the outcome ledger only. Read at a
/// rewrite (rare), set where the focus change is already looked at; nothing
/// on the keyboard path asks UI Automation for it.
pub fn field_kind() -> righttype::ledger::Field {
    use righttype::ledger::Field;
    match FIELD_KIND.load(Ordering::Relaxed) {
        1 => Field::Search,
        2 => Field::Combo,
        3 => Field::Address,
        _ => Field::Edit,
    }
}

static FIELD_KIND: AtomicU8 = AtomicU8::new(0);

/// Tell the kinds of field apart by what UI Automation already reported for
/// the focused element: its class, automation id and whether its control type
/// is a combo box. An address bar wins over a search box (a browser's omnibox
/// is both).
fn classify_field(
    class_name: &str,
    automation_id: &str,
    is_combo_type: bool,
) -> righttype::ledger::Field {
    use righttype::ledger::Field;
    let has = |needle: &str| {
        class_name.to_ascii_lowercase().contains(needle)
            || automation_id.to_ascii_lowercase().contains(needle)
    };
    if is_inline_completing(class_name, automation_id)
        || has("omnibox")
        || has("urlbar")
        || has("addressband")
    {
        Field::Address
    } else if is_combo_type || has("combobox") || has("comboex") || has("combolbox") {
        Field::Combo
    } else if has("search") {
        Field::Search
    } else {
        Field::Edit
    }
}

/// Address bars that complete inline, by UI Automation class name
/// (Chromium: Chrome, Edge, Brave, Opera, Vivaldi) or automation id (Firefox).
fn is_inline_completing(class_name: &str, automation_id: &str) -> bool {
    class_name == "OmniboxViewViews" || automation_id == "urlbar-input"
}

/// Monotonically increasing identity for the current focused UI element.
///
/// This is deliberately cheaper than querying UI Automation from the keyboard
/// hook.  It is best-effort: native controls still have the top-level-window
/// guard in the hook if an app does not publish focus events.
pub fn generation() -> u64 {
    FOCUS_GENERATION.load(Ordering::Relaxed)
}

/// Initialise COM + UIA and install the focus hook. Best-effort.
///
/// # Safety
/// UI thread only; call [`disarm`] before exit.
pub unsafe fn arm() {
    let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    if let Ok(uia) =
        CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
    {
        bound_waits(&uia);
        UIA.with(|u| *u.borrow_mut() = Some(uia));
    }
    start_worker();
    wake_worker();
    let _ = context_worker();
    let hook = SetWinEventHook(
        EVENT_OBJECT_FOCUS,
        EVENT_OBJECT_FOCUS,
        None,
        Some(on_focus),
        0,
        0,
        WINEVENT_OUTOFCONTEXT,
    );
    HOOK.with(|h| *h.borrow_mut() = Some(hook));
    // Another window to the front: its app's own keyboard applies again,
    // whether or not its field changes (CI: Notepad back from the taskbar
    // kept the field it had, so no focus move was seen).
    let fg = SetWinEventHook(
        EVENT_SYSTEM_FOREGROUND,
        EVENT_SYSTEM_FOREGROUND,
        None,
        Some(on_foreground),
        0,
        0,
        WINEVENT_OUTOFCONTEXT,
    );
    FG_HOOK.with(|h| *h.borrow_mut() = Some(fg));
}

thread_local! {
    static FG_HOOK: std::cell::RefCell<Option<HWINEVENTHOOK>> = const { std::cell::RefCell::new(None) };
}

unsafe extern "system" fn on_foreground(
    _hook: HWINEVENTHOOK,
    _event: u32,
    hwnd: HWND,
    _idobj: i32,
    _idchild: i32,
    _thread: u32,
    _time: u32,
) {
    crate::hook::e2e_trace(format!("window to the front: {:#x}", hwnd.0 as usize));
    notify(WM_APP_TO_FRONT);
}

/// Where the focus worker reports "the caret moved to another field", so the
/// per-field habit switch runs on the UI thread (the hook's state lives
/// there). Set by the tray once its window exists.
static NOTIFY_HWND: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
/// Posted to [`NOTIFY_HWND`] when the caret moved to another field.
pub const WM_FOCUS_MOVED: u32 = 0x8000 + 0x551;
/// Posted to [`NOTIFY_HWND`] when another window came to the front, even
/// to the field it had before (an app's own keyboard applies then).
pub const WM_APP_TO_FRONT: u32 = 0x8000 + 0x552;

fn notify(msg: u32) {
    let hwnd = NOTIFY_HWND.load(Ordering::Acquire);
    if hwnd != 0 {
        let _ = unsafe {
            windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                HWND(hwnd as *mut _),
                msg,
                windows::Win32::Foundation::WPARAM(0),
                windows::Win32::Foundation::LPARAM(0),
            )
        };
    }
}

pub fn set_notify_window(hwnd: isize) {
    NOTIFY_HWND.store(hwnd, Ordering::Release);
}

static WORKER: std::sync::OnceLock<std::sync::mpsc::SyncSender<()>> = std::sync::OnceLock::new();
/// Focus events seen, and how many of them the worker has answered.
static ASKED: AtomicU64 = AtomicU64::new(0);
static ANSWERED: AtomicU64 = AtomicU64::new(0);
/// When the oldest unanswered focus question was asked.
static ASKED_AT: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
/// How long after a focus change keys may wait for the focus answer.
const SETTLE_LIMIT: std::time::Duration = std::time::Duration::from_millis(150);

/// Before the keyboard hook handles a key: let the focus worker finish with
/// the focus events that came before it, for at most `max`. The answers (a
/// new field, a password field) must apply to the keys typed after the
/// click; without the wait the first word of a field went uncorrected (CI).
/// Normally a few milliseconds. A question open longer than `SETTLE_LIMIT`
/// is an app slow to answer (CI: 3.7 s for a Notepad just started), and
/// waiting for it on every key made keys queue up until Windows skipped the
/// hook for some: then there is no wait, and the caller passes the key
/// through (see [`has_current_answer`]).
pub fn settle(max: std::time::Duration) {
    let max = crate::hook::budget_left(max);
    let asked = ASKED.load(Ordering::Acquire);
    if ANSWERED.load(Ordering::Acquire) >= asked {
        return;
    }
    let open_for = ASKED_AT
        .lock()
        .ok()
        .and_then(|at| *at)
        .map_or(std::time::Duration::ZERO, |at| at.elapsed());
    if open_for > SETTLE_LIMIT {
        return;
    }
    let until = std::time::Instant::now() + max.min(SETTLE_LIMIT - open_for);
    while ANSWERED.load(Ordering::Acquire) < asked && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

/// A newer focus event invalidates the worker's previous answer immediately.
/// A late answer for an older event cannot make that context current again.
pub fn has_current_answer() -> bool {
    let asked = ASKED.load(Ordering::Acquire);
    ANSWERED.load(Ordering::Acquire) == asked && ASKED.load(Ordering::Acquire) == asked
}

/// The focus questions (which element, is it a password field, does it
/// complete inline) go to the app through UI Automation, which waits on the
/// app — seconds for a hung one, and the cap set on the client does not
/// cover GetFocusedElement (CI's slow-window test: the UI thread, and with it
/// the keyboard hook and the tray, stuck there). So they are asked on a
/// thread of their own; the hook reads the answers from atomics.
fn start_worker() {
    let (tx, rx) = std::sync::mpsc::sync_channel::<()>(1);
    if WORKER.set(tx).is_err() {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("focus".into())
        .spawn(move || {
            while rx.recv().is_ok() {
                // Focus events come in bursts: answer once for all of them.
                while rx.try_recv().is_ok() {}
                let asked = ASKED.load(Ordering::Acquire);
                unsafe { on_focus_inner() };
                ANSWERED.fetch_max(asked, Ordering::AcqRel);
            }
        });
}

/// When the newest focus event came, and when the event behind the last
/// move to another field came (the move happened then, however late the
/// answer).
static LAST_EVENT_AT: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
static MOVE_EVENT_AT: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);

/// When the focus event behind the latest [`generation`] came.
pub fn moved_at() -> Option<std::time::Instant> {
    MOVE_EVENT_AT.lock().ok().and_then(|at| *at)
}

/// Ask the focus worker to look again (never waits; a pending ask covers it).
fn wake_worker() {
    // The oldest question still open is the one `settle` measures from.
    if ANSWERED.load(Ordering::Acquire) >= ASKED.load(Ordering::Acquire) {
        if let Ok(mut at) = ASKED_AT.lock() {
            *at = Some(std::time::Instant::now());
        }
    }
    ASKED.fetch_add(1, Ordering::AcqRel);
    if let Ok(mut at) = LAST_EVENT_AT.lock() {
        *at = Some(std::time::Instant::now());
    }
    if let Some(tx) = WORKER.get() {
        let _ = tx.try_send(());
    }
}

/// Remove the focus hook.
///
/// # Safety
/// Same thread that called [`arm`].
pub unsafe fn disarm() {
    HOOK.with(|h| {
        if let Some(hook) = h.borrow_mut().take() {
            let _ = UnhookWinEvent(hook);
        }
    });
    FG_HOOK.with(|h| {
        if let Some(hook) = h.borrow_mut().take() {
            let _ = UnhookWinEvent(hook);
        }
    });
}

unsafe extern "system" fn on_focus(
    _hook: HWINEVENTHOOK,
    _event: u32,
    hwnd: HWND,
    idobj: i32,
    idchild: i32,
    _thread: u32,
    _time: u32,
) {
    thread_local!(static DEPTH: std::cell::Cell<u32> = const { std::cell::Cell::new(0) });
    let depth = DEPTH.with(|d| d.replace(d.get() + 1));
    crate::hook::e2e_trace(format!(
        "focus event from hwnd={:#x} obj={idobj} child={idchild} depth={depth}",
        hwnd.0 as usize
    ));
    wake_worker();
    // One of RightType's own windows: a settings page follows Tab.
    let own = !hwnd.0.is_null()
        && windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(hwnd, None)
            == windows::Win32::System::Threading::GetCurrentThreadId();
    if own {
        crate::ui::focus_moved_to(hwnd);
    }
    DEPTH.with(|d| d.set(depth));
}

/// The field key bit standing for "one of RightType's own windows". Combined
/// with the focused control HWND so switching between two Edit boxes inside
/// Settings registers as moving to another field.
const OWN_FIELD: u64 = 1;

/// Focused HWND when keyboard focus is inside one of RightType's own windows.
/// Asked of Windows (`GetGUIThreadInfo`), not taken from the focus event:
/// RightType's hints raise focus events of their own while the app keeps
/// focus, and taking those left browser fields unchecked.
unsafe fn own_window_in_front() -> Option<HWND> {
    use windows::Win32::UI::WindowsAndMessaging::{GetGUIThreadInfo, GUITHREADINFO};
    let fg = windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow();
    let tid = if !fg.0.is_null() {
        windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(fg, None)
    } else {
        0
    };
    let mut info = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    let focused = if GetGUIThreadInfo(tid, &mut info).is_ok() && !info.hwndFocus.0.is_null() {
        info.hwndFocus
    } else {
        fg
    };
    if focused.0.is_null() {
        return None;
    }
    let mut pid = 0u32;
    windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(focused, Some(&mut pid));
    (pid != 0 && pid == windows::Win32::System::Threading::GetCurrentProcessId()).then_some(focused)
}

unsafe fn own_hwnd_is_text_edit(hwnd: HWND) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::GetClassNameW;
    let mut cls = [0u16; 32];
    let len = GetClassNameW(hwnd, &mut cls);
    if len <= 0 {
        return false;
    }
    let name = String::from_utf16_lossy(&cls[..len as usize]);
    name.eq_ignore_ascii_case("Edit") || name.to_ascii_lowercase().starts_with("richedit")
}

/// On the focus worker thread.
unsafe fn on_focus_inner() {
    let started = std::time::Instant::now();
    let event_at = LAST_EVENT_AT.lock().ok().and_then(|at| *at);
    // One of RightType's own windows (the palette, the shortcut list,
    // Settings): its controls are served by the UI thread, which also runs
    // the keyboard hook, so asking UI Automation about them made the hook
    // late, and Windows let a key go past it (CI: the palette searched for
    // `tet the keyboard`, the S lost while its rows moved). Classify Edit vs
    // non-Edit controls directly with `GetClassNameW` — zero UIA cost.
    let own = own_window_in_front();
    OWN_FOCUSED_HWND.store(own.map_or(0, |h| h.0 as isize), Ordering::Relaxed);
    let moved = if let Some(hwnd) = own {
        FIELD.with(|f| *f.borrow_mut() = None);
        let key = own_field_key(hwnd.0 as isize);
        FIELD_KEY.swap(key, Ordering::Relaxed) != key
    } else {
        moves_to_another_field()
    };
    if moved {
        if let Ok(mut at) = MOVE_EVENT_AT.lock() {
            *at = event_at;
        }
        FOCUS_GENERATION.fetch_add(1, Ordering::Relaxed);
        if let Some(hwnd) = own {
            let is_edit = own_hwnd_is_text_edit(hwnd);
            FIELD_STATUS.store(FIELD_SAFE, Ordering::Relaxed);
            TEXT_FIELD.store(is_edit, Ordering::Relaxed);
            EDITING.store(is_edit, Ordering::Relaxed);
            INLINE_COMPLETION.store(false, Ordering::Relaxed);
            FIELD_KIND.store(0, Ordering::Relaxed);
            crate::hook::e2e_trace(format!(
                "field status: RightType's own window (hwnd={:#x} edit={is_edit})",
                hwnd.0 as usize
            ));
        } else {
            refresh_status();
        }
    }
    crate::hook::e2e_trace(format!(
        "focus event handled in {} ms (moved={moved})",
        started.elapsed().as_millis()
    ));
    if !moved {
        return;
    }
    righttype::diag::note(
        "caret moved to another field",
        &[("password", is_password_field().into())],
    );
    // After the password check above: the habit switch never runs in one.
    // It changes the hook's state, so it runs on the UI thread.
    notify(WM_FOCUS_MOVED);
}

/// Whether a focus event means the caret went to another field.
///
/// Not when the element is the field that already had focus, nor when it is
/// a row of a list or menu: a browser's address-bar suggestions give the
/// highlighted row accessibility focus (so screen readers read it out) while
/// the keys still go to the address bar. Edge does that on almost every
/// keystroke, and counting it as a move made RightType forget the word being
/// typed and convert only its end (`l;ylfu` became `l;ัสดี`). Such events
/// also leave the password status alone: it still describes the field.
unsafe fn moves_to_another_field() -> bool {
    let uia = uia_here();
    UIA.with(|_| {
        let Some(uia) = uia else {
            return true;
        };
        let Ok(element) = uia.GetFocusedElement() else {
            FIELD.with(|f| *f.borrow_mut() = None);
            FIELD_KEY.store(0, Ordering::Relaxed);
            return true;
        };
        let same = FIELD.with(|f| {
            f.borrow().as_ref().is_some_and(|last| {
                uia.CompareElements(last, &element)
                    .map(|b| b.as_bool())
                    .unwrap_or(false)
            })
        });
        let row = element.CurrentControlType().is_ok_and(is_list_row);
        crate::hook::e2e_trace(format!("focus event: same={same} row={row}"));
        if same || row {
            return false;
        }
        FIELD_KEY.store(runtime_key(&element), Ordering::Relaxed);
        FIELD.with(|f| *f.borrow_mut() = Some(element));
        true
    })
}

/// Does `el` show a text caret now (UI Automation's caret range is
/// active)? A page or canvas that is only looked at has none.
unsafe fn has_active_caret(el: &IUIAutomationElement) -> bool {
    use windows::Win32::UI::Accessibility::{IUIAutomationTextPattern2, UIA_TextPattern2Id};
    let Ok(pattern) = el.GetCurrentPatternAs::<IUIAutomationTextPattern2>(UIA_TextPattern2Id)
    else {
        return false;
    };
    let mut active = windows::Win32::Foundation::BOOL(0);
    pattern.GetCaretRange(&mut active).is_ok() && active.as_bool()
}

/// Is focus on text being edited (an edit box, or a document with a
/// caret), as opposed to a canvas, a button or a page only read?
pub fn is_editing() -> bool {
    EDITING.load(Ordering::Relaxed)
}

static EDITING: AtomicBool = AtomicBool::new(false);

/// Rows of a list, menu, grid or tree: what a suggestion dropdown is made of.
fn is_list_row(control_type: UIA_CONTROLTYPE_ID) -> bool {
    [
        UIA_ListItemControlTypeId,
        UIA_MenuItemControlTypeId,
        UIA_DataItemControlTypeId,
        UIA_TreeItemControlTypeId,
    ]
    .contains(&control_type)
}

unsafe fn refresh_status() {
    let mut inline = false;
    let mut field_kind = righttype::ledger::Field::Edit;
    let mut text_field = false;
    let mut editing = false;
    let uia = uia_here();
    let status = UIA.with(|_| {
        uia.as_ref()
            .and_then(|uia| {
                let el = uia.GetFocusedElement().ok()?;
                let class = el
                    .CurrentClassName()
                    .map(|b| b.to_string())
                    .unwrap_or_default();
                let id = el
                    .CurrentAutomationId()
                    .map(|b| b.to_string())
                    .unwrap_or_default();
                inline = is_inline_completing(&class, &id);
                let kind = el.CurrentControlType().ok();
                field_kind = classify_field(
                    &class,
                    &id,
                    kind == Some(windows::Win32::UI::Accessibility::UIA_ComboBoxControlTypeId),
                );
                text_field = kind.is_some_and(|t| {
                    t == windows::Win32::UI::Accessibility::UIA_EditControlTypeId
                        || t == windows::Win32::UI::Accessibility::UIA_DocumentControlTypeId
                });
                editing = kind == Some(windows::Win32::UI::Accessibility::UIA_EditControlTypeId)
                    || has_active_caret(&el);
                let is_password = el.CurrentIsPassword().ok().map(|b| b.as_bool());
                if is_password == Some(true) {
                    if let Ok(r) = el.CurrentBoundingRectangle() {
                        *PASSWORD_BOX.lock().unwrap() = Some(r);
                    }
                }
                is_password
            })
            .map(|is_password| {
                if is_password {
                    FIELD_PASSWORD
                } else {
                    FIELD_SAFE
                }
            })
            .unwrap_or(FIELD_UNKNOWN)
    });
    crate::hook::e2e_trace(format!(
        "field status={status} inline={inline} text_field={text_field}"
    ));
    FIELD_STATUS.store(status, Ordering::Relaxed);
    TEXT_FIELD.store(text_field, Ordering::Relaxed);
    EDITING.store(editing, Ordering::Relaxed);
    INLINE_COMPLETION.store(inline, Ordering::Relaxed);
    FIELD_KIND.store(
        match field_kind {
            righttype::ledger::Field::Edit => 0,
            righttype::ledger::Field::Search => 1,
            righttype::ledger::Field::Combo => 2,
            righttype::ledger::Field::Address => 3,
        },
        Ordering::Relaxed,
    );
}

/// This thread's UI Automation client, made on first use. The UI thread's
/// is made by [`arm`]; the selection worker gets its own.
/// How long one UI Automation call may wait on an app. Windows' default is
/// several seconds per call: a hung app then held RightType's UI thread (and
/// with it the keyboard hook and the tray) for that long on every focus
/// change — CI's slow-window test caught it now and then. Nothing RightType
/// asks of an app is worth more than this.
const UIA_WAIT_MS: u32 = 500;

/// Cap this client's waits ([`UIA_WAIT_MS`]); needs Windows 8 or later
/// (IUIAutomation2), and is skipped where that is missing.
fn bound_waits(uia: &IUIAutomation) {
    use windows::core::Interface;
    if let Ok(two) = uia.cast::<windows::Win32::UI::Accessibility::IUIAutomation2>() {
        unsafe {
            let _ = two.SetConnectionTimeout(UIA_WAIT_MS);
            let _ = two.SetTransactionTimeout(UIA_WAIT_MS);
        }
    }
}

fn uia_here() -> Option<IUIAutomation> {
    UIA.with(|u| {
        if u.borrow().is_none() {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                if let Ok(uia) =
                    CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
                {
                    bound_waits(&uia);
                    *u.borrow_mut() = Some(uia);
                }
            }
        }
        u.borrow().clone()
    })
}

/// The text selected in the focused field, asked of the app through UI
/// Automation — without the clipboard, which Windows may keep in its
/// history, sync to other devices, and show to every program watching it.
/// `None` when the app does not say (no text pattern, nothing selected, a
/// password field). Any thread.
pub fn selected_text() -> Option<zeroize::Zeroizing<String>> {
    uia_selected_text().or_else(edit_selected_text)
}

fn uia_selected_text() -> Option<zeroize::Zeroizing<String>> {
    use windows::Win32::UI::Accessibility::{IUIAutomationTextPattern, UIA_TextPatternId};
    let step = |what: &str| crate::hook::e2e_trace(format!("selection (UIA): {what}"));
    let Some(uia) = uia_here() else {
        step("no UI Automation client");
        return None;
    };
    unsafe {
        let Ok(element) = uia.GetFocusedElement() else {
            step("no focused element");
            return None;
        };
        if element.CurrentIsPassword().map_or(true, |b| b.as_bool()) {
            step("password field (or unknown)");
            return None;
        }
        let Ok(pattern) =
            element.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
        else {
            step("no text pattern");
            return None;
        };
        let Ok(ranges) = pattern.GetSelection() else {
            step("no selection ranges");
            return None;
        };
        let mut text = zeroize::Zeroizing::new(String::new());
        for i in 0..ranges.Length().unwrap_or(0) {
            let range = ranges.GetElement(i).ok()?;
            text.push_str(&range.GetText(-1).ok()?.to_string());
        }
        if text.is_empty() {
            step("empty selection");
            return None;
        }
        Some(text)
    }
}

/// The whole text of the focused field, without selecting it: through UI
/// Automation, or from a standard text box. Read up to just past `max`
/// characters, so the caller can tell the field is longer; `None` for a
/// password field, or when the app does not say.
/// Any thread but the keyboard hook's.
pub fn field_text(max: usize) -> Option<zeroize::Zeroizing<String>> {
    use windows::Win32::UI::Accessibility::{IUIAutomationTextPattern, UIA_TextPatternId};
    use windows::Win32::UI::WindowsAndMessaging::{WM_GETTEXT, WM_GETTEXTLENGTH};
    use zeroize::Zeroize;
    let from_uia = || unsafe {
        let element = uia_here()?.GetFocusedElement().ok()?;
        if element.CurrentIsPassword().map_or(true, |b| b.as_bool()) {
            return None;
        }
        let pattern = element
            .GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
            .ok()?;
        let text = pattern.DocumentRange().ok()?.GetText(max as i32 + 1).ok()?;
        Some(zeroize::Zeroizing::new(text.to_string()))
    };
    let from_box = || {
        let tb = TextBox::focused().ok()?;
        let len = tb.ask(WM_GETTEXTLENGTH, 0, 0)?;
        let len = len.min(max * 2 + 2);
        let mut units = vec![0u16; len + 1];
        let got = tb
            .ask(WM_GETTEXT, units.len(), units.as_mut_ptr() as isize)?
            .min(len);
        let text = zeroize::Zeroizing::new(String::from_utf16_lossy(&units[..got]));
        units.zeroize();
        Some(text)
    };
    from_uia().or_else(from_box)
}

/// Select the `nth` (from 0) place `word` appears in the focused field,
/// found by its text through UI Automation, and check the selection holds
/// just that. Text, not character counts: one UI Automation "character"
/// can be a whole Thai cluster in some apps (Word), so counted positions
/// would land on the wrong letters. Any thread but the keyboard hook's.
pub fn select_in_field(word: &str, nth: usize) -> bool {
    use windows::core::BSTR;
    use windows::Win32::UI::Accessibility::{
        IUIAutomationTextPattern, TextPatternRangeEndpoint_End, TextPatternRangeEndpoint_Start,
        UIA_TextPatternId,
    };
    let select = || unsafe {
        let element = uia_here()?.GetFocusedElement().ok()?;
        if element.CurrentIsPassword().map_or(true, |b| b.as_bool()) {
            return None;
        }
        let pattern = element
            .GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
            .ok()?;
        let search = pattern.DocumentRange().ok()?;
        let needle = BSTR::from(word);
        for i in 0..=nth {
            let found = search.FindText(&needle, false, false).ok()?;
            if i == nth {
                let mut shown = found.GetText(-1).ok()?.to_string();
                let same = shown == word;
                zeroize::Zeroize::zeroize(&mut shown);
                if !same {
                    return None;
                }
                found.Select().ok()?;
                return Some(());
            }
            search
                .MoveEndpointByRange(
                    TextPatternRangeEndpoint_Start,
                    &found,
                    TextPatternRangeEndpoint_End,
                )
                .ok()?;
        }
        None
    };
    select().is_some()
}

/// Place the caret (empty selection) right after the `nth` (from 0) place
/// `word` appears in the focused field through UI Automation. Any thread but
/// the keyboard hook's.
pub fn place_caret_after_in_field(word: &str, nth: usize) -> bool {
    use windows::core::BSTR;
    use windows::Win32::UI::Accessibility::{
        IUIAutomationTextPattern, TextPatternRangeEndpoint_End, TextPatternRangeEndpoint_Start,
        UIA_TextPatternId,
    };
    let place = || unsafe {
        let element = uia_here()?.GetFocusedElement().ok()?;
        if element.CurrentIsPassword().map_or(true, |b| b.as_bool()) {
            return None;
        }
        let pattern = element
            .GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
            .ok()?;
        let search = pattern.DocumentRange().ok()?;
        let needle = BSTR::from(word);
        for i in 0..=nth {
            let found = search.FindText(&needle, false, false).ok()?;
            if i == nth {
                let mut shown = found.GetText(-1).ok()?.to_string();
                let same = shown == word;
                zeroize::Zeroize::zeroize(&mut shown);
                if !same {
                    return None;
                }
                found
                    .MoveEndpointByRange(
                        TextPatternRangeEndpoint_Start,
                        &found,
                        TextPatternRangeEndpoint_End,
                    )
                    .ok()?;
                found.Select().ok()?;
                return Some(());
            }
            search
                .MoveEndpointByRange(
                    TextPatternRangeEndpoint_Start,
                    &found,
                    TextPatternRangeEndpoint_End,
                )
                .ok()?;
        }
        None
    };
    place().is_some()
}

/// The focused standard Windows text box (Edit, RichEdit: classic and
/// Windows 11 Notepad, WordPad, many dialogs), which can be asked and told
/// things directly with its own messages — Windows copies their text
/// between processes. Never a password box.
pub struct TextBox {
    hwnd: windows::Win32::Foundation::HWND,
    rich: bool,
}

impl TextBox {
    #[cfg(feature = "hook-timing")]
    pub(crate) fn identity(&self) -> isize {
        self.hwnd.0 as isize
    }

    /// The focused window of the foreground app, when it is such a box.
    pub fn focused() -> Result<TextBox, &'static str> {
        use windows::Win32::UI::WindowsAndMessaging::{
            GetClassNameW, GetForegroundWindow, GetGUIThreadInfo, GetWindowLongW,
            GetWindowThreadProcessId, GUITHREADINFO, GWL_STYLE,
        };
        const ES_PASSWORD: i32 = 0x0020;
        unsafe {
            let thread = GetWindowThreadProcessId(GetForegroundWindow(), None);
            let mut gui = GUITHREADINFO {
                cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
                ..Default::default()
            };
            if GetGUIThreadInfo(thread, &mut gui).is_err() || gui.hwndFocus.0.is_null() {
                return Err("no focused window");
            }
            let hwnd = gui.hwndFocus;
            let mut class = [0u16; 64];
            let n = GetClassNameW(hwnd, &mut class) as usize;
            let class = String::from_utf16_lossy(&class[..n]);
            let rich = class.to_ascii_lowercase().starts_with("richedit");
            if !(class.eq_ignore_ascii_case("Edit") || rich) {
                return Err("not a text box");
            }
            if GetWindowLongW(hwnd, GWL_STYLE) & ES_PASSWORD != 0 {
                return Err("password box");
            }
            Ok(TextBox { hwnd, rich })
        }
    }

    /// Send `msg` and wait (bounded) for the answer.
    fn ask(&self, msg: u32, w: usize, l: isize) -> Option<usize> {
        self.ask_within(msg, w, l, 300)
    }

    fn ask_within(&self, msg: u32, w: usize, l: isize, ms: u32) -> Option<usize> {
        // Inside the keyboard hook, never past the key's budget.
        let ms = crate::hook::budget_left(std::time::Duration::from_millis(ms as u64)).as_millis()
            as u32;
        if ms == 0 {
            return None;
        }
        // While this waits, Windows may hand the keyboard hook the next key
        // on this thread (see `waiting_on_app`).
        struct Waiting(std::time::Instant);
        impl Drop for Waiting {
            fn drop(&mut self) {
                WAITING_ON_APP.with(|w| w.set(w.get() - 1));
                let us = self.0.elapsed().as_micros() as u64;
                WAIT_US.with(|w| w.set(w.get() + us));
            }
        }
        WAITING_ON_APP.with(|w| w.set(w.get() + 1));
        let _waiting = Waiting(std::time::Instant::now());
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{SendMessageTimeoutW, SMTO_ABORTIFHUNG};
        let mut result = 0usize;
        let ok = unsafe {
            SendMessageTimeoutW(
                self.hwnd,
                msg,
                WPARAM(w),
                LPARAM(l),
                SMTO_ABORTIFHUNG,
                ms,
                Some(&mut result),
            )
        };
        (ok.0 != 0).then_some(result)
    }

    /// The box's whole text. Outside the keyboard hook.
    pub fn text(&self) -> Option<zeroize::Zeroizing<String>> {
        use windows::Win32::UI::WindowsAndMessaging::{WM_GETTEXT, WM_GETTEXTLENGTH};
        use zeroize::Zeroize;
        let len = self.ask(WM_GETTEXTLENGTH, 0, 0)?.min(0xFFFF);
        let mut units = vec![0u16; len + 1];
        let got = self
            .ask(WM_GETTEXT, units.len(), units.as_mut_ptr() as isize)?
            .min(len);
        let text = zeroize::Zeroizing::new(String::from_utf16_lossy(&units[..got]));
        units.zeroize();
        Some(text)
    }

    /// Replace the UTF-16 units `from..to` of the box's text with `text`, as
    /// one edit it can undo — only if they still hold `expect`. Outside the
    /// keyboard hook. A RichEdit box counts a line break as one position and
    /// its text as two: a range after a line break there is refused.
    pub fn replace_range(&self, from: usize, to: usize, expect: &str, text: &str) -> bool {
        const EM_SETSEL: u32 = 0x00B1;
        const EM_REPLACESEL: u32 = 0x00C2;
        let Some(now) = self.text() else {
            return false;
        };
        let units: zeroize::Zeroizing<Vec<u16>> =
            zeroize::Zeroizing::new(now.encode_utf16().collect());
        let holds = units
            .get(from..to)
            .is_some_and(|u| u.iter().copied().eq(expect.encode_utf16()));
        if !holds || (self.rich && units[..from].contains(&(b'\n' as u16))) {
            return false;
        }
        if self.ask(EM_SETSEL, from, to as isize).is_none() || self.selection() != Some((from, to))
        {
            return false;
        }
        let mut wide: zeroize::Zeroizing<Vec<u16>> =
            zeroize::Zeroizing::new(text.encode_utf16().chain(std::iter::once(0)).collect());
        self.ask(EM_REPLACESEL, 1, wide.as_mut_ptr() as isize)
            .is_some()
    }

    /// Place the caret at UTF-16 offset `pos` (empty selection). Outside the
    /// keyboard hook.
    pub fn set_caret(&self, pos: usize) -> bool {
        const EM_SETSEL: u32 = 0x00B1;
        if pos > 0xFFFF {
            return false;
        }
        if self.rich {
            let Some(now) = self.text() else {
                return false;
            };
            let units: zeroize::Zeroizing<Vec<u16>> =
                zeroize::Zeroizing::new(now.encode_utf16().collect());
            if pos > units.len() || units[..pos].contains(&(b'\n' as u16)) {
                return false;
            }
        }
        self.ask(EM_SETSEL, pos, pos as isize).is_some() && self.selection() == Some((pos, pos))
    }

    /// The selection, in UTF-16 positions (16 bits each: EM_GETSEL's limit).
    fn selection(&self) -> Option<(usize, usize)> {
        self.selection_within(300)
    }

    fn selection_within(&self, ms: u32) -> Option<(usize, usize)> {
        const EM_GETSEL: u32 = 0x00B0;
        let sel = self.ask_within(EM_GETSEL, 0, 0, ms)?;
        Some((sel & 0xFFFF, (sel >> 16) & 0xFFFF))
    }

    /// Replace the `delete` UTF-16 units before the caret with `text`, as one
    /// edit the box can undo. Only with a bare caret (nothing selected) and
    /// enough text before it; checked afterwards by where the caret ended up.
    /// `Err` before anything changed means the caller may fall back to keys.
    /// How many characters before `caret` to replace, when the last `delete`
    /// characters of `context` are what the correction replaces (see
    /// [`righttype::render::chars_on_screen`]).
    fn chars_to_replace(
        &self,
        caret: usize,
        context: &str,
        delete: usize,
    ) -> Result<usize, ReplaceError> {
        use windows::Win32::UI::WindowsAndMessaging::{WM_GETTEXT, WM_GETTEXTLENGTH};
        use zeroize::Zeroize;
        let len = self
            .ask(WM_GETTEXTLENGTH, 0, 0)
            .ok_or(ReplaceError::Untouched("no answer"))?;
        if len > 0xFFFF || caret > len {
            return Err(ReplaceError::Untouched("caret position out of reach"));
        }
        let mut units = vec![0u16; len + 1];
        let got = self
            .ask(WM_GETTEXT, units.len(), units.as_mut_ptr() as isize)
            .ok_or(ReplaceError::Untouched("no answer"))?
            .min(len);
        // RichEdit counts a line break as one position and WM_GETTEXT as two.
        let usable = caret <= got && !(self.rich && units[..caret].contains(&(b'\n' as u16)));
        let mut before = if usable {
            String::from_utf16_lossy(&units[..caret])
        } else {
            String::new()
        };
        units.zeroize();
        if !usable {
            return Err(ReplaceError::Untouched(
                "text before the caret out of reach",
            ));
        }
        let keep: String = {
            let n = context.chars().count().saturating_sub(delete);
            context.chars().take(n).collect()
        };
        let replaced: String = context.chars().skip(keep.chars().count()).collect();
        let whole = righttype::render::chars_on_screen(context, &before);
        let part = righttype::render::chars_on_screen(&replaced, &before);
        before.zeroize();
        match (whole, part) {
            (Some(_), Some(n)) => Ok(n),
            _ => Err(ReplaceError::Untouched(NOT_CAUGHT_UP)),
        }
    }

    /// Debug e2e trace: the caret, and the text before it, as the box holds
    /// them right before a replacement.
    #[cfg(debug_assertions)]
    fn trace_around(&self, caret: usize, delete: usize) {
        use windows::Win32::UI::WindowsAndMessaging::{WM_GETTEXT, WM_GETTEXTLENGTH};
        let len = self.ask(WM_GETTEXTLENGTH, 0, 0).unwrap_or(0).min(0xFFFF);
        let mut units = vec![0u16; len + 1];
        let got = self
            .ask(WM_GETTEXT, units.len(), units.as_mut_ptr() as isize)
            .unwrap_or(0)
            .min(len);
        let before = String::from_utf16_lossy(&units[..caret.min(got)]);
        crate::hook::e2e_trace(format!(
            "text box: caret={caret} length={got} delete={delete} before caret={before:?}"
        ));
    }

    pub fn replace_before_caret(
        &self,
        delete: usize,
        text: &str,
        context: Option<&str>,
        require_confirmation: bool,
    ) -> Result<(), ReplaceError> {
        self.replace_before_caret_if(delete, text, context, require_confirmation, || true)
    }

    pub(crate) fn replace_before_caret_if(
        &self,
        delete: usize,
        text: &str,
        context: Option<&str>,
        require_confirmation: bool,
        current: impl Fn() -> bool,
    ) -> Result<(), ReplaceError> {
        const EM_SETSEL: u32 = 0x00B1;
        const EM_REPLACESEL: u32 = 0x00C2;
        // This runs inside the keyboard hook: every wait here counts toward
        // the time Windows gives the hook, after which it lets the key
        // through itself (CI: `lสวัสดี`, the first word after start, when a
        // 300 ms wait for the caret went unanswered). Short waits, so the
        // whole replacement stays well inside it.
        let (start, end) = self
            .selection_within(STEP_MS)
            .ok_or(ReplaceError::Untouched("no answer"))?;
        if start != end {
            return Err(ReplaceError::Untouched("text is selected"));
        }
        let delete = match context {
            Some(context) => self.chars_to_replace(start, context, delete)?,
            None => delete,
        };
        if start < delete || start >= 0xFFFF {
            return Err(ReplaceError::Untouched("caret position out of reach"));
        }
        let from = start - delete;
        if !current() {
            return Err(ReplaceError::Untouched("editing context changed before selection"));
        }
        #[cfg(debug_assertions)]
        self.trace_around(start, delete);
        self.ask_within(EM_SETSEL, from, start as isize, STEP_MS)
            .ok_or(if require_confirmation {
                ReplaceError::Unknown("selection not acknowledged")
            } else {
                ReplaceError::Untouched("could not select")
            })?;
        if self.selection_within(STEP_MS) != Some((from, start)) {
            // Put the caret back where it was before giving the job to keys.
            let restored = self.ask_within(EM_SETSEL, start, start as isize, STEP_MS);
            if require_confirmation && restored.is_none() {
                return Err(ReplaceError::Unknown("caret restoration not acknowledged"));
            }
            return Err(ReplaceError::Untouched("selection did not take"));
        }
        if !current() {
            let _ = self.ask_within(EM_SETSEL, start, start as isize, STEP_MS);
            return Err(ReplaceError::Unknown("editing context changed before replacement"));
        }
        let mut units: zeroize::Zeroizing<Vec<u16>> =
            zeroize::Zeroizing::new(text.encode_utf16().chain(std::iter::once(0)).collect());
        // wParam 1: the replacement can be undone (Ctrl+Z in the app). A
        // short wait: an answer only confirms what the box will do anyway.
        if self
            .ask_within(EM_REPLACESEL, 1, units.as_mut_ptr() as isize, STEP_MS)
            .is_none()
        {
            if require_confirmation {
                return Err(ReplaceError::Unknown("replacement not acknowledged"));
            }
            // Sent, not yet answered: a slow box (a Notepad just opened,
            // Windows 11 Notepad). A sent message is handled before any key
            // typed after it, so it will be done in order: count it as done.
            // Waiting here for it held the keyboard hook past what Windows
            // allows, and Windows then let the key through itself (CI:
            // สวัสดีu); giving the run up made the next correction count
            // characters that were no longer there (CI: ววันนี้).
            crate::hook::e2e_trace(
                "text box: replacement sent, not answered yet: counted as done".to_string(),
            );
            return Ok(());
        }
        let expected = from + units.len() - 1;
        match self.selection_within(STEP_MS) {
            Some((a, b)) if a == expected && b == expected => Ok(()),
            _ => Err(ReplaceError::Unknown(
                "caret not where the replacement should leave it",
            )),
        }
    }
}

/// The longest one message to a text box may wait while the keyboard hook
/// is replacing a word (see [`TextBox::replace_before_caret`]).
const STEP_MS: u32 = 80;

thread_local! {
    /// Time this thread spent waiting for text boxes since last taken.
    static WAIT_US: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// The time this thread waited for text boxes to answer since the last
/// call (the hook counts it per key: [`righttype::timing::WAITING`]).
pub fn take_wait_us() -> u64 {
    WAIT_US.with(|w| w.replace(0))
}

thread_local! {
    static WAITING_ON_APP: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// This thread is waiting for a text box to answer (SendMessageTimeout).
/// The wait lets Windows call the keyboard hook again for the next key; that
/// key must not be handled then (the word on screen is about to change).
pub fn waiting_on_app() -> bool {
    WAITING_ON_APP.with(|w| w.get() > 0)
}

/// The box does not show yet what was typed last.
pub const NOT_CAUGHT_UP: &str = "the box has not caught up with the keys";

/// Why [`TextBox::replace_before_caret`] did not do the job.
#[derive(Debug)]
pub enum ReplaceError {
    /// Nothing was changed: typing the correction as keys is safe.
    Untouched(&'static str),
    /// The box may have been changed: do not type the correction again.
    Unknown(&'static str),
}

/// The selection of a standard Windows text box ([`TextBox`]): `EM_GETSEL`
/// for where, `WM_GETTEXT` for the text. No clipboard. The whole text passes
/// through this process for a moment and is wiped.
fn edit_selected_text() -> Option<zeroize::Zeroizing<String>> {
    use windows::Win32::UI::WindowsAndMessaging::{WM_GETTEXT, WM_GETTEXTLENGTH};
    use zeroize::Zeroize;
    let step = |what: &str| crate::hook::e2e_trace(format!("selection (edit control): {what}"));
    let tb = match TextBox::focused() {
        Ok(tb) => tb,
        Err(why) => {
            step(why);
            return None;
        }
    };
    let (start, end) = tb.selection()?;
    if end <= start {
        step("nothing selected");
        return None;
    }
    // EM_GETSEL reports positions in 16 bits.
    let len = tb.ask(WM_GETTEXTLENGTH, 0, 0)?;
    if len > 0xFFFF {
        step("text too long to locate the selection");
        return None;
    }
    let mut units = vec![0u16; len + 1];
    let got = tb
        .ask(WM_GETTEXT, units.len(), units.as_mut_ptr() as isize)?
        .min(len);
    // RichEdit counts a line break as one position but WM_GETTEXT gives two
    // characters, so past one the positions no longer line up: refuse rather
    // than convert the wrong text.
    let shifted = tb.rich && units[..end.min(got)].contains(&(b'\n' as u16));
    let text = (end <= got && !shifted)
        .then(|| zeroize::Zeroizing::new(String::from_utf16_lossy(&units[start..end])));
    units.zeroize();
    if text.is_none() {
        step("selection cannot be located in the text");
    }
    text
}

type VerifiedBoxItem = (Vec<(usize, usize)>, zeroize::Zeroizing<String>);
type VerifiedBoxesReply = Vec<Option<windows::Win32::Foundation::RECT>>;

/// A question for the context worker: how many characters, and where to
/// answer.
enum ContextAsk {
    Text(
        usize,
        std::sync::mpsc::SyncSender<Option<zeroize::Zeroizing<String>>>,
    ),
    Boxes(
        Vec<(usize, usize)>,
        std::sync::mpsc::SyncSender<Vec<Option<windows::Win32::Foundation::RECT>>>,
    ),
    VerifiedBoxes(
        Vec<VerifiedBoxItem>,
        std::sync::mpsc::SyncSender<VerifiedBoxesReply>,
    ),
    /// Is text selected in the focused field?
    Selected(std::sync::mpsc::SyncSender<bool>),
    /// The text selected in the focused field.
    Selection(std::sync::mpsc::SyncSender<Option<zeroize::Zeroizing<String>>>),
    /// Where the text cursor is, by UI Automation.
    Caret(std::sync::mpsc::SyncSender<Option<windows::Win32::Foundation::RECT>>),
}
static CONTEXT_WORKER: std::sync::OnceLock<std::sync::mpsc::SyncSender<ContextAsk>> =
    std::sync::OnceLock::new();

/// Is text selected in the focused field (through UI Automation)? Asked
/// of the context worker, waiting at most `max`; `false` when the app does
/// not say in time.
pub fn has_selection_within(max: std::time::Duration) -> bool {
    let (reply_tx, reply_rx) = std::sync::mpsc::sync_channel(1);
    if context_worker()
        .try_send(ContextAsk::Selected(reply_tx))
        .is_err()
    {
        return false;
    }
    reply_rx.recv_timeout(max).unwrap_or(false)
}

/// The text selected in the focused field (through UI Automation or, for a
/// standard text box, the box itself; never the clipboard; `None` for a
/// password field). Asked of the context worker,
/// waiting at most `max`; `None` when the app does not say in time.
pub fn selected_text_within(max: std::time::Duration) -> Option<zeroize::Zeroizing<String>> {
    let (reply_tx, reply_rx) = std::sync::mpsc::sync_channel(1);
    context_worker()
        .try_send(ContextAsk::Selection(reply_tx))
        .ok()?;
    reply_rx.recv_timeout(max).ok().flatten()
}

/// Up to `n` characters before the caret, for the keyboard hook, which must not make the
/// cross-process calls itself: asked of a worker, waiting at most `max`
/// (`None` past that — the caller treats it as "cannot tell"). Code mode
/// asks this at a word's end, only for a word it would otherwise fix.
/// The text cursor by UI Automation, asked of the context worker and waited
/// for at most `max`. UI Automation waits on the app (seconds for a busy
/// one), and the UI thread runs the keyboard hook: while it waits there,
/// Windows gives up on the hook and the keys go straight to the app (CI:
/// `eg` of a search reached Notepad while the list at the cursor looked for
/// the caret). `None` past `max`, or when the worker is busy.
pub fn uia_caret_rect_within(max: std::time::Duration) -> Option<windows::Win32::Foundation::RECT> {
    let (reply_tx, reply_rx) = std::sync::mpsc::sync_channel(1);
    context_worker()
        .try_send(ContextAsk::Caret(reply_tx))
        .ok()?;
    reply_rx.recv_timeout(max).ok().flatten()
}

/// A question for the overlay's own UI Automation thread.
enum OverlayAsk {
    /// Where the text cursor is.
    Caret(std::sync::mpsc::SyncSender<Option<windows::Win32::Foundation::RECT>>),
    /// Keep the lane busy for this many ms (tests: a slow app).
    #[allow(dead_code)]
    Stall(u64),
}

static OVERLAY_LANE: std::sync::OnceLock<std::sync::mpsc::SyncSender<OverlayAsk>> =
    std::sync::OnceLock::new();

/// The thread the overlay (the tag, preview, offer and the correction
/// effect) asks UI Automation on. It is not the context worker: that one
/// answers the keyboard hook's look-backs, selections and offers, and must
/// never wait behind something drawn on screen (a busy browser can take
/// much longer than the 60 ms the overlay waits).
fn overlay_lane() -> &'static std::sync::mpsc::SyncSender<OverlayAsk> {
    OVERLAY_LANE.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::sync_channel::<OverlayAsk>(1);
        let _ = std::thread::Builder::new()
            .name("overlay-uia".into())
            .spawn(move || {
                let _ = uia_here();
                while let Ok(ask) = rx.recv() {
                    match ask {
                        OverlayAsk::Caret(reply) => {
                            let _ = reply.try_send(uia_caret_rect());
                        }
                        OverlayAsk::Stall(ms) => {
                            std::thread::sleep(std::time::Duration::from_millis(ms))
                        }
                    }
                }
            });
        tx
    })
}

/// [`uia_caret_rect_within`] for the overlay: asked of the overlay's own
/// thread, never the context worker's.
pub fn overlay_caret_rect_within(
    max: std::time::Duration,
) -> Option<windows::Win32::Foundation::RECT> {
    let (reply_tx, reply_rx) = std::sync::mpsc::sync_channel(1);
    overlay_lane().try_send(OverlayAsk::Caret(reply_tx)).ok()?;
    reply_rx.recv_timeout(max).ok().flatten()
}

/// Test hook: the overlay's thread is busy for `ms`.
#[cfg(test)]
pub fn stall_overlay_lane(ms: u64) {
    let _ = overlay_lane().try_send(OverlayAsk::Stall(ms));
}

pub fn text_before_caret_within(
    n: usize,
    max: std::time::Duration,
) -> Option<zeroize::Zeroizing<String>> {
    let (reply_tx, reply_rx) = std::sync::mpsc::sync_channel(1);
    context_worker()
        .try_send(ContextAsk::Text(n, reply_tx))
        .ok()?;
    reply_rx.recv_timeout(max).ok().flatten()
}

fn context_worker() -> &'static std::sync::mpsc::SyncSender<ContextAsk> {
    CONTEXT_WORKER.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::sync_channel::<ContextAsk>(1);
        let _ = std::thread::Builder::new()
            .name("context".into())
            .spawn(move || {
                // Ready before the first question: making the UI Automation
                // client takes longer than the hook waits for an answer.
                let _ = uia_here();
                while let Ok(ask) = rx.recv() {
                    match ask {
                        ContextAsk::Text(n, reply) => {
                            let _ = reply.try_send(text_before_caret_up_to(n));
                        }
                        ContextAsk::Selected(reply) => {
                            let _ = reply.try_send(uia_selected_text().is_some());
                        }
                        ContextAsk::Selection(reply) => {
                            let _ = reply.try_send(selected_text());
                        }
                        ContextAsk::Caret(reply) => {
                            let _ = reply.try_send(uia_caret_rect());
                        }
                        ContextAsk::Boxes(spans, reply) => {
                            let _ = reply.try_send(boxes_before_caret(&spans));
                        }
                        ContextAsk::VerifiedBoxes(items, reply) => {
                            let _ = reply.try_send(verified_boxes_before_caret(&items));
                        }
                    }
                }
            });
        tx
    })
}

/// Where pieces of the text before the caret are on screen: for each
/// `(start, len)` — starting `start` characters before the caret, `len`
/// long — its box in screen pixels, or `None`. Asked of the app through UI
/// Automation on a worker, waiting at most `max`; empty when the app does
/// not say. For showing which words a palette command would change.
pub fn boxes_before_caret_within(
    spans: Vec<(usize, usize)>,
    max: std::time::Duration,
) -> Vec<Option<windows::Win32::Foundation::RECT>> {
    let (reply_tx, reply_rx) = std::sync::mpsc::sync_channel(1);
    if context_worker()
        .try_send(ContextAsk::Boxes(spans, reply_tx))
        .is_err()
    {
        return Vec::new();
    }
    reply_rx.recv_timeout(max).unwrap_or_default()
}

fn boxes_before_caret(spans: &[(usize, usize)]) -> Vec<Option<windows::Win32::Foundation::RECT>> {
    use windows::Win32::UI::Accessibility::{
        IUIAutomationTextPattern, TextPatternRangeEndpoint_End, TextPatternRangeEndpoint_Start,
        TextUnit_Character, UIA_TextPatternId,
    };
    let none = || vec![None; spans.len()];
    let Some(uia) = uia_here() else {
        return none();
    };
    unsafe {
        let Ok(element) = uia.GetFocusedElement() else {
            return none();
        };
        if element.CurrentIsPassword().map_or(true, |b| b.as_bool()) {
            return none();
        }
        let Ok(pattern) =
            element.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
        else {
            return none();
        };
        let Some(caret) = pattern
            .GetSelection()
            .ok()
            .filter(|s| s.Length().unwrap_or(0) > 0)
            .and_then(|s| s.GetElement(0).ok())
        else {
            return none();
        };
        // An empty range at the caret.
        let _ = caret.MoveEndpointByRange(
            TextPatternRangeEndpoint_End,
            &caret,
            TextPatternRangeEndpoint_Start,
        );
        spans
            .iter()
            .map(|&(start, len)| {
                let r = caret.Clone().ok()?;
                let moved = r
                    .MoveEndpointByUnit(
                        TextPatternRangeEndpoint_Start,
                        TextUnit_Character,
                        -(start as i32),
                    )
                    .ok()?;
                if moved != -(start as i32) {
                    return None;
                }
                r.MoveEndpointByRange(
                    TextPatternRangeEndpoint_End,
                    &r,
                    TextPatternRangeEndpoint_Start,
                )
                .ok()?;
                r.MoveEndpointByUnit(TextPatternRangeEndpoint_End, TextUnit_Character, len as i32)
                    .ok()?;
                union_of_boxes(&r)
            })
            .collect()
    }
}

/// Like [`boxes_before_caret_within`], but verifies each UIA range's text
/// equals the expected word before accepting its bounding rectangle. Tries
/// each candidate `(start, len)` span in order (e.g. grapheme clusters for
/// Chrome/Word, then Rust `char` counts for RichEdit/Notepad) and returns
/// `None` when none matches, so a wrong span is never tinted.
pub fn verified_boxes_before_caret_within(
    items: Vec<VerifiedBoxItem>,
    max: std::time::Duration,
) -> VerifiedBoxesReply {
    let (reply_tx, reply_rx) = std::sync::mpsc::sync_channel(1);
    if context_worker()
        .try_send(ContextAsk::VerifiedBoxes(items, reply_tx))
        .is_err()
    {
        return Vec::new();
    }
    reply_rx.recv_timeout(max).unwrap_or_default()
}

fn verified_boxes_before_caret(
    items: &[VerifiedBoxItem],
) -> VerifiedBoxesReply {
    use windows::Win32::UI::Accessibility::{
        IUIAutomationTextPattern, TextPatternRangeEndpoint_End, TextPatternRangeEndpoint_Start,
        TextUnit_Character, UIA_TextPatternId,
    };
    let none = || vec![None; items.len()];
    let Some(uia) = uia_here() else {
        return none();
    };
    unsafe {
        let Ok(element) = uia.GetFocusedElement() else {
            return none();
        };
        if element.CurrentIsPassword().map_or(true, |b| b.as_bool()) {
            return none();
        }
        let Ok(pattern) =
            element.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
        else {
            return none();
        };
        let Some(caret) = pattern
            .GetSelection()
            .ok()
            .filter(|s| s.Length().unwrap_or(0) > 0)
            .and_then(|s| s.GetElement(0).ok())
        else {
            return none();
        };
        // An empty range at the caret.
        let _ = caret.MoveEndpointByRange(
            TextPatternRangeEndpoint_End,
            &caret,
            TextPatternRangeEndpoint_Start,
        );
        items
            .iter()
            .map(|(candidates, expected)| {
                for &(start, len) in candidates {
                    if start == 0 || len == 0 {
                        continue;
                    }
                    let Ok(r) = caret.Clone() else {
                        continue;
                    };
                    let Ok(moved_start) = r.MoveEndpointByUnit(
                        TextPatternRangeEndpoint_Start,
                        TextUnit_Character,
                        -(start as i32),
                    ) else {
                        continue;
                    };
                    if moved_start != -(start as i32) {
                        continue;
                    }
                    if r.MoveEndpointByRange(
                        TextPatternRangeEndpoint_End,
                        &r,
                        TextPatternRangeEndpoint_Start,
                    )
                    .is_err()
                    {
                        continue;
                    }
                    let Ok(moved_end) = r.MoveEndpointByUnit(
                        TextPatternRangeEndpoint_End,
                        TextUnit_Character,
                        len as i32,
                    ) else {
                        continue;
                    };
                    if moved_end != len as i32 {
                        continue;
                    }
                    let Ok(bstr) = r.GetText(-1) else {
                        continue;
                    };
                    let mut shown = bstr.to_string();
                    let same = shown == expected.as_str();
                    zeroize::Zeroize::zeroize(&mut shown);
                    if same {
                        return union_of_boxes(&r);
                    }
                }
                None
            })
            .collect()
    }
}

/// One box around every line of `range`.
fn union_of_boxes(
    range: &windows::Win32::UI::Accessibility::IUIAutomationTextRange,
) -> Option<windows::Win32::Foundation::RECT> {
    unsafe {
        let array = range.GetBoundingRectangles().ok()?;
        if array.is_null() {
            return None;
        }
        let count = (*array).rgsabound[0].cElements as usize;
        let data = (*array).pvData as *const f64;
        let mut out: Option<windows::Win32::Foundation::RECT> = None;
        if !data.is_null() {
            for k in 0..count / 4 {
                let (x, y, w, h) = (
                    *data.add(4 * k),
                    *data.add(4 * k + 1),
                    *data.add(4 * k + 2),
                    *data.add(4 * k + 3),
                );
                if w <= 0.0 || h <= 0.0 {
                    continue;
                }
                let r = windows::Win32::Foundation::RECT {
                    left: x as i32,
                    top: y as i32,
                    right: (x + w) as i32,
                    bottom: (y + h) as i32,
                };
                out = Some(match out {
                    None => r,
                    Some(o) => windows::Win32::Foundation::RECT {
                        left: o.left.min(r.left),
                        top: o.top.min(r.top),
                        right: o.right.max(r.right),
                        bottom: o.bottom.max(r.bottom),
                    },
                });
            }
        }
        let _ = windows::Win32::System::Ole::SafeArrayDestroy(array);
        out
    }
}

/// Up to `n` characters before the caret in the focused field, asked of
/// the app (UI Automation, or a standard text box's own messages): all of
/// it when the field holds fewer. `None` when the app does not say, text is
/// selected, or the field is a password field. Worker threads only
/// (cross-process calls). For checking a correction just typed
/// ([`crate::verify`]) and Code mode's look at the line. Some apps
/// count a character as a whole cluster (Chrome: ว and ั are one), so the
/// text may be longer than `n` — compare its end, not its length.
pub fn text_before_caret_up_to(n: usize) -> Option<zeroize::Zeroizing<String>> {
    uia_text_before_caret(n).or_else(|| edit_text_before_caret(n))
}

fn uia_text_before_caret(n: usize) -> Option<zeroize::Zeroizing<String>> {
    use windows::Win32::UI::Accessibility::{
        IUIAutomationTextPattern, TextPatternRangeEndpoint_Start, TextUnit_Character,
        UIA_TextPatternId,
    };
    let uia = uia_here()?;
    unsafe {
        let element = uia.GetFocusedElement().ok()?;
        if element.CurrentIsPassword().map_or(true, |b| b.as_bool()) {
            return None;
        }
        let pattern: IUIAutomationTextPattern =
            element.GetCurrentPatternAs(UIA_TextPatternId).ok()?;
        let selection = pattern.GetSelection().ok()?;
        if selection.Length().ok()? != 1 {
            return None;
        }
        let range = selection.GetElement(0).ok()?;
        // Only a caret: with text selected there is nothing to compare.
        if !range.GetText(1).ok()?.is_empty() {
            return None;
        }
        let back = i32::try_from(n).ok()?;
        // Fewer characters before the caret than asked: all of them.
        range
            .MoveEndpointByUnit(TextPatternRangeEndpoint_Start, TextUnit_Character, -back)
            .ok()?;
        let text = zeroize::Zeroizing::new(range.GetText(-1).ok()?.to_string());
        Some(text)
    }
}

fn edit_text_before_caret(n: usize) -> Option<zeroize::Zeroizing<String>> {
    use windows::Win32::UI::WindowsAndMessaging::{WM_GETTEXT, WM_GETTEXTLENGTH};
    use zeroize::Zeroize;
    let tb = TextBox::focused().ok()?;
    let (start, end) = tb.selection()?;
    if start != end {
        return None;
    }
    let len = tb.ask(WM_GETTEXTLENGTH, 0, 0)?;
    if len > 0xFFFF || end > len {
        return None;
    }
    let mut units = vec![0u16; len + 1];
    let got = tb
        .ask(WM_GETTEXT, units.len(), units.as_mut_ptr() as isize)?
        .min(len);
    // RichEdit counts a line break as one position and WM_GETTEXT as two.
    let usable = end <= got && !(tb.rich && units[..end].contains(&(b'\n' as u16)));
    let text = usable.then(|| {
        let mut before = String::from_utf16_lossy(&units[..end]);
        let skip = before.chars().count().saturating_sub(n);
        let tail = zeroize::Zeroizing::new(before.chars().skip(skip).collect::<String>());
        before.zeroize();
        tail
    });
    units.zeroize();
    text
}

/// The focused field's rectangle as UI Automation last said, and when.
static UIA_FIELD: std::sync::Mutex<
    Option<(std::time::Instant, windows::Win32::Foundation::RECT)>,
> = std::sync::Mutex::new(None);

/// The field UI Automation last found the cursor in, when that was in the
/// last two seconds.
pub fn uia_field_rect() -> Option<windows::Win32::Foundation::RECT> {
    let (at, rc) = (*UIA_FIELD.lock().ok()?)?;
    (at.elapsed() < std::time::Duration::from_secs(2)).then_some(rc)
}

/// Whether a rectangle from an app can be the text cursor: a line or a
/// letter (not a whole text box), and not the empty (0,0)-ish rectangle an app
/// answers with when it does not know, which would put a capsule at the
/// screen's top-left corner.
pub(crate) fn plausible_cursor(left: i32, top: i32, right: i32, bottom: i32) -> bool {
    let (w, h) = (right - left, bottom - top);
    let unknown = left.abs() <= 2 && top.abs() <= 2 && w <= 2 && h <= 2;
    h > 0 && h <= 160 && w <= 100 && !unknown
}

/// The text cursor of the focused element, from UI Automation, in screen
/// pixels — for apps that draw their own cursor and keep no system caret
/// (many Chromium/Electron editors). Slow (a cross-process call), so never
/// called from inside the keyboard hook.
fn uia_caret_rect() -> Option<windows::Win32::Foundation::RECT> {
    use windows::Win32::UI::Accessibility::{
        IUIAutomationTextPattern, IUIAutomationTextRange, TextUnit_Character, UIA_TextPatternId,
    };
    fn bounds(range: &IUIAutomationTextRange) -> Option<windows::Win32::Foundation::RECT> {
        unsafe {
            let array = range.GetBoundingRectangles().ok()?;
            if array.is_null() {
                return None;
            }
            let count = (*array).rgsabound[0].cElements as usize;
            let data = (*array).pvData as *const f64;
            let rect = (count >= 4 && !data.is_null()).then(|| {
                let (x, y, w, h) = (*data, *data.add(1), *data.add(2), *data.add(3));
                windows::Win32::Foundation::RECT {
                    left: x as i32,
                    top: y as i32,
                    right: (x + w.max(1.0)) as i32,
                    bottom: (y + h) as i32,
                }
            });
            let _ = windows::Win32::System::Ole::SafeArrayDestroy(array);
            // A cursor is a line or a letter; a whole text box (what an empty
            // field answers with) is no cursor.
            rect.filter(|r| plausible_cursor(r.left, r.top, r.right, r.bottom))
        }
    }
    UIA.with(|u| {
        let uia = u.borrow().clone()?;
        unsafe {
            let element = uia.GetFocusedElement().ok()?;
            let pattern: IUIAutomationTextPattern =
                element.GetCurrentPatternAs(UIA_TextPatternId).ok()?;
            // The field's own rectangle, for placing things inside it.
            if let Ok(mut seen) = UIA_FIELD.lock() {
                *seen = element.CurrentBoundingRectangle().ok().map(|r| {
                    (std::time::Instant::now(), r)
                });
            }
            let selection = pattern.GetSelection().ok()?;
            if selection.Length().ok()? < 1 {
                return None;
            }
            let range = selection.GetElement(0).ok()?;
            // An empty selection (just a caret) often has no rectangle: use
            // the character after it, whose left edge is the caret.
            bounds(&range).or_else(|| {
                let one = range.Clone().ok()?;
                one.ExpandToEnclosingUnit(TextUnit_Character).ok()?;
                bounds(&one).map(|r| windows::Win32::Foundation::RECT {
                    right: r.left + 1,
                    ..r
                })
            })
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_rectangle_at_the_screen_corner_is_no_cursor() {
        assert!(!plausible_cursor(0, 0, 1, 1), "(0,0,1,1)");
        assert!(!plausible_cursor(0, 0, 0, 0), "empty");
        assert!(!plausible_cursor(2, 1, 3, 2), "near the corner, 1 px");
        // A real cursor, even near the left edge or top of the screen.
        assert!(plausible_cursor(0, 40, 2, 62), "a tall thin line at the left edge");
        assert!(plausible_cursor(300, 0, 302, 20), "a line at the top");
        assert!(plausible_cursor(194, 131, 195, 159), "Chrome's");
        // A whole text box is no cursor either.
        assert!(!plausible_cursor(100, 100, 900, 700));
    }

    #[test]
    fn a_busy_overlay_thread_does_not_delay_the_hooks_context_worker() {
        use std::time::{Duration, Instant};
        // The overlay's UI Automation thread is held for a second, as a busy
        // browser would hold it.
        stall_overlay_lane(1000);
        std::thread::sleep(Duration::from_millis(30));
        // Its queue is full: an overlay question gives up at once.
        let started = Instant::now();
        let _ = overlay_caret_rect_within(Duration::from_millis(60));
        assert!(started.elapsed() < Duration::from_millis(300));
        // The context worker answers a look-back while that goes on.
        let started = Instant::now();
        let _ = text_before_caret_within(5, Duration::from_millis(500));
        let _ = uia_caret_rect_within(Duration::from_millis(500));
        assert!(
            started.elapsed() < Duration::from_millis(900),
            "the context worker waited behind the overlay's thread: {:?}",
            started.elapsed()
        );
    }

    use super::{
        classify_field, is_inline_completing, is_list_row, status_is_protected, FIELD_PASSWORD,
        FIELD_SAFE, FIELD_UNKNOWN,
    };

    #[test]
    fn suggestion_rows_are_not_fields() {
        use windows::Win32::UI::Accessibility::{
            UIA_DocumentControlTypeId, UIA_EditControlTypeId, UIA_ListItemControlTypeId,
            UIA_MenuItemControlTypeId,
        };
        assert!(is_list_row(UIA_ListItemControlTypeId));
        assert!(is_list_row(UIA_MenuItemControlTypeId));
        assert!(!is_list_row(UIA_EditControlTypeId));
        assert!(!is_list_row(UIA_DocumentControlTypeId));
    }

    #[test]
    fn browser_address_bars_complete_inline() {
        assert!(is_inline_completing("OmniboxViewViews", ""));
        assert!(is_inline_completing("", "urlbar-input"));
        assert!(!is_inline_completing("Chrome_RenderWidgetHostHWND", ""));
        assert!(!is_inline_completing("RichEditD2DPT", ""));
        assert!(!is_inline_completing("", ""));
    }

    #[test]
    fn fields_are_told_apart_by_class_and_id() {
        use righttype::ledger::Field;
        assert_eq!(
            classify_field("OmniboxViewViews", "", false),
            Field::Address
        );
        assert_eq!(classify_field("", "urlbar-input", false), Field::Address);
        assert_eq!(
            classify_field("Edit", "SearchEditBox", false),
            Field::Search
        );
        assert_eq!(classify_field("ComboBox", "", false), Field::Combo);
        assert_eq!(classify_field("Edit", "", true), Field::Combo);
        assert_eq!(classify_field("RichEditD2DPT", "", false), Field::Edit);
        assert_eq!(classify_field("", "", false), Field::Edit);
    }

    #[test]
    fn unknown_and_password_statuses_fail_closed() {
        assert!(status_is_protected(FIELD_UNKNOWN));
        assert!(status_is_protected(FIELD_PASSWORD));
        assert!(!status_is_protected(FIELD_SAFE));
    }

    #[test]
    fn own_field_keys_distinguish_distinct_controls() {
        let a = super::own_field_key(0x1204);
        let b = super::own_field_key(0x1208);
        assert_ne!(a, 0);
        assert_ne!(b, 0);
        assert_ne!(a, b);
    }
}
