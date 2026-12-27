//! Local transport for `zerorgb_api::wire` (newline-delimited JSON): a named pipe on Windows, a
//! Unix domain socket elsewhere.
//!
//! Server ACL:
//! - On Windows, grants access to `SYSTEM`, `Administrators`, and the current process user's SID
//!   (never `IU`, so other interactive users cannot reach it) plus a Medium mandatory integrity
//!   label (`S:(ML;;NW;;;ME)`) so an unelevated UI/CLI of the same user can still connect when
//!   the daemon runs elevated.
//! - On Unix, defaults to current UID only (`0o700` dir / `0o600` socket), or group access
//!   (`0o750` dir / `0o660` socket) when `allow_group` is set.
//!
//! The protocol logic is generic over any `AsyncRead + AsyncWrite` stream; only creating /
//! opening the endpoint is platform-specific.

use std::collections::HashMap;
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::io::{
    AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader,
};
use tokio::sync::{broadcast, mpsc, oneshot, watch};
use tokio::task::{JoinHandle, JoinSet};
use zerorgb_api::wire::{ClientBody, ClientMessage, ServerMessage, MAX_FRAME_BYTES, WIRE_VERSION};
use zerorgb_api::{ApiError, Command, ControlPlane, ErrorCode, Event, Origin, Query, Response};

pub use zerorgb_api::wire::AppEventFrame;

/// Client name the CLI sends in `Hello`; such connections get `Origin::Cli`.
pub const CLI_CLIENT_NAME: &str = "zerorgb-cli";

/// Client name the desktop UI sends in `Hello`; such connections get `Origin::Ui`.
pub const UI_CLIENT_NAME: &str = "zerorgb-app";

/// Boxed `Send` future used by async RPC call handlers.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Async RPC handler invoked for [`ClientBody::Call`] requests.
pub type AsyncCallHandler = Arc<
    dyn Fn(
            String,
            serde_json::Value,
            Origin,
        ) -> BoxFuture<'static, Result<serde_json::Value, ApiError>>
        + Send
        + Sync,
>;

/// Factory returning a broadcast receiver for [`ClientBody::SubscribeAppEvents`].
pub type AppEventSubscriber = Arc<dyn Fn() -> broadcast::Receiver<AppEventFrame> + Send + Sync>;

/// Optional callbacks and channels wired into [`PipeServer`].
#[derive(Clone, Default)]
pub struct ServerHooks {
    pub call_handler: Option<AsyncCallHandler>,
    pub app_events: Option<AppEventSubscriber>,
    pub shutdown_tx: Option<watch::Sender<bool>>,
    pub shutdown_hook: Option<Arc<dyn Fn() + Send + Sync>>,
    /// Live count of active `SubscribeAppEvents` connections from [`UI_CLIENT_NAME`].
    pub ui_app_event_subscribers: Arc<AtomicUsize>,
}

impl ServerHooks {
    /// Attach a synchronous `Call` handler; each call runs inside `tokio::task::spawn_blocking`.
    #[must_use]
    pub fn with_call_handler<F>(mut self, handler: F) -> Self
    where
        F: Fn(String, serde_json::Value, Origin) -> Result<serde_json::Value, ApiError>
            + Send
            + Sync
            + 'static,
    {
        let handler = Arc::new(handler);
        self.call_handler = Some(Arc::new(move |method, params, origin| {
            let handler = Arc::clone(&handler);
            Box::pin(async move {
                tokio::task::spawn_blocking(move || handler(method, params, origin))
                    .await
                    .map_err(|e| {
                        ApiError::new(ErrorCode::Internal, format!("call handler panicked: {e}"))
                    })?
            })
        }));
        self
    }

    /// Attach an async `Call` handler; each call runs in its own spawned Tokio task.
    #[must_use]
    pub fn with_async_call_handler<F, Fut>(mut self, handler: F) -> Self
    where
        F: Fn(String, serde_json::Value, Origin) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<serde_json::Value, ApiError>> + Send + 'static,
    {
        self.call_handler = Some(Arc::new(move |method, params, origin| {
            Box::pin(handler(method, params, origin))
        }));
        self
    }

    /// Attach a broadcast channel for `SubscribeAppEvents` streams.
    #[must_use]
    pub fn with_app_events(mut self, sender: broadcast::Sender<AppEventFrame>) -> Self {
        self.app_events = Some(Arc::new(move || sender.subscribe()));
        self
    }

    /// Attach a custom subscriber factory for `SubscribeAppEvents` streams.
    #[must_use]
    pub fn with_app_event_subscriber<F>(mut self, subscriber: F) -> Self
    where
        F: Fn() -> broadcast::Receiver<AppEventFrame> + Send + Sync + 'static,
    {
        self.app_events = Some(Arc::new(subscriber));
        self
    }

    /// Attach a callback invoked right after a `Shutdown` request is acknowledged.
    #[must_use]
    pub fn with_shutdown_hook<F>(mut self, hook: F) -> Self
    where
        F: Fn() + Send + Sync + 'static,
    {
        self.shutdown_hook = Some(Arc::new(hook));
        self
    }
}

/// Options controlling endpoint creation for [`PipeServer::bind_with_options`].
#[derive(Debug, Clone, Copy, Default)]
pub struct PipeOptions {
    /// On Unix, allow members of the server's group to connect (`0o750` dir / `0o660` socket)
    /// instead of restricting to the same UID (`0o700` dir / `0o600` socket).
    pub allow_group: bool,
}

/// Bound pipe / socket server ready to accept connections via [`PipeServer::serve`].
pub struct PipeServer {
    #[cfg(windows)]
    inner: windows::Server,
    #[cfg(unix)]
    inner: unix::Server,
    hooks: ServerHooks,
    shutdown_rx: watch::Receiver<bool>,
}

impl PipeServer {
    /// Bind `pipe_name` with default private permissions, failing immediately if another server
    /// already owns it.
    pub async fn bind(pipe_name: &str) -> io::Result<Self> {
        Self::bind_with_options(pipe_name, PipeOptions::default()).await
    }

    /// Bind `pipe_name` with explicit [`PipeOptions`], failing immediately if another server
    /// already owns it.
    #[allow(clippy::unused_async, clippy::unused_async_trait_impl)]
    pub async fn bind_with_options(pipe_name: &str, options: PipeOptions) -> io::Result<Self> {
        #[cfg(windows)]
        let inner = {
            let _ = options;
            windows::bind(pipe_name)?
        };
        #[cfg(unix)]
        let inner = unix::bind_server(pipe_name, options).await?;
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        Ok(Self {
            inner,
            hooks: ServerHooks {
                shutdown_tx: Some(shutdown_tx),
                ..ServerHooks::default()
            },
            shutdown_rx,
        })
    }

