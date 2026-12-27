//! Shared hidden top-level Win32 message window (`WS_POPUP`, `WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`)
//! on a single dedicated message thread (`zerorgb-win-msg`).
//!
//! Never uses `HWND_MESSAGE`, because `WM_POWERBROADCAST`, `WM_QUERYENDSESSION`, `WM_ENDSESSION`,
//! and `TaskbarCreated` are only broadcast to top-level windows (`hwndParent == 0`).

#![allow(clippy::upper_case_acronyms)]

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{mpsc as std_mpsc, Arc, Mutex, PoisonError, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, HANDLE, HWND, LPARAM, LRESULT, WAIT_OBJECT_0, WPARAM,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::RemoteDesktop::{
    WTSRegisterSessionNotification, WTSUnRegisterSessionNotification, NOTIFY_FOR_THIS_SESSION,
};
use windows_sys::Win32::System::Threading::{CreateEventW, GetCurrentThreadId, SetEvent};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    MsgWaitForMultipleObjects, PeekMessageW, PostMessageW, PostQuitMessage, RegisterClassExW,
    TranslateMessage, MSG, PM_REMOVE, QS_ALLINPUT, WM_APP, WM_CLOSE, WM_DESTROY, WNDCLASSEXW,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};

const ERROR_CLASS_ALREADY_EXISTS: u32 = 1410;
const WM_APP_TASK: u32 = WM_APP + 1;
const WINDOW_CLASS_NAME: &str = "ZeroRgbMessageWindow";

/// Callback invoked on the Win32 message thread for each incoming window message.
///
/// Returning `Some(lresult)` stops dispatch and returns `lresult` from the window procedure;
/// returning `None` lets remaining handlers (and ultimately `DefWindowProcW`) inspect the message.
pub type MessageHandler = Arc<dyn Fn(HWND, u32, WPARAM, LPARAM) -> Option<LRESULT> + Send + Sync>;

struct ThreadTask(Box<dyn FnOnce(HWND) + Send>);

struct WindowInner {
    handlers: Mutex<BTreeMap<u64, MessageHandler>>,
    next_id: AtomicU64,
    wts_refcount: AtomicUsize,
}

impl WindowInner {
    fn new() -> Self {
        Self {
            handlers: Mutex::new(BTreeMap::new()),
            next_id: AtomicU64::new(1),
            wts_refcount: AtomicUsize::new(0),
        }
    }

    fn snapshot_handlers(&self) -> Vec<MessageHandler> {
        self.handlers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .cloned()
            .collect()
    }
}

thread_local! {
    static THREAD_INNER: RefCell<Option<Arc<WindowInner>>> = const { RefCell::new(None) };
}

fn encode_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_APP_TASK if lparam != 0 => {
            // SAFETY: `lparam` was created by `Box::into_raw(Box::new(ThreadTask(...)))`.
            let task = unsafe { Box::from_raw(lparam as *mut ThreadTask) };
            (task.0)(hwnd);
            return 0;
        }
        WM_CLOSE => {
            unsafe {
                DestroyWindow(hwnd);
            }
            return 0;
        }
        WM_DESTROY => {
            let handlers = THREAD_INNER.with(|cell| {
                cell.borrow()
                    .as_ref()
                    .map(|inner| inner.snapshot_handlers())
                    .unwrap_or_default()
            });
            for handler in handlers {
                let _ = handler(hwnd, msg, wparam, lparam);
            }
            THREAD_INNER.with(|cell| *cell.borrow_mut() = None);
            unsafe {
                PostQuitMessage(0);
            }
            return 0;
        }
        _ => {}
    }

    let handlers = THREAD_INNER.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|inner| inner.snapshot_handlers())
            .unwrap_or_default()
    });
    let mut result = None;
    for handler in handlers {
        if let Some(res) = handler(hwnd, msg, wparam, lparam) {
            result.get_or_insert(res);
        }
    }
    if let Some(res) = result {
        return res;
    }

    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn register_window_class(class_name: &[u16]) -> bool {
    let h_instance = unsafe { GetModuleHandleW(null()) };
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: 0,
        lpfnWndProc: Some(wnd_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: h_instance,
        hIcon: null_mut(),
        hCursor: null_mut(),
        hbrBackground: null_mut(),
        lpszMenuName: null(),
        lpszClassName: class_name.as_ptr(),
        hIconSm: null_mut(),
    };
    if unsafe { RegisterClassExW(&raw const wc) } == 0 {
        let err = unsafe { GetLastError() };
        if err != ERROR_CLASS_ALREADY_EXISTS {
            tracing::error!("RegisterClassExW for message window failed: os error {err}");
            return false;
        }
    }
    true
}

