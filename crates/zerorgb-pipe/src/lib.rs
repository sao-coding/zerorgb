//! Local transport for `zerorgb_api::wire` (newline-delimited JSON): a named pipe on Windows, a
//! Unix domain socket elsewhere.
//!
//! Server ACL:
//! - On Windows, grants access to `SYSTEM`, `Administrators`, the current process user, and the
//!   interactive user SID (`IU`) so an unelevated interactive CLI can talk to an elevated daemon.
//! - On Unix, defaults to current UID only (`0o700` dir / `0o600` socket), or group access
//!   (`0o750` dir / `0o660` socket) when `allow_group` is set.
//!
//! The protocol logic is generic over any `AsyncRead + AsyncWrite` stream; only creating /
//! opening the endpoint is platform-specific.

use std::io;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader, Lines};
use tokio::sync::broadcast;
use zerorgb_api::wire::{ClientBody, ClientMessage, ServerMessage, WIRE_VERSION};
use zerorgb_api::{ApiError, Command, ControlPlane, ErrorCode, Event, Origin, Query, Response};

/// Client name the CLI sends in `Hello`; such connections get `Origin::Cli`.
pub const CLI_CLIENT_NAME: &str = "zerorgb-cli";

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
        Ok(Self { inner })
    }

    /// Accept connections forever. Abort the task to stop.
    pub async fn serve(self, cp: Arc<dyn ControlPlane>) -> io::Result<()> {
        #[cfg(windows)]
        {
            self.inner.serve(cp).await
        }
        #[cfg(unix)]
        {
            self.inner.serve(cp).await
        }
    }
}

/// Serve forever on `pipe_name` (g.g. `zerorgb_api::wire::PIPE_NAME`). Abort the task to stop.
///
/// Fails immediately if another server already owns `pipe_name` (first-instance check).
pub async fn serve(cp: Arc<dyn ControlPlane>, pipe_name: &str) -> io::Result<()> {
    PipeServer::bind(pipe_name).await?.serve(cp).await
}