    /// Returns a watch receiver that becomes `true` after a client sends `Shutdown` and receives
    /// its acknowledgement.
    pub fn shutdown_rx(&self) -> watch::Receiver<bool> {
        self.shutdown_rx.clone()
    }

    /// Shared counter of active `SubscribeAppEvents` connections whose `Hello` named
    /// [`UI_CLIENT_NAME`]. Incremented after acknowledging subscription and decremented immediately
    /// when the stream closes or the server task is aborted.
    #[must_use]
    pub fn ui_subscriber_count(&self) -> Arc<AtomicUsize> {
        Arc::clone(&self.hooks.ui_app_event_subscribers)
    }

    /// Attach a synchronous `Call` handler; each call runs inside `tokio::task::spawn_blocking`.
    #[must_use]
    pub fn with_call_handler<F>(mut self, handler: F) -> Self
    where
        F: Fn(String, serde_json::Value, Origin) -> Result<serde_json::Value, ApiError>
            + Send
            + Sync
            + 'static,
    {
        self.hooks = self.hooks.with_call_handler(handler);
        self
    }

    /// Attach an async `Call` handler; each call runs in its own spawned Tokio task.
    #[must_use]
    pub fn with_async_call_handler<F, Fut>(mut self, handler: F) -> Self
    where
        F: Fn(String, serde_json::Value, Origin) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<serde_json::Value, ApiError>> + Send + 'static,
    {
        self.hooks = self.hooks.with_async_call_handler(handler);
        self
    }

    /// Attach a broadcast channel for `SubscribeAppEvents` streams.
    #[must_use]
    pub fn with_app_events(mut self, sender: broadcast::Sender<AppEventFrame>) -> Self {
        self.hooks = self.hooks.with_app_events(sender);
        self
    }

    /// Attach a custom subscriber factory for `SubscribeAppEvents` streams.
    #[must_use]
    pub fn with_app_event_subscriber<F>(mut self, subscriber: F) -> Self
    where
        F: Fn() -> broadcast::Receiver<AppEventFrame> + Send + Sync + 'static,
    {
        self.hooks = self.hooks.with_app_event_subscriber(subscriber);
        self
    }

    /// Attach a callback invoked right after a `Shutdown` request is acknowledged.
    #[must_use]
    pub fn with_shutdown_hook<F>(mut self, hook: F) -> Self
    where
        F: Fn() + Send + Sync + 'static,
    {
        self.hooks = self.hooks.with_shutdown_hook(hook);
        self
    }

    /// Accept connections forever. Abort the task to stop.
    pub async fn serve(self, cp: Arc<dyn ControlPlane>) -> io::Result<()> {
        #[cfg(windows)]
        {
            self.inner.serve(cp, self.hooks).await
        }
        #[cfg(unix)]
        {
            self.inner.serve(cp, self.hooks).await
        }
    }
}

/// Serve forever on `pipe_name` (e.g. `zerorgb_api::wire::PIPE_NAME`). Abort the task to stop.
///
/// Fails immediately if another server already owns `pipe_name` (first-instance check).
pub async fn serve(cp: Arc<dyn ControlPlane>, pipe_name: &str) -> io::Result<()> {
    PipeServer::bind(pipe_name).await?.serve(cp).await
}

#[cfg(unix)]
mod unix {
    use super::{handle_connection_with, io, Arc, ControlPlane, PipeOptions, ServerHooks};
    use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt};
    use std::path::{Path, PathBuf};
    use tokio::net::{UnixListener, UnixStream};

    const SYSTEM_SOCKET_PATH: &str = "/run/zerorgb/zerorgb.sock";

    /// Socket path of endpoint `name`. A name with a `/` is used as the path itself; otherwise the
    /// socket is `$XDG_RUNTIME_DIR/<name>.sock`, or `~/.cache/zerorgb/<name>.sock` without a login
    /// session.
    fn socket_path(name: &str) -> io::Result<PathBuf> {
        if name.contains('/') {
            return Ok(name.into());
        }
        let env_dir = |key| {
            std::env::var_os(key)
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
        };
        let dir = env_dir("XDG_RUNTIME_DIR")
            .or_else(|| Some(env_dir("HOME")?.join(".cache").join("zerorgb")))
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    "neither XDG_RUNTIME_DIR nor HOME is set",
                )
            })?;
        Ok(dir.join(format!("{name}.sock")))
    }

    /// Removes the socket file when the server task ends.
    struct SocketFile(PathBuf);
    impl Drop for SocketFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    pub(super) struct Server {
        listener: UnixListener,
        _file: SocketFile,
        own_uid: u32,
        allow_group: bool,
        path: PathBuf,
    }

    async fn bind_listener(path: &Path, options: PipeOptions) -> io::Result<UnixListener> {
        let (dir_mode, sock_mode) = if options.allow_group {
            (0o750, 0o660)
        } else {
            (0o700, 0o600)
        };
        if let Some(dir) = path.parent() {
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(dir_mode)
                .create(dir)?;
        }
        let listener = match UnixListener::bind(path) {
            Err(e) if e.kind() == io::ErrorKind::AddrInUse => {
                // Another server, or the file a crashed one left behind?
                match UnixStream::connect(path).await {
                    // Never delete a file of another kind (`--pipe` names any path).
                    Err(c)
                        if c.kind() == io::ErrorKind::ConnectionRefused
                            && std::fs::symlink_metadata(path)?.file_type().is_socket() =>
                    {
                        std::fs::remove_file(path)?;
                        UnixListener::bind(path)?
                    }
                    _ => return Err(e),
                }
            }
            other => other?,
        };
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(sock_mode))?;
        Ok(listener)
    }

    pub(super) async fn bind_server(name: &str, options: PipeOptions) -> io::Result<Server> {
        let path = socket_path(name)?;
        let listener = bind_listener(&path, options).await?;
        let own_uid = std::fs::metadata(&path)?.uid();
        Ok(Server {
            listener,
            _file: SocketFile(path.clone()),
            own_uid,
            allow_group: options.allow_group,
            path,
        })
    }

    impl Server {
        pub(super) async fn serve(
            self,
            cp: Arc<dyn ControlPlane>,
            hooks: ServerHooks,
        ) -> io::Result<()> {
            tracing::info!("listening on {}", self.path.display());
            let mut conns = tokio::task::JoinSet::new();
            loop {
                while conns.try_join_next().is_some() {}
                match self.listener.accept().await {
                    Ok((client, _)) => {
                        if !self.allow_group
                            && client.peer_cred().map(|c| c.uid()).ok() != Some(self.own_uid)
                        {
                            tracing::warn!("refused a socket client of another user");
                            continue;
                        }
                        let cp = Arc::clone(&cp);
                        let hooks = hooks.clone();
                        conns.spawn(async move {
                            if let Err(e) = handle_connection_with(cp, hooks, client).await {
                                tracing::debug!("socket connection ended: {e}");
                            }
                        });
                    }
                    Err(e) => {
                        // Typically out of file descriptors; do not spin on it.
                        tracing::debug!("socket accept failed: {e}");
                        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                    }
                }
            }
        }
    }

    async fn connect_path(path: &Path) -> io::Result<UnixStream> {
        UnixStream::connect(path).await.map_err(|e| match e.kind() {
            // A socket file without a server is "not running", like a missing file.
            io::ErrorKind::ConnectionRefused => io::Error::new(io::ErrorKind::NotFound, e),
            _ => e,
        })
    }

    pub(super) async fn open(name: &str) -> io::Result<UnixStream> {
        if name.contains('/') {
            return connect_path(Path::new(name)).await;
        }
        match socket_path(name) {
            Ok(path) => match connect_path(&path).await {
                Ok(stream) => Ok(stream),
                Err(e)
                    if e.kind() == io::ErrorKind::NotFound
                        && name == zerorgb_api::wire::PIPE_NAME =>
                {
                    connect_path(Path::new(SYSTEM_SOCKET_PATH)).await
                }
                Err(e) => Err(e),
            },
            Err(_e) if name == zerorgb_api::wire::PIPE_NAME => {
                connect_path(Path::new(SYSTEM_SOCKET_PATH)).await
            }
            Err(e) => Err(e),
        }
    }
}