fn create_hidden_popup_window(class_name: &[u16]) -> HWND {
    let h_instance = unsafe { GetModuleHandleW(null()) };
    // Top-level WS_POPUP (hwndParent == null), never HWND_MESSAGE, so broadcast messages
    // (WM_POWERBROADCAST, WM_QUERYENDSESSION, WM_ENDSESSION, TaskbarCreated) are delivered.
    unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class_name.as_ptr(),
            class_name.as_ptr(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            h_instance,
            null_mut(),
        )
    }
}

static SHARED_WINDOW: Mutex<Option<Weak<MessageWindow>>> = Mutex::new(None);

/// Handle to the shared hidden top-level Win32 message window and its message thread.
///
/// The window and thread remain alive as long as at least one `Arc<MessageWindow>` exists, then
/// tear down cleanly on drop.
pub struct MessageWindow {
    hwnd: isize,
    thread_id: u32,
    inner: Arc<WindowInner>,
    join: Mutex<Option<JoinHandle<()>>>,
}

impl MessageWindow {
    /// Acquire a reference to the shared hidden top-level message window, starting its thread if
    /// none is currently running.
    pub fn acquire() -> Option<Arc<Self>> {
        let mut shared = SHARED_WINDOW.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(existing) = shared.as_ref().and_then(Weak::upgrade) {
            return Some(existing);
        }

        let inner = Arc::new(WindowInner::new());
        let thread_inner = Arc::clone(&inner);
        let (tx, rx) = std_mpsc::sync_channel::<Option<(isize, u32)>>(1);

        let spawned = std::thread::Builder::new()
            .name("zerorgb-win-msg".into())
            .spawn(move || {
                let tid = unsafe { GetCurrentThreadId() };
                let class_name = encode_wide(WINDOW_CLASS_NAME);
                if !register_window_class(&class_name) {
                    let _ = tx.send(None);
                    return;
                }
                let hwnd = create_hidden_popup_window(&class_name);
                if hwnd.is_null() {
                    let err = unsafe { GetLastError() };
                    tracing::error!("CreateWindowExW for message window failed: os error {err}");
                    let _ = tx.send(None);
                    return;
                }

                THREAD_INNER.with(|cell| *cell.borrow_mut() = Some(thread_inner));
                let _ = tx.send(Some((hwnd as isize, tid)));

                let mut msg: MSG = unsafe { std::mem::zeroed() };
                loop {
                    let ret = unsafe { GetMessageW(&raw mut msg, null_mut(), 0, 0) };
                    if ret <= 0 {
                        break;
                    }
                    unsafe {
                        TranslateMessage(&raw const msg);
                        DispatchMessageW(&raw const msg);
                    }
                }
                THREAD_INNER.with(|cell| *cell.borrow_mut() = None);
            });

        let join = match spawned {
            Ok(j) => j,
            Err(e) => {
                tracing::error!("failed to spawn Win32 message thread: {e}");
                return None;
            }
        };

        if let Ok(Some((hwnd, thread_id))) = rx.recv() {
            let win = Arc::new(Self {
                hwnd,
                thread_id,
                inner,
                join: Mutex::new(Some(join)),
            });
            *shared = Some(Arc::downgrade(&win));
            Some(win)
        } else {
            let _ = join.join();
            None
        }
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd as HWND
    }