#[cfg(unix)]
mod unix {
    use super::{handle_connection, io, Arc, ControlPlane, PipeOptions};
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
        pub(super) async fn serve(self, cp: Arc<dyn ControlPlane>) -> io::Result<()> {
            tracing::info!("listening on {}", self.path.display());
            loop {
                match self.listener.accept().await {
                    Ok((client, _)) => {
                        if !self.allow_group
                            && client.peer_cred().map(|c| c.uid()).ok() != Some(self.own_uid)
                        {
                            tracing::warn!("refused a socket client of another user");
                            continue;
                        }
                        let cp = Arc::clone(&cp);
                        tokio::spawn(async move {
                            if let Err(e) = handle_connection(cp, client).await {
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
    use super::{handle_connection, io, Arc, ControlPlane};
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
        // Protected DACL granting full control to SYSTEM, Administrators, and current process
        // user (if distinct), plus read/write to Interactive Users (IU, S-1-5-4) so unelevated
        // interactive clients can connect to an elevated daemon.
        let mut sddl = String::from("D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;IU)");
        if let Some(sid) = current_user_sid_string() {
            if sid != "S-1-5-18" && sid != "S-1-5-32-544" {
                let _ = write!(sddl, "(A;;GA;;;{sid})");
            }
        }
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
        pub(super) async fn serve(self, cp: Arc<dyn ControlPlane>) -> io::Result<()> {
            let mut server = self.first;
            tracing::info!("listening on {}", self.pipe_name);
            loop {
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
                tokio::spawn(async move {
                    if let Err(e) = handle_connection(cp, client).await {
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
        use windows_sys::Win32::Security::DACL_SECURITY_INFORMATION;

        #[test]
        fn pipe_security_descriptor_includes_system_admins_and_interactive_user() {
            let sec = PipeSecurity::new().unwrap();
            let mut sddl_ptr: *mut u16 = std::ptr::null_mut();
            let mut sddl_len = 0u32;
            let ok = unsafe {
                ConvertSecurityDescriptorToStringSecurityDescriptorW(
                    sec.sa.lpSecurityDescriptor,
                    SDDL_REVISION_1,
                    DACL_SECURITY_INFORMATION,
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
                sddl.contains("(A;;GRGW;;;IU)")
                    || sddl.contains("(A;;0x12019f;;;IU)")
                    || sddl.contains(";IU)"),
                "missing Interactive User ACE: {sddl}"
            );
        }
    }
}

async fn write_msg<W: AsyncWrite + Unpin>(w: &mut W, msg: &ServerMessage) -> io::Result<()> {
    let mut line = serde_json::to_string(msg).map_err(io::Error::other)?;
    line.push('\n');
    w.write_all(line.as_bytes()).await?;
    w.flush().await
}

/// Serve one client connection: request/response until `Subscribe`, then event streaming.
pub async fn handle_connection<S>(cp: Arc<dyn ControlPlane>, stream: S) -> io::Result<()>
where
    S: AsyncRead + AsyncWrite + Send + 'static,
{
    let (r, mut w) = tokio::io::split(stream);
    let mut lines = BufReader::new(r).lines();
    let mut origin = Origin::Api;
    while let Some(line) = lines.next_line().await? {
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
                write_msg(&mut w, &ServerMessage::Error { id, error }).await?;
                continue;
            }
        };
        let id = msg.id;
        let reply = match msg.body {
            ClientBody::Hello {
                wire_version,
                client,
            } => {
                if client == CLI_CLIENT_NAME {
                    origin = Origin::Cli;
                }
                if wire_version == WIRE_VERSION {
                    ServerMessage::Hello {
                        wire_version: WIRE_VERSION,
                        server_version: env!("CARGO_PKG_VERSION").to_owned(),
                    }
                } else {
                    let msg = format!(
                        "wire version {wire_version} not supported (server speaks {WIRE_VERSION})"
                    );
                    ServerMessage::Error {
                        id,
                        error: ApiError::new(ErrorCode::Unsupported, msg),
                    }
                }
            }
            ClientBody::Execute(cmd) => match cp.execute(cmd, origin) {
                Ok(()) => ServerMessage::Ok { id },
                Err(error) => ServerMessage::Error { id, error },
            },
            ClientBody::Query(q) => match cp.query(q) {
                Ok(response) => ServerMessage::Response { id, response },
                Err(error) => ServerMessage::Error { id, error },
            },
            ClientBody::Subscribe => {
                // Subscribe before acknowledging so no event in between is lost.
                let rx = cp.subscribe();
                write_msg(&mut w, &ServerMessage::Ok { id }).await?;
                return stream_events(rx, lines, w).await;
            }
        };
        write_msg(&mut w, &reply).await?;
    }
    Ok(())
}

async fn stream_events<R, W>(
    mut rx: broadcast::Receiver<Event>,
    mut lines: Lines<R>,
    mut w: W,
) -> io::Result<()>
where
    R: tokio::io::AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    loop {
        tokio::select! {
            ev = rx.recv() => match ev {
                Ok(ev) => write_msg(&mut w, &ServerMessage::Event(ev)).await?,
                Err(broadcast::error::RecvError::Lagged(n)) => {
                    tracing::warn!("pipe subscriber lagged, dropped {n} event(s)");
                }
                Err(broadcast::error::RecvError::Closed) => return Ok(()),
            },
            // Only used to notice the client going away; further input is ignored.
            line = lines.next_line() => match line {
                Ok(Some(_)) => {}
                Ok(None) | Err(_) => return Ok(()),
            },
        }
    }
}

type BoxRead = Box<dyn AsyncRead + Unpin + Send>;
type BoxWrite = Box<dyn AsyncWrite + Unpin + Send>;

pub struct PipeClient {
    reader: Lines<BufReader<BoxRead>>,
    writer: BoxWrite,
    next_id: u64,
    server_version: String,
}

fn invalid_data(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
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
        let (r, w) = tokio::io::split(stream);
        let mut client = Self {
            reader: BufReader::new(Box::new(r) as BoxRead).lines(),
            writer: Box::new(w),
            next_id: 1,
            server_version: String::new(),
        };
        client
            .send(ClientMessage {
                id: 0,
                body: ClientBody::Hello {
                    wire_version: WIRE_VERSION,
                    client: client_name.to_owned(),
                },
            })
            .await?;
        loop {
            match client.read_msg().await? {
                Some(ServerMessage::Hello { server_version, .. }) => {
                    client.server_version = server_version;
                    return Ok(client);
                }
                Some(ServerMessage::Error { error, .. }) => {
                    return Err(io::Error::new(io::ErrorKind::Unsupported, error.message));
                }
                Some(_) => {}
                None => return Err(io::ErrorKind::UnexpectedEof.into()),
            }
        }
    }

    /// Server version reported in the handshake.
    pub fn server_version(&self) -> &str {
        &self.server_version
    }

    pub async fn execute(&mut self, cmd: Command) -> io::Result<Result<(), ApiError>> {
        match self.request(ClientBody::Execute(cmd)).await? {
            ServerMessage::Ok { .. } => Ok(Ok(())),
            ServerMessage::Error { error, .. } => Ok(Err(error)),
            other => Err(invalid_data(format!("unexpected reply: {other:?}"))),
        }
    }

    pub async fn query(&mut self, q: Query) -> io::Result<Result<Response, ApiError>> {
        match self.request(ClientBody::Query(q)).await? {
            ServerMessage::Response { response, .. } => Ok(Ok(response)),
            ServerMessage::Error { error, .. } => Ok(Err(error)),
            other => Err(invalid_data(format!("unexpected reply: {other:?}"))),
        }
    }

    /// Switch this connection to event streaming. Then call `next_event` repeatedly.
    pub async fn subscribe(&mut self) -> io::Result<()> {
        match self.request(ClientBody::Subscribe).await? {
            ServerMessage::Ok { .. } => Ok(()),
            ServerMessage::Error { error, .. } => Err(io::Error::other(error.message)),
            other => Err(invalid_data(format!("unexpected reply: {other:?}"))),
        }
    }

    /// Next streamed event; `None` when the server closed the connection.
    pub async fn next_event(&mut self) -> io::Result<Option<Event>> {
        loop {
            match self.read_msg().await? {
                Some(ServerMessage::Event(ev)) => return Ok(Some(ev)),
                Some(_) => {}
                None => return Ok(None),
            }
        }
    }

    async fn request(&mut self, body: ClientBody) -> io::Result<ServerMessage> {
        let id = self.next_id;
        self.next_id += 1;
        self.send(ClientMessage { id, body }).await?;
        loop {
            let msg = self.read_msg().await?.ok_or(io::ErrorKind::UnexpectedEof)?;
            let reply_id = match &msg {
                ServerMessage::Ok { id }
                | ServerMessage::Response { id, .. }
                | ServerMessage::Error { id, .. } => *id,
                // Events / stray hellos are not replies.
                _ => continue,
            };
            if reply_id == id {
                return Ok(msg);
            }
        }
    }

    async fn send(&mut self, msg: ClientMessage) -> io::Result<()> {
        let mut line = serde_json::to_string(&msg).map_err(io::Error::other)?;
        line.push('\n');
        self.writer.write_all(line.as_bytes()).await?;
        self.writer.flush().await
    }

    async fn read_msg(&mut self) -> io::Result<Option<ServerMessage>> {
        loop {
            let Some(line) = self.reader.next_line().await? else {
                return Ok(None);
            };
            if line.trim().is_empty() {
                continue;
            }
            return serde_json::from_str(&line)
                .map(Some)
                .map_err(|e| invalid_data(format!("bad server message: {e}")));
        }
    }
}