#[cfg(windows)]
mod windows {
    use super::{handle_connection_with, io, Arc, ControlPlane, ServerHooks};
    use std::borrow::Cow;
    use std::ffi::c_void;
    use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeServer, ServerOptions};
    use windows_sys::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, HLOCAL};
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
        SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::{
        GetTokenInformation, TokenUser, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY,
        TOKEN_USER,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    const ERROR_PIPE_BUSY: i32 = 231;

    fn normalize_pipe_name(pipe_name: &str) -> Cow<'_, str> {
        if pipe_name.starts_with(r"\\") {
            Cow::Borrowed(pipe_name)
        } else {
            Cow::Owned(format!(r"\\.\pipe\{pipe_name}"))
        }
    }

    struct LocalMem(HLOCAL);
    impl Drop for LocalMem {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    LocalFree(self.0);
                }
            }
        }
    }

    pub(super) struct PipeSecurity {
        _sd: LocalMem,
        sa: SECURITY_ATTRIBUTES,
    }

    // SAFETY: The self-relative SECURITY_DESCRIPTOR allocated by Windows is immutable once
    // constructed and freed only on Drop.
    unsafe impl Send for PipeSecurity {}
    unsafe impl Sync for PipeSecurity {}

    impl PipeSecurity {
        pub(super) fn new() -> io::Result<Self> {
            let sddl = build_sddl();
            let wide: Vec<u16> = sddl.encode_utf16().chain(std::iter::once(0)).collect();
            let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
            let ok = unsafe {
                ConvertStringSecurityDescriptorToSecurityDescriptorW(
                    wide.as_ptr(),
                    SDDL_REVISION_1,
                    &raw mut sd,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            let sa = SECURITY_ATTRIBUTES {
                nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: sd,
                bInheritHandle: 0,
            };
            Ok(Self {
                _sd: LocalMem(sd),
                sa,
            })
        }

        fn as_raw_ptr(&self) -> *mut c_void {
            (&raw const self.sa).cast::<c_void>().cast_mut()
        }
    }

    fn current_user_sid_string() -> Option<String> {
        let mut token: HANDLE = std::ptr::null_mut();
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw mut token) } == 0 {
            return None;
        }
        struct TokenHandle(HANDLE);
        impl Drop for TokenHandle {
            fn drop(&mut self) {
                unsafe {
                    CloseHandle(self.0);
                }
            }
        }
        let _guard = TokenHandle(token);

        let mut needed = 0u32;
        unsafe {
            GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &raw mut needed);
        }
        if needed == 0 {
            return None;
        }
        let mut buf = vec![0u64; (needed as usize).div_ceil(std::mem::size_of::<u64>())];
        if unsafe {
            GetTokenInformation(
                token,
                TokenUser,
                buf.as_mut_ptr().cast(),
                needed,
                &raw mut needed,
            )
        } == 0
        {
            return None;
        }
        // SAFETY: `buf` is u64-aligned (8 bytes >= align_of::<TOKEN_USER>()) and sized >= `needed`.
        #[allow(clippy::cast_ptr_alignment)]
        let user = unsafe { &*buf.as_ptr().cast::<TOKEN_USER>() };
        let mut wide_sid: *mut u16 = std::ptr::null_mut();
        if unsafe { ConvertSidToStringSidW(user.User.Sid, &raw mut wide_sid) } == 0
            || wide_sid.is_null()
        {
            return None;
        }
        let _sid_mem = LocalMem(wide_sid.cast());
        let mut len = 0usize;
        while unsafe { *wide_sid.add(len) } != 0 {
            len += 1;
        }
        let slice = unsafe { std::slice::from_raw_parts(wide_sid, len) };
        Some(String::from_utf16_lossy(slice))
    }

    fn build_sddl() -> String {
        use std::fmt::Write as _;
        // Protected DACL granting full control to SYSTEM, Administrators, and the current process
        // user's SID (never IU, so only the owning user, SYSTEM, and Administrators can connect),
        // plus a Medium mandatory integrity label so an unelevated UI/CLI of the same user can
        // still connect when the daemon runs elevated.
        let mut sddl = String::from("D:P(A;;GA;;;SY)(A;;GA;;;BA)");
        if let Some(sid) = current_user_sid_string() {
            if sid != "S-1-5-18" && sid != "S-1-5-32-544" {
                let _ = write!(sddl, "(A;;GA;;;{sid})");
            }
        }
        sddl.push_str("S:(ML;;NW;;;ME)");
        sddl
    }

    fn create_instance(
        pipe_name: &str,
        first: bool,
        sec: &PipeSecurity,
    ) -> io::Result<NamedPipeServer> {
        let mut opts = ServerOptions::new();
        if first {
            opts.first_pipe_instance(true);
        }
        // SAFETY: `sec` owns a valid SECURITY_ATTRIBUTES pointing to a valid SECURITY_DESCRIPTOR
        // for the duration of `CreateNamedPipeW`.
        unsafe { opts.create_with_security_attributes_raw(pipe_name, sec.as_raw_ptr()) }
    }

    pub(super) struct Server {
        pipe_name: String,
        sec: PipeSecurity,
        first: NamedPipeServer,
    }

    pub(super) fn bind(pipe_name: &str) -> io::Result<Server> {
        let pipe_name = normalize_pipe_name(pipe_name).into_owned();
        let sec = PipeSecurity::new()?;
        let first = create_instance(&pipe_name, true, &sec)?;
        Ok(Server {
            pipe_name,
            sec,
            first,
        })
    }

    impl Server {
        pub(super) async fn serve(
            self,
            cp: Arc<dyn ControlPlane>,
            hooks: ServerHooks,
        ) -> io::Result<()> {
            let mut server = self.first;
            tracing::info!("listening on {}", self.pipe_name);
            let mut conns = tokio::task::JoinSet::new();
            loop {
                while conns.try_join_next().is_some() {}
                if let Err(e) = server.connect().await {
                    // A client that vanished between create and connect; start over with a fresh instance.
                    tracing::debug!("pipe connect failed: {e}");
                    server = create_instance(&self.pipe_name, false, &self.sec)?;
                    continue;
                }
                // Create the next instance before handling this client so new clients never see
                // "pipe not found" while we are busy.
                let next = create_instance(&self.pipe_name, false, &self.sec)?;
                let client = std::mem::replace(&mut server, next);
                let cp = Arc::clone(&cp);
                let hooks = hooks.clone();
                conns.spawn(async move {
                    if let Err(e) = handle_connection_with(cp, hooks, client).await {
                        tracing::debug!("pipe connection ended: {e}");
                    }
                });
            }
        }
    }

    pub(super) async fn open(
        pipe_name: &str,
    ) -> io::Result<tokio::net::windows::named_pipe::NamedPipeClient> {
        let pipe_name = normalize_pipe_name(pipe_name);
        // All instances busy: retry briefly (the server creates a new instance per client).
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            match ClientOptions::new().open(pipe_name.as_ref()) {
                Ok(c) => return Ok(c),
                Err(e)
                    if e.raw_os_error() == Some(ERROR_PIPE_BUSY)
                        && tokio::time::Instant::now() < deadline =>
                {
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                }
                Err(e) => return Err(e),
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use windows_sys::Win32::Security::Authorization::{
            ConvertSecurityDescriptorToStringSecurityDescriptorW, SDDL_REVISION_1,
        };
        use windows_sys::Win32::Security::{DACL_SECURITY_INFORMATION, LABEL_SECURITY_INFORMATION};

        #[test]
        fn pipe_security_descriptor_includes_system_admins_and_owner_without_iu() {
            let sec = PipeSecurity::new().unwrap();
            let mut sddl_ptr: *mut u16 = std::ptr::null_mut();
            let mut sddl_len = 0u32;
            let ok = unsafe {
                ConvertSecurityDescriptorToStringSecurityDescriptorW(
                    sec.sa.lpSecurityDescriptor,
                    SDDL_REVISION_1,
                    DACL_SECURITY_INFORMATION | LABEL_SECURITY_INFORMATION,
                    &raw mut sddl_ptr,
                    &raw mut sddl_len,
                )
            };
            assert_ne!(ok, 0);
            let _mem = LocalMem(sddl_ptr.cast());
            let mut len = 0usize;
            while unsafe { *sddl_ptr.add(len) } != 0 {
                len += 1;
            }
            let sddl =
                String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(sddl_ptr, len) });
            assert!(sddl.contains("(A;;GA;;;SY)"), "missing SYSTEM ACE: {sddl}");
            assert!(sddl.contains("(A;;GA;;;BA)"), "missing Admins ACE: {sddl}");
            assert!(
                !sddl.contains(";IU)") && !sddl.contains("S-1-5-4"),
                "unexpected Interactive User ACE: {sddl}"
            );
            let owner_sid = current_user_sid_string().expect("current process user SID");
            if owner_sid != "S-1-5-18" && owner_sid != "S-1-5-32-544" {
                // The built-in Administrator account (RID 500, used by CI runners) is written
                // with its SDDL alias instead of the full SID.
                let alias = if owner_sid.ends_with("-500") {
                    "(A;;GA;;;LA)".to_owned()
                } else {
                    format!("(A;;GA;;;{owner_sid})")
                };
                assert!(
                    sddl.contains(&format!("(A;;GA;;;{owner_sid})")) || sddl.contains(&alias),
                    "missing owner SID ACE ({owner_sid}): {sddl}"
                );
            }
            assert!(
                sddl.contains("S:(ML;;NW;;;ME)"),
                "missing Medium mandatory integrity label ACE: {sddl}"
            );
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum LineRead {
    Line(String),
    TooLarge,
    Eof,
}

/// Read one `\n`-delimited UTF-8 line without buffering more than `max_bytes` in memory.
async fn read_bounded_line<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    max_bytes: usize,
) -> io::Result<LineRead> {
    let mut buf = Vec::new();
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            if buf.is_empty() {
                return Ok(LineRead::Eof);
            }
            if buf.last() == Some(&b'\r') {
                buf.pop();
            }
            let s = String::from_utf8(buf)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
            return Ok(LineRead::Line(s));
        }
        if let Some(pos) = available.iter().position(|&b| b == b'\n') {
            if buf.len().saturating_add(pos) > max_bytes {
                reader.consume(pos + 1);
                return Ok(LineRead::TooLarge);
            }
            let line_bytes = if buf.is_empty() {
                let slice = available[..pos]
                    .strip_suffix(b"\r")
                    .unwrap_or(&available[..pos]);
                let out = slice.to_vec();
                reader.consume(pos + 1);
                out
            } else {
                buf.extend_from_slice(&available[..pos]);
                reader.consume(pos + 1);
                if buf.last() == Some(&b'\r') {
                    buf.pop();
                }
                buf
            };
            let s = String::from_utf8(line_bytes)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
            return Ok(LineRead::Line(s));
        }
        if buf.len().saturating_add(available.len()) > max_bytes {
            return Ok(LineRead::TooLarge);
        }
        let len = available.len();
        buf.extend_from_slice(available);
        reader.consume(len);
    }
}