    pub fn thread_id(&self) -> u32 {
        self.thread_id
    }

    /// Register a message handler on this window. Dropping the returned [`HandlerGuard`]
    /// unregisters it.
    pub fn register_handler(self: &Arc<Self>, handler: MessageHandler) -> HandlerGuard {
        let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        self.inner
            .handlers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id, handler);
        HandlerGuard {
            win: Arc::clone(self),
            id,
        }
    }

    /// Post a closure to run asynchronously on the Win32 message thread.
    pub fn post_to_thread(&self, f: impl FnOnce(HWND) + Send + 'static) -> bool {
        let raw = Box::into_raw(Box::new(ThreadTask(Box::new(f))));
        let ok = unsafe { PostMessageW(self.hwnd(), WM_APP_TASK, 0, raw as LPARAM) };
        if ok == 0 {
            // Reclaim task if PostMessageW failed (e.g. window already destroyed).
            let _ = unsafe { Box::from_raw(raw) };
            false
        } else {
            true
        }
    }

    /// Run a closure synchronously on the Win32 message thread and return its result.
    /// Runs inline if already on the message thread.
    pub fn run_on_thread<R: Send + 'static>(
        &self,
        f: impl FnOnce(HWND) -> R + Send + 'static,
    ) -> Option<R> {
        if unsafe { GetCurrentThreadId() } == self.thread_id {
            return Some(f(self.hwnd()));
        }
        let (tx, rx) = std_mpsc::sync_channel::<R>(1);
        if !self.post_to_thread(move |hwnd| {
            let _ = tx.send(f(hwnd));
        }) {
            return None;
        }
        rx.recv().ok()
    }

    /// Acquire a ref-counted `WTSRegisterSessionNotification` subscription on this window.
    pub fn acquire_wts_session(self: &Arc<Self>) -> WtsSessionGuard {
        let prev = self.inner.wts_refcount.fetch_add(1, Ordering::AcqRel);
        if prev == 0 {
            self.run_on_thread(|hwnd| {
                if unsafe { WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) } == 0 {
                    let err = unsafe { GetLastError() };
                    tracing::error!("WTSRegisterSessionNotification failed: os error {err}");
                } else {
                    tracing::info!("session-lock listener registered");
                }
            });
        }
        WtsSessionGuard {
            win: Arc::clone(self),
        }
    }
}

impl Drop for MessageWindow {
    fn drop(&mut self) {
        if let Ok(mut shared) = SHARED_WINDOW.lock() {
            if shared.as_ref().is_some_and(|w| w.strong_count() == 0) {
                *shared = None;
            }
        }
        if self.hwnd != 0 {
            unsafe {
                PostMessageW(self.hwnd(), WM_CLOSE, 0, 0);
            }
        }
        if let Some(join) = self
            .join
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            if join.thread().id() != std::thread::current().id() {
                let _ = join.join();
            }
        }
    }
}

/// RAII guard removing a registered message handler when dropped.
pub struct HandlerGuard {
    win: Arc<MessageWindow>,
    id: u64,
}

impl Drop for HandlerGuard {
    fn drop(&mut self) {
        self.win
            .inner
            .handlers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.id);
    }
}

/// RAII guard releasing the ref-counted `WTSRegisterSessionNotification` registration.
pub struct WtsSessionGuard {
    win: Arc<MessageWindow>,
}

impl Drop for WtsSessionGuard {
    fn drop(&mut self) {
        if self.win.inner.wts_refcount.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.win.post_to_thread(|hwnd| unsafe {
                WTSUnRegisterSessionNotification(hwnd);
                tracing::info!("session-lock listener unregistered");
            });
        }
    }
}

/// Manual-reset Win32 event wrapper allowing `WM_ENDSESSION` to pump `WM_APP_TASK` messages on
/// the Win32 message thread while waiting for clean service shutdown to finish.
pub(crate) struct Win32Event {
    handle: isize,
}

