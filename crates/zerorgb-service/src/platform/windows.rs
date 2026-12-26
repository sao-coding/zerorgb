use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use windows_sys::Win32::UI::WindowsAndMessaging::{WM_ENDSESSION, WM_QUERYENDSESSION};

use crate::window::{HandlerGuard, MessageWindow, Win32Event};

/// End of the HTML renderer's file name in a release.
pub const RENDERER_ASSET_SUFFIX: &str = "x64.exe";

/// Every file can be started on Windows.
#[allow(clippy::unnecessary_wraps)] // same signature as on Linux
pub fn make_executable(_file: &Path) -> std::io::Result<()> {
    Ok(())
}

/// Returns `true` if the current process has an elevated administrator token.
pub fn is_elevated() -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::Security::{
        GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw mut token) == 0 {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut ret_len: u32 = 0;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            (&raw mut elevation).cast(),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &raw mut ret_len,
        );
        CloseHandle(token);
        ok != 0 && elevation.TokenIsElevated != 0
    }
}

const END_SESSION_WAIT: Duration = Duration::from_secs(4);

pub(crate) struct EndSessionGuard {
    _handler: Option<HandlerGuard>,
    done: Option<Arc<Win32Event>>,
}

impl EndSessionGuard {
    pub(crate) fn signal_shutdown_complete(&self) {
        if let Some(ev) = &self.done {
            ev.signal();
        }
    }
}

pub(crate) fn register_end_session_handler(
    on_end_session: Arc<dyn Fn() -> bool + Send + Sync>,
) -> EndSessionGuard {
    let Some(win) = MessageWindow::acquire() else {
        return EndSessionGuard {
            _handler: None,
            done: None,
        };
    };
    let done = Win32Event::new().map(Arc::new);
    let done_wait = done.clone();
    let handler = win.register_handler(Arc::new(move |_hwnd, msg, wparam, _lparam| match msg {
        WM_QUERYENDSESSION => Some(1),
        WM_ENDSESSION => {
            if wparam != 0 {
                tracing::info!("received WM_ENDSESSION: requesting clean service shutdown");
                let has_listener = on_end_session();
                if has_listener {
                    if let Some(ev) = &done_wait {
                        ev.pump_wait_on_message_thread(END_SESSION_WAIT);
                    }
                }
            }
            Some(0)
        }
        _ => None,
    }));
    EndSessionGuard {
        _handler: Some(handler),
        done,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SendMessageW, WM_ENDSESSION, WM_QUERYENDSESSION,
    };
    use zerorgb_core::AppPaths;

    use crate::capabilities::PlatformCapabilities;
    use crate::profiles::ProfileStore;
    use crate::secrets::MemorySecretStore;
    use crate::service::ProfileService;
    use crate::watchers::{NoopDisplayPowerWatcher, NoopForegroundWatcher, NoopSessionLockWatcher};
    use crate::window::MessageWindow;

    #[tokio::test(flavor = "multi_thread")]
    async fn windows_end_session_triggers_clean_service_shutdown() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::with_config_dir(dir.path());
        let profiles = Arc::new(ProfileStore::from_paths(
            &paths,
            Arc::new(MemorySecretStore::new()),
        ));
        let svc = ProfileService::start(
            paths,
            None,
            None,
            profiles,
            Arc::new(NoopForegroundWatcher),
            Arc::new(NoopDisplayPowerWatcher),
            Arc::new(NoopSessionLockWatcher),
            PlatformCapabilities::default(),
        );
        let win = MessageWindow::acquire().expect("message window");

        let query_res = unsafe { SendMessageW(win.hwnd(), WM_QUERYENDSESSION, 0, 0) };
        assert_eq!(query_res, 1);

        // wparam == 0 means session end was cancelled.
        let cancelled_res = unsafe { SendMessageW(win.hwnd(), WM_ENDSESSION, 0, 0) };
        assert_eq!(cancelled_res, 0);
        assert!(!svc.is_shutdown_requested());

        // Spawn a host task awaiting wait_for_shutdown_request and calling svc.shutdown().
        let svc_wait = Arc::clone(&svc);
        let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
        let host = tokio::spawn(async move {
            let fut = svc_wait.wait_for_shutdown_request();
            tokio::pin!(fut);
            let _ = ready_tx.send(());
            fut.await;
            svc_wait.shutdown();
        });
        ready_rx.await.unwrap();
        tokio::task::yield_now().await;

        let end_res = unsafe { SendMessageW(win.hwnd(), WM_ENDSESSION, 1, 0) };
        assert_eq!(end_res, 0);
        assert!(svc.is_shutdown_requested());
        tokio::time::timeout(Duration::from_secs(2), host)
            .await
            .unwrap()
            .unwrap();
    }
}