async fn write_msg<W: AsyncWrite + Unpin>(w: &mut W, msg: &ServerMessage) -> io::Result<()> {
    let mut line = serde_json::to_string(msg).map_err(io::Error::other)?;
    line.push('\n');
    w.write_all(line.as_bytes()).await?;
    w.flush().await
}

enum WriterCmd {
    Send(ServerMessage),
    SendAndAck(ServerMessage, oneshot::Sender<()>),
}

/// Serve one client connection with default [`ServerHooks`].
pub async fn handle_connection<S>(cp: Arc<dyn ControlPlane>, stream: S) -> io::Result<()>
where
    S: AsyncRead + AsyncWrite + Send + 'static,
{
    handle_connection_with(cp, ServerHooks::default(), stream).await
}

/// Serve one client connection: concurrent request/response multiplexed by `id`, or event
/// streaming after `Subscribe` / `SubscribeAppEvents`.
pub async fn handle_connection_with<S>(
    cp: Arc<dyn ControlPlane>,
    hooks: ServerHooks,
    stream: S,
) -> io::Result<()>
where
    S: AsyncRead + AsyncWrite + Send + 'static,
{
    let (r, mut w) = tokio::io::split(stream);
    let mut reader = BufReader::new(r);
    let (writer_tx, mut writer_rx) = mpsc::channel::<WriterCmd>(256);
    let writer_task = tokio::spawn(async move {
        while let Some(cmd) = writer_rx.recv().await {
            match cmd {
                WriterCmd::Send(msg) => {
                    if write_msg(&mut w, &msg).await.is_err() {
                        break;
                    }
                }
                WriterCmd::SendAndAck(msg, ack) => {
                    let res = write_msg(&mut w, &msg).await;
                    let _ = ack.send(());
                    if res.is_err() {
                        break;
                    }
                }
            }
        }
    });

    let mut tasks = JoinSet::new();
    let mut origin = Origin::Api;

    loop {
        while tasks.try_join_next().is_some() {}
        let line = match read_bounded_line(&mut reader, MAX_FRAME_BYTES).await? {
            LineRead::Eof => {
                while tasks.join_next().await.is_some() {}
                drop(writer_tx);
                let _ = writer_task.await;
                return Ok(());
            }
            LineRead::TooLarge => {
                let error = ApiError::new(
                    ErrorCode::InvalidArgument,
                    format!("frame exceeds maximum size of {MAX_FRAME_BYTES} bytes"),
                );
                let (ack_tx, ack_rx) = oneshot::channel();
                if writer_tx
                    .send(WriterCmd::SendAndAck(
                        ServerMessage::Error { id: 0, error },
                        ack_tx,
                    ))
                    .await
                    .is_ok()
                {
                    let _ = ack_rx.await;
                }
                writer_task.abort();
                return Ok(());
            }
            LineRead::Line(line) => line,
        };

        if line.trim().is_empty() {
            continue;
        }

        let msg: ClientMessage = match serde_json::from_str(&line) {
            Ok(m) => m,
            Err(e) => {
                // Echo the id if the line at least carries one.
                let id = serde_json::from_str::<serde_json::Value>(&line)
                    .ok()
                    .and_then(|v| v.get("id").and_then(serde_json::Value::as_u64))
                    .unwrap_or(0);
                let error = ApiError::new(
                    ErrorCode::InvalidArgument,
                    format!("malformed message: {e}"),
                );
                if writer_tx
                    .send(WriterCmd::Send(ServerMessage::Error { id, error }))
                    .await
                    .is_err()
                {
                    break;
                }
                continue;
            }
        };

        let id = msg.id;
        match msg.body {
            ClientBody::Hello {
                wire_version,
                client,
            } => {
                origin = if client == UI_CLIENT_NAME {
                    Origin::Ui
                } else if client == CLI_CLIENT_NAME {
                    Origin::Cli
                } else {
                    Origin::Api
                };
                if wire_version == WIRE_VERSION {
                    let reply = ServerMessage::Hello {
                        wire_version: WIRE_VERSION,
                        server_version: env!("CARGO_PKG_VERSION").to_owned(),
                    };
                    if writer_tx.send(WriterCmd::Send(reply)).await.is_err() {
                        break;
                    }
                } else {
                    let error = ApiError::new(
                        ErrorCode::Unsupported,
                        format!(
                            "wire version {wire_version} not supported (server speaks {WIRE_VERSION})"
                        ),
                    );
                    let (ack_tx, ack_rx) = oneshot::channel();
                    if writer_tx
                        .send(WriterCmd::SendAndAck(
                            ServerMessage::Error { id, error },
                            ack_tx,
                        ))
                        .await
                        .is_ok()
                    {
                        let _ = ack_rx.await;
                    }
                    writer_task.abort();
                    return Ok(());
                }
            }
            ClientBody::Execute(cmd) => {
                let cp = Arc::clone(&cp);
                let writer_tx = writer_tx.clone();
                tasks.spawn(async move {
                    let res = tokio::task::spawn_blocking(move || cp.execute(cmd, origin)).await;
                    let reply = match res {
                        Ok(Ok(())) => ServerMessage::Ok { id },
                        Ok(Err(error)) => ServerMessage::Error { id, error },
                        Err(e) => ServerMessage::Error {
                            id,
                            error: ApiError::new(
                                ErrorCode::Internal,
                                format!("execute task failed: {e}"),
                            ),
                        },
                    };
                    let _ = writer_tx.send(WriterCmd::Send(reply)).await;
                });
            }
            ClientBody::Query(q) => {
                let cp = Arc::clone(&cp);
                let writer_tx = writer_tx.clone();
                tasks.spawn(async move {
                    let res = tokio::task::spawn_blocking(move || cp.query(q)).await;
                    let reply = match res {
                        Ok(Ok(response)) => ServerMessage::Response { id, response },
                        Ok(Err(error)) => ServerMessage::Error { id, error },
                        Err(e) => ServerMessage::Error {
                            id,
                            error: ApiError::new(
                                ErrorCode::Internal,
                                format!("query task failed: {e}"),
                            ),
                        },
                    };
                    let _ = writer_tx.send(WriterCmd::Send(reply)).await;
                });
            }
            ClientBody::Call { method, params } => {
                let handler = hooks.call_handler.clone();
                let writer_tx = writer_tx.clone();
                tasks.spawn(async move {
                    let reply = match handler {
                        Some(h) => match h(method, params, origin).await {
                            Ok(value) => ServerMessage::CallResult { id, value },
                            Err(error) => ServerMessage::Error { id, error },
                        },
                        None => ServerMessage::Error {
                            id,
                            error: ApiError::new(
                                ErrorCode::Unsupported,
                                "RPC calls are not enabled on this server",
                            ),
                        },
                    };
                    let _ = writer_tx.send(WriterCmd::Send(reply)).await;
                });
            }
            ClientBody::Subscribe => {
                // Subscribe before acknowledging so no event in between is lost.
                let rx = cp.subscribe();
                let (ack_tx, ack_rx) = oneshot::channel();
                if writer_tx
                    .send(WriterCmd::SendAndAck(ServerMessage::Ok { id }, ack_tx))
                    .await
                    .is_err()
                {
                    break;
                }
                let _ = ack_rx.await;
                let res = stream_events(rx, reader, writer_tx.clone(), ServerMessage::Event).await;
                while tasks.join_next().await.is_some() {}
                drop(writer_tx);
                let _ = writer_task.await;
                return res;
            }
            ClientBody::SubscribeAppEvents => {
                let Some(sub) = &hooks.app_events else {
                    let error = ApiError::new(
                        ErrorCode::Unsupported,
                        "app event subscription is not enabled on this server",
                    );
                    if writer_tx
                        .send(WriterCmd::Send(ServerMessage::Error { id, error }))
                        .await
                        .is_err()
                    {
                        break;
                    }
                    continue;
                };
                let rx = sub();
                let (ack_tx, ack_rx) = oneshot::channel();
                if writer_tx
                    .send(WriterCmd::SendAndAck(ServerMessage::Ok { id }, ack_tx))
                    .await
                    .is_err()
                {
                    break;
                }
                let _ = ack_rx.await;
                struct UiSubscriberGuard(Option<Arc<AtomicUsize>>);
                impl Drop for UiSubscriberGuard {
                    fn drop(&mut self) {
                        if let Some(c) = &self.0 {
                            c.fetch_sub(1, Ordering::AcqRel);
                        }
                    }
                }
                let _ui_sub_guard = UiSubscriberGuard((origin == Origin::Ui).then(|| {
                    hooks
                        .ui_app_event_subscribers
                        .fetch_add(1, Ordering::AcqRel);
                    Arc::clone(&hooks.ui_app_event_subscribers)
                }));
                let res =
                    stream_events(rx, reader, writer_tx.clone(), ServerMessage::AppEvent).await;
                while tasks.join_next().await.is_some() {}
                drop(writer_tx);
                let _ = writer_task.await;
                return res;
            }
            ClientBody::Shutdown => {
                let (ack_tx, ack_rx) = oneshot::channel();
                if writer_tx
                    .send(WriterCmd::SendAndAck(ServerMessage::Ok { id }, ack_tx))
                    .await
                    .is_err()
                {
                    break;
                }
                let _ = ack_rx.await;
                if let Some(hook) = &hooks.shutdown_hook {
                    hook();
                }
                if let Some(tx) = &hooks.shutdown_tx {
                    tx.send_replace(true);
                }
            }
        }
    }

    while tasks.join_next().await.is_some() {}
    drop(writer_tx);
    let _ = writer_task.await;
    Ok(())
}