impl Win32Event {
    pub(crate) fn new() -> Option<Self> {
        let h = unsafe { CreateEventW(null(), 1, 0, null()) };
        if h.is_null() {
            None
        } else {
            Some(Self { handle: h as isize })
        }
    }

    pub(crate) fn signal(&self) {
        if self.handle != 0 {
            unsafe {
                SetEvent(self.handle as HANDLE);
            }
        }
    }

    /// Wait on the Win32 message thread until signaled or `timeout` elapses, dispatching pending
    /// window messages (`WM_APP_TASK` etc.) so shutdown cleanup never deadlocks.
    pub(crate) fn pump_wait_on_message_thread(&self, timeout: Duration) {
        if self.handle == 0 {
            return;
        }
        let deadline = Instant::now() + timeout;
        let handle = self.handle as HANDLE;
        loop {
            let mut msg: MSG = unsafe { std::mem::zeroed() };
            while unsafe { PeekMessageW(&raw mut msg, null_mut(), 0, 0, PM_REMOVE) } != 0 {
                unsafe {
                    TranslateMessage(&raw const msg);
                    DispatchMessageW(&raw const msg);
                }
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            let ms = remaining.as_millis().min(u128::from(u32::MAX - 1)) as u32;
            let res =
                unsafe { MsgWaitForMultipleObjects(1, &raw const handle, 0, ms, QS_ALLINPUT) };
            if res == WAIT_OBJECT_0 {
                break;
            }
            if res != WAIT_OBJECT_0 + 1 {
                break;
            }
        }
    }
}

impl Drop for Win32Event {
    fn drop(&mut self) {
        if self.handle != 0 {
            unsafe {
                CloseHandle(self.handle as HANDLE);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetParent, GetWindowLongPtrW, SendMessageW, GWL_EXSTYLE, GWL_STYLE, WM_USER,
    };

    #[test]
    fn shared_window_is_hidden_top_level_popup_and_dispatches_handlers() {
        let win1 = MessageWindow::acquire().expect("message window acquires");
        let win2 = MessageWindow::acquire().expect("second acquire shares window");
        assert_eq!(win1.hwnd(), win2.hwnd());
        assert_eq!(win1.thread_id(), win2.thread_id());

        // Must be a top-level WS_POPUP window (never HWND_MESSAGE).
        let parent = unsafe { GetParent(win1.hwnd()) };
        assert!(parent.is_null(), "hidden window must be top-level");
        let style = unsafe { GetWindowLongPtrW(win1.hwnd(), GWL_STYLE) } as u32;
        let ex_style = unsafe { GetWindowLongPtrW(win1.hwnd(), GWL_EXSTYLE) } as u32;
        assert_ne!(style & WS_POPUP, 0);
        assert_ne!(ex_style & WS_EX_TOOLWINDOW, 0);
        assert_ne!(ex_style & WS_EX_NOACTIVATE, 0);

        let tid_on_thread = win1
            .run_on_thread(|_| unsafe { GetCurrentThreadId() })
            .unwrap();
        assert_eq!(tid_on_thread, win1.thread_id());

        let hits = Arc::new(AtomicUsize::new(0));
        let hits_clone = Arc::clone(&hits);
        let msg_id = WM_USER + 42;
        let guard = win1.register_handler(Arc::new(move |_hwnd, msg, wparam, _lparam| {
            if msg == msg_id {
                hits_clone.fetch_add(1, Ordering::SeqCst);
                return Some(wparam as LRESULT + 10);
            }
            None
        }));

        let res = unsafe { SendMessageW(win1.hwnd(), msg_id, 5, 0) };
        assert_eq!(res, 15);
        assert_eq!(hits.load(Ordering::SeqCst), 1);

        drop(guard);
        let res_after = unsafe { SendMessageW(win1.hwnd(), msg_id, 5, 0) };
        assert_eq!(res_after, 0);
        assert_eq!(hits.load(Ordering::SeqCst), 1);
    }
}