async fn stream_events<R, T>(
    mut rx: broadcast::Receiver<T>,
    mut reader: R,
    writer_tx: mpsc::Sender<WriterCmd>,
    wrap: fn(T) -> ServerMessage,
) -> io::Result<()>
where
    R: AsyncRead + Unpin,
    T: Clone,
{
    let mut discard = [0u8; 256];
    loop {
        tokio::select! {
            ev = rx.recv() => match ev {
                Ok(ev) => {
                    if writer_tx.send(WriterCmd::Send(wrap(ev))).await.is_err() {
                        return Ok(());
                    }
                }
                Err(broadcast::error::RecvError::Lagged(n)) => {
                    tracing::warn!("pipe subscriber lagged, dropped {n} event(s)");
                }
                Err(broadcast::error::RecvError::Closed) => return Ok(()),
            },
            // Only used to notice the client going away; further input is ignored.
            read = reader.read(&mut discard) => match read {
                Ok(0) | Err(_) => return Ok(()),
                Ok(_) => {}
            },
        }
    }
}

/// Capacity of the client-side event / app-event buffers. Excess events when a subscriber is
/// slow or idle are dropped rather than growing memory without bound.
pub const CLIENT_EVENT_BUFFER_CAP: usize = 1024;

fn invalid_data(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

fn subscribed_connection_error() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "connection is subscribed to an event stream; use a separate connection for requests",
    )
}

fn map_api_error_to_io(error: ApiError) -> io::Error {
    let kind = match error.code {
        ErrorCode::NotFound => io::ErrorKind::NotFound,
        ErrorCode::InvalidArgument => io::ErrorKind::InvalidInput,
        ErrorCode::Unsupported => io::ErrorKind::Unsupported,
        ErrorCode::PermissionDenied => io::ErrorKind::PermissionDenied,
        ErrorCode::Internal => io::ErrorKind::Other,
    };
    io::Error::new(kind, error.message)
}

type PendingMap = Mutex<HashMap<u64, oneshot::Sender<ServerMessage>>>;

struct PendingGuard<'a> {
    id: u64,
    pending: &'a PendingMap,
    armed: bool,
}

impl Drop for PendingGuard<'_> {
    fn drop(&mut self) {
        if self.armed {
            if let Ok(mut map) = self.pending.lock() {
                map.remove(&self.id);
            }
        }
    }
}

struct ClientInner {
    server_version: String,
    writer_tx: mpsc::Sender<ClientMessage>,
    next_id: AtomicU64,
    pending: PendingMap,
    event_rx: tokio::sync::Mutex<Option<mpsc::Receiver<Event>>>,
    app_event_rx: tokio::sync::Mutex<Option<mpsc::Receiver<AppEventFrame>>>,
    dropped_events: AtomicU64,
    dropped_app_events: AtomicU64,
    read_error: Mutex<Option<String>>,
    subscribed: AtomicBool,
    reader_task: JoinHandle<()>,
    writer_task: JoinHandle<()>,
}

impl Drop for ClientInner {
    fn drop(&mut self) {
        self.reader_task.abort();
        self.writer_task.abort();
    }
}

/// Async stream of opaque [`AppEventFrame`] values from [`PipeClient::subscribe_app_events`].
pub struct AppEventStream {
    rx: mpsc::Receiver<AppEventFrame>,
    inner: Arc<ClientInner>,
}

impl AppEventStream {
    /// Receive the next app event, or `None` when the server closes the connection.
    pub async fn next(&mut self) -> io::Result<Option<AppEventFrame>> {
        match self.rx.recv().await {
            Some(frame) => Ok(Some(frame)),
            None => match self.inner.read_error.lock().unwrap().as_deref() {
                Some(msg) => Err(invalid_data(msg)),
                None => Ok(None),
            },
        }
    }

    /// Number of app events dropped because the client buffer (`CLIENT_EVENT_BUFFER_CAP`) was full.
    pub fn dropped(&self) -> u64 {
        self.inner.dropped_app_events.load(Ordering::Relaxed)
    }
}

/// Multiplexed async client for the `zerorgb-pipe` wire v2 protocol.
///
/// Cloning shares the underlying connection so multiple tasks can send concurrent `call`,
/// `query`, `execute`, and `shutdown` requests without `&mut self`.
///
/// Note: `subscribe` and `subscribe_app_events` switch the underlying server connection into
/// stream-only mode. Callers (such as `zerorgb-app`) must use one connection for requests and a
/// separate connection for the event stream.
#[derive(Clone)]
pub struct PipeClient {
    inner: Arc<ClientInner>,
}

impl PipeClient {
    /// Connect and perform the `Hello` handshake. A missing pipe (server not running) yields
    /// `ErrorKind::NotFound`.
    pub async fn connect(pipe_name: &str, client_name: &str) -> io::Result<Self> {
        #[cfg(windows)]
        let stream = windows::open(pipe_name).await?;
        #[cfg(unix)]
        let stream = unix::open(pipe_name).await?;
        Self::from_stream(stream, client_name).await
    }

    /// Run the client protocol over any duplex stream (used by tests and other transports).
    pub async fn from_stream<S>(stream: S, client_name: &str) -> io::Result<Self>
    where
        S: AsyncRead + AsyncWrite + Send + 'static,
    {
        let (r, mut w) = tokio::io::split(stream);
        let mut reader = BufReader::new(r);

        let hello = ClientMessage {
            id: 0,
            body: ClientBody::Hello {
                wire_version: WIRE_VERSION,
                client: client_name.to_owned(),
            },
        };
        let mut hello_line = serde_json::to_string(&hello).map_err(io::Error::other)?;
        hello_line.push('\n');
        w.write_all(hello_line.as_bytes()).await?;
        w.flush().await?;

        let server_version = loop {
            match read_bounded_line(&mut reader, MAX_FRAME_BYTES).await? {
                LineRead::Eof => return Err(io::ErrorKind::UnexpectedEof.into()),
                LineRead::TooLarge => {
                    return Err(invalid_data(format!(
                        "server handshake exceeded {MAX_FRAME_BYTES} bytes"
                    )));
                }
                LineRead::Line(line) => {
                    if line.trim().is_empty() {
                        continue;
                    }
                    let msg: ServerMessage = serde_json::from_str(&line)
                        .map_err(|e| invalid_data(format!("bad server message: {e}")))?;
                    match msg {
                        ServerMessage::Hello {
                            wire_version,
                            server_version,
                        } => {
                            if wire_version != WIRE_VERSION {
                                return Err(io::Error::new(
                                    io::ErrorKind::Unsupported,
                                    format!(
                                        "server wire version {wire_version} does not match {WIRE_VERSION}"
                                    ),
                                ));
                            }
                            break server_version;
                        }
                        ServerMessage::Error { error, .. } => {
                            return Err(io::Error::new(io::ErrorKind::Unsupported, error.message));
                        }
                        _ => {}
                    }
                }
            }
        };

        let (writer_tx, mut writer_rx) = mpsc::channel::<ClientMessage>(256);
        let writer_task = tokio::spawn(async move {
            while let Some(msg) = writer_rx.recv().await {
                let Ok(mut line) = serde_json::to_string(&msg) else {
                    break;
                };
                line.push('\n');
                if w.write_all(line.as_bytes()).await.is_err() {
                    break;
                }
                if w.flush().await.is_err() {
                    break;
                }
            }
        });

        let (event_tx, event_rx) = mpsc::channel(CLIENT_EVENT_BUFFER_CAP);
        let (app_event_tx, app_event_rx) = mpsc::channel(CLIENT_EVENT_BUFFER_CAP);

        let inner = Arc::new_cyclic(|weak: &std::sync::Weak<ClientInner>| {
            let weak_reader = weak.clone();
            let reader_task = tokio::spawn(async move {
                let mut err_msg: Option<String> = None;
                loop {
                    match read_bounded_line(&mut reader, MAX_FRAME_BYTES).await {
                        Ok(LineRead::Eof) => break,
                        Ok(LineRead::TooLarge) => {
                            err_msg = Some(format!(
                                "server frame exceeded maximum size of {MAX_FRAME_BYTES} bytes"
                            ));
                            break;
                        }
                        Ok(LineRead::Line(line)) => {
                            if line.trim().is_empty() {
                                continue;
                            }
                            let msg: ServerMessage = match serde_json::from_str(&line) {
                                Ok(m) => m,
                                Err(e) => {
                                    err_msg = Some(format!("bad server message: {e}"));
                                    break;
                                }
                            };
                            let Some(inner) = weak_reader.upgrade() else {
                                return;
                            };
                            match msg {
                                ServerMessage::Ok { id }
                                | ServerMessage::Response { id, .. }
                                | ServerMessage::CallResult { id, .. }
                                | ServerMessage::Error { id, .. } => {
                                    if let Some(tx) = inner.pending.lock().unwrap().remove(&id) {
                                        let _ = tx.send(msg);
                                    }
                                }
                                ServerMessage::Event(ev) => {
                                    if let Err(mpsc::error::TrySendError::Full(_)) =
                                        event_tx.try_send(ev)
                                    {
                                        let dropped =
                                            inner.dropped_events.fetch_add(1, Ordering::Relaxed)
                                                + 1;
                                        if dropped == 1 || dropped.is_power_of_two() {
                                            tracing::warn!(
                                                "pipe client event buffer full, dropped {dropped} event(s)"
                                            );
                                        }
                                    }
                                }
                                ServerMessage::AppEvent(frame) => {
                                    if let Err(mpsc::error::TrySendError::Full(_)) =
                                        app_event_tx.try_send(frame)
                                    {
                                        let dropped = inner
                                            .dropped_app_events
                                            .fetch_add(1, Ordering::Relaxed)
                                            + 1;
                                        if dropped == 1 || dropped.is_power_of_two() {
                                            tracing::warn!(
                                                "pipe client app-event buffer full, dropped {dropped} event(s)"
                                            );
                                        }
                                    }
                                }
                                ServerMessage::Hello { .. } => {}
                            }
                        }
                        Err(e) => {
                            err_msg = Some(e.to_string());
                            break;
                        }
                    }
                }
                if let Some(inner) = weak_reader.upgrade() {
                    if let Some(msg) = err_msg {
                        *inner.read_error.lock().unwrap() = Some(msg);
                    }
                    inner.pending.lock().unwrap().clear();
                }
            });

            ClientInner {
                server_version,
                writer_tx,
                next_id: AtomicU64::new(1),
                pending: Mutex::new(HashMap::new()),
                event_rx: tokio::sync::Mutex::new(Some(event_rx)),
                app_event_rx: tokio::sync::Mutex::new(Some(app_event_rx)),
                dropped_events: AtomicU64::new(0),
                dropped_app_events: AtomicU64::new(0),
                read_error: Mutex::new(None),
                subscribed: AtomicBool::new(false),
                reader_task,
                writer_task,
            }
        });

        Ok(Self { inner })
    }

    /// Server version reported in the handshake.
    pub fn server_version(&self) -> &str {
        &self.inner.server_version
    }

    pub async fn execute(&self, cmd: Command) -> io::Result<Result<(), ApiError>> {
        match self.request(ClientBody::Execute(cmd)).await? {
            ServerMessage::Ok { .. } => Ok(Ok(())),
            ServerMessage::Error { error, .. } => Ok(Err(error)),
            other => Err(invalid_data(format!("unexpected reply: {other:?}"))),
        }
    }

    pub async fn query(&self, q: Query) -> io::Result<Result<Response, ApiError>> {
        match self.request(ClientBody::Query(q)).await? {
            ServerMessage::Response { response, .. } => Ok(Ok(response)),
            ServerMessage::Error { error, .. } => Ok(Err(error)),
            other => Err(invalid_data(format!("unexpected reply: {other:?}"))),
        }
    }

    /// Invoke a daemon RPC method with JSON parameters.
    pub async fn call(
        &self,
        method: impl Into<String>,
        params: serde_json::Value,
    ) -> io::Result<Result<serde_json::Value, ApiError>> {
        let body = ClientBody::Call {
            method: method.into(),
            params,
        };
        match self.request(body).await? {
            ServerMessage::CallResult { value, .. } => Ok(Ok(value)),
            ServerMessage::Error { error, .. } => Ok(Err(error)),
            other => Err(invalid_data(format!("unexpected reply: {other:?}"))),
        }
    }

    /// Ask the server to signal its owner to shut down cleanly.
    pub async fn shutdown(&self) -> io::Result<Result<(), ApiError>> {
        match self.request(ClientBody::Shutdown).await? {
            ServerMessage::Ok { .. } => Ok(Ok(())),
            ServerMessage::Error { error, .. } => Ok(Err(error)),
            other => Err(invalid_data(format!("unexpected reply: {other:?}"))),
        }
    }

    /// Switch this connection to runtime event streaming. Then call `next_event` repeatedly.
    ///
    /// Note: once subscribed, this connection (and any clones of this client) can no longer send
    /// requests; use a separate connection for requests.
    pub async fn subscribe(&mut self) -> io::Result<()> {
        self.begin_subscribe()?;
        match self.request_raw(ClientBody::Subscribe, false).await {
            Ok(ServerMessage::Ok { .. }) => Ok(()),
            Ok(ServerMessage::Error { error, .. }) => {
                self.inner.subscribed.store(false, Ordering::SeqCst);
                Err(map_api_error_to_io(error))
            }
            Ok(other) => {
                self.inner.subscribed.store(false, Ordering::SeqCst);
                Err(invalid_data(format!("unexpected reply: {other:?}")))
            }
            Err(e) => {
                self.inner.subscribed.store(false, Ordering::SeqCst);
                Err(e)
            }
        }
    }

    /// Next streamed runtime event; `None` when the server closed the connection.
    pub async fn next_event(&mut self) -> io::Result<Option<Event>> {
        let mut guard = self.inner.event_rx.lock().await;
        let Some(rx) = guard.as_mut() else {
            return Ok(None);
        };
        match rx.recv().await {
            Some(ev) => Ok(Some(ev)),
            None => match self.inner.read_error.lock().unwrap().as_deref() {
                Some(msg) => Err(invalid_data(msg)),
                None => Ok(None),
            },
        }
    }

    /// Number of runtime events dropped because the client buffer (`CLIENT_EVENT_BUFFER_CAP`) was full.
    pub fn dropped_events(&self) -> u64 {
        self.inner.dropped_events.load(Ordering::Relaxed)
    }

    /// Switch this connection to service-level app event streaming (`{ event, data }` frames).
    ///
    /// Note: once subscribed, this connection (and any clones of this client) can no longer send
    /// requests; use a separate connection for requests.
    pub async fn subscribe_app_events(&self) -> io::Result<AppEventStream> {
        self.begin_subscribe()?;
        match self
            .request_raw(ClientBody::SubscribeAppEvents, false)
            .await
        {
            Ok(ServerMessage::Ok { .. }) => {
                let rx = self.inner.app_event_rx.lock().await.take().ok_or_else(|| {
                    io::Error::new(io::ErrorKind::AlreadyExists, "already subscribed")
                })?;
                Ok(AppEventStream {
                    rx,
                    inner: Arc::clone(&self.inner),
                })
            }
            Ok(ServerMessage::Error { error, .. }) => {
                self.inner.subscribed.store(false, Ordering::SeqCst);
                Err(map_api_error_to_io(error))
            }
            Ok(other) => {
                self.inner.subscribed.store(false, Ordering::SeqCst);
                Err(invalid_data(format!("unexpected reply: {other:?}")))
            }
            Err(e) => {
                self.inner.subscribed.store(false, Ordering::SeqCst);
                Err(e)
            }
        }
    }

    fn begin_subscribe(&self) -> io::Result<()> {
        let mut pending = self.inner.pending.lock().unwrap();
        if self.inner.subscribed.swap(true, Ordering::SeqCst) {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "connection is already subscribed",
            ));
        }
        pending.clear();
        Ok(())
    }

    async fn request(&self, body: ClientBody) -> io::Result<ServerMessage> {
        self.request_raw(body, true).await
    }

    async fn request_raw(
        &self,
        body: ClientBody,
        reject_if_subscribed: bool,
    ) -> io::Result<ServerMessage> {
        if reject_if_subscribed && self.inner.subscribed.load(Ordering::SeqCst) {
            return Err(subscribed_connection_error());
        }
        let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        {
            let mut pending = self.inner.pending.lock().unwrap();
            if reject_if_subscribed && self.inner.subscribed.load(Ordering::SeqCst) {
                return Err(subscribed_connection_error());
            }
            pending.insert(id, tx);
        }
        let mut guard = PendingGuard {
            id,
            pending: &self.inner.pending,
            armed: true,
        };

        if self
            .inner
            .writer_tx
            .send(ClientMessage { id, body })
            .await
            .is_err()
        {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "pipe writer closed",
            ));
        }

        let reply = rx.await.map_err(|_| {
            if let Some(msg) = self.inner.read_error.lock().unwrap().as_deref() {
                invalid_data(msg)
            } else if reject_if_subscribed && self.inner.subscribed.load(Ordering::SeqCst) {
                subscribed_connection_error()
            } else {
                io::Error::from(io::ErrorKind::UnexpectedEof)
            }
        });
        guard.armed = false;
        reply
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::BufReader;

    #[tokio::test]
    async fn bounded_line_reader_enforces_exact_cap_without_oom() {
        let data = b"hello\r\nworld\n";
        let mut r = BufReader::new(&data[..]);
        assert_eq!(
            read_bounded_line(&mut r, 10).await.unwrap(),
            LineRead::Line("hello".into())
        );
        assert_eq!(
            read_bounded_line(&mut r, 10).await.unwrap(),
            LineRead::Line("world".into())
        );
        assert_eq!(read_bounded_line(&mut r, 10).await.unwrap(), LineRead::Eof);

        // Exact limit fits; limit + 1 triggers TooLarge.
        let exact = b"12345\n";
        let mut r = BufReader::new(&exact[..]);
        assert_eq!(
            read_bounded_line(&mut r, 5).await.unwrap(),
            LineRead::Line("12345".into())
        );

        let over_with_nl = b"123456\n";
        let mut r = BufReader::new(&over_with_nl[..]);
        assert_eq!(
            read_bounded_line(&mut r, 5).await.unwrap(),
            LineRead::TooLarge
        );

        let over_without_nl = [b'x'; 64];
        let mut r = BufReader::with_capacity(8, &over_without_nl[..]);
        assert_eq!(
            read_bounded_line(&mut r, 16).await.unwrap(),
            LineRead::TooLarge
        );
    }
}
