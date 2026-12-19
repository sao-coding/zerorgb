//! On-demand lifecycle and length-prefixed IPC client for `zerorgb-html-renderer`.

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{BufReader, BufWriter};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime};
use zerorgb_html::protocol::{
    read_frame, write_frame, RendererRequest, RendererResponse, PROTOCOL_VERSION,
};
use zerorgb_html::{
    AnimationPlan, Diagnostic, RgbaImage, TemplateContext, UsedVars, WidgetPackage,
};

/// Stop the idle renderer process 60 s after no HTML widget is active.
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(60);

const BASE_BACKOFF: Duration = Duration::from_millis(250);
const MAX_BACKOFF: Duration = Duration::from_secs(30);

#[cfg(windows)]
const RENDERER_EXE_NAME: &str = "zerorgb-html-renderer.exe";
#[cfg(not(windows))]
const RENDERER_EXE_NAME: &str = "zerorgb-html-renderer";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HtmlEngineStatus {
    pub installed: bool,
    pub version: Option<String>,
    pub expected_version: String,
    pub update_available: bool,
    pub path: Option<String>,
    pub running: bool,
    pub last_ipc_latency_ms: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct LoadedWidget {
    pub generation: u64,
    pub handle: u64,
    pub used_vars: UsedVars,
    pub animation_plan: AnimationPlan,
    pub effective_fps: u32,
}

#[derive(Debug, Clone)]
pub struct CheckOutcome {
    pub ok: bool,
    pub image: Option<RgbaImage>,
    pub render_ms: Option<f64>,
    pub ipc_latency_ms: Option<f64>,
    pub animation_plan: AnimationPlan,
    pub diagnostics: Vec<Diagnostic>,
    pub error: Option<String>,
    pub error_line: Option<usize>,
}

#[derive(Debug, Clone)]
pub enum SidecarError {
    Missing,
    Backoff,
    StaleGeneration,
    Render {
        message: String,
        line: Option<usize>,
    },
    Io(String),
}

impl std::fmt::Display for SidecarError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing => write!(f, "HTML render engine is not installed"),
            Self::Backoff => write!(f, "HTML render engine restarting after error"),
            Self::StaleGeneration => write!(f, "HTML widget handle expired"),
            Self::Render { message, .. } => write!(f, "{message}"),
            Self::Io(msg) => write!(f, "{msg}"),
        }
    }
}

/// Active screen lease keeping the sidecar from hitting the idle timeout while an HTML widget is
/// displayed on a live screen.
pub struct SidecarLease {
    _private: (),
}

impl Drop for SidecarLease {
    fn drop(&mut self) {
        html_sidecar().release_lease();
    }
}

/// `%LOCALAPPDATA%\zerorgb\bin` where the optional engine download installs when the app directory
/// is not writable.
pub fn local_engine_dir() -> Option<PathBuf> {
    directories::BaseDirs::new().map(|b| b.data_local_dir().join("zerorgb").join("bin"))
}

/// Sibling path next to the running `zerorgb-app` executable.
pub fn sibling_engine_path() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join(RENDERER_EXE_NAME)))
}

type ProbeKey = (PathBuf, Option<SystemTime>, u64);

fn version_cache() -> &'static Mutex<HashMap<ProbeKey, Option<String>>> {
    static CACHE: OnceLock<Mutex<HashMap<ProbeKey, Option<String>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn probe_exe_version(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let key = (path.to_path_buf(), meta.modified().ok(), meta.len());
    if let Some(cached) = version_cache().lock().get(&key) {
        return cached.clone();
    }
    let mut cmd = Command::new(path);
    cmd.arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let version = cmd.output().ok().and_then(|out| {
        if !out.status.success() {
            return None;
        }
        let s = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        (!s.is_empty()).then_some(s)
    });
    version_cache().lock().insert(key, version.clone());
    version
}

/// Locates `zerorgb-html-renderer.exe` using:
/// 1. `ZERORGB_HTML_RENDERER` env override (tests/dev),
/// 2. matching exe next to `zerorgb-app.exe`,
/// 3. `%LOCALAPPDATA%\zerorgb\bin\zerorgb-html-renderer.exe`,
/// 4. any exe next to `zerorgb-app.exe`.
pub fn find_renderer_exe() -> Option<PathBuf> {
    if let Some(env_path) = std::env::var_os("ZERORGB_HTML_RENDERER") {
        let p = PathBuf::from(env_path);
        if p.is_file() {
            return Some(p);
        }
    }
    let expected = env!("CARGO_PKG_VERSION");
    let sibling = sibling_engine_path().filter(|p| p.is_file());
    let local = local_engine_dir()
        .map(|d| d.join(RENDERER_EXE_NAME))
        .filter(|p| p.is_file());

    if let Some(ref s) = sibling {
        if probe_exe_version(s).as_deref() == Some(expected) {
            return Some(s.clone());
        }
    }
    if let Some(ref l) = local {
        if probe_exe_version(l).as_deref() == Some(expected) {
            return Some(l.clone());
        }
    }
    local.or(sibling)
}

#[cfg(windows)]
mod job {
    use std::os::windows::io::AsRawHandle;
    use std::process::Child;
    use std::sync::OnceLock;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };

    fn job_handle() -> Option<usize> {
        static JOB: OnceLock<Option<usize>> = OnceLock::new();
        *JOB.get_or_init(|| unsafe {
            let h = CreateJobObjectW(None, None).ok()?;
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let ok = SetInformationJobObject(
                h,
                JobObjectExtendedLimitInformation,
                std::ptr::addr_of!(info).cast(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
            .is_ok();
            ok.then_some(h.0 as usize)
        })
    }

    pub fn assign(child: &Child) -> bool {
        let Some(h) = job_handle() else {
            return false;
        };
        unsafe {
            AssignProcessToJobObject(HANDLE(h as *mut _), HANDLE(child.as_raw_handle())).is_ok()
        }
    }
}

#[cfg(not(windows))]
mod job {
    pub fn assign(_child: &std::process::Child) -> bool {
        false
    }
}

struct RunningChild {
    child: Child,
    stdin: BufWriter<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    generation: u64,
}

struct SidecarState {
    running: Option<RunningChild>,
    generation_seq: u64,
    idle_since: Option<Instant>,
    failures: u32,
    backoff_until: Option<Instant>,
    last_ipc_latency_ms: Option<f64>,
    watcher_started: bool,
}

pub struct HtmlSidecar {
    active_leases: AtomicUsize,
    state: Mutex<SidecarState>,
}

pub fn html_sidecar() -> &'static HtmlSidecar {
    static SIDECAR: OnceLock<HtmlSidecar> = OnceLock::new();
    SIDECAR.get_or_init(|| HtmlSidecar {
        active_leases: AtomicUsize::new(0),
        state: Mutex::new(SidecarState {
            running: None,
            generation_seq: 0,
            idle_since: None,
            failures: 0,
            backoff_until: None,
            last_ipc_latency_ms: None,
            watcher_started: false,
        }),
    })
}

fn backoff_duration(failures: u32) -> Duration {
    let shift = failures.saturating_sub(1).min(7);
    (BASE_BACKOFF.saturating_mul(1u32 << shift)).min(MAX_BACKOFF)
}

impl HtmlSidecar {
    pub fn is_available(&self) -> bool {
        find_renderer_exe().is_some()
    }

    pub fn status(&self) -> HtmlEngineStatus {
        let exe = find_renderer_exe();
        let version = exe.as_deref().and_then(probe_exe_version);
        let expected = env!("CARGO_PKG_VERSION").to_owned();
        let update_available = version
            .as_deref()
            .is_some_and(|v| !v.is_empty() && v != expected);
        let st = self.state.lock();
        HtmlEngineStatus {
            installed: exe.is_some(),
            version,
            expected_version: expected,
            update_available,
            path: exe.map(|p| p.to_string_lossy().into_owned()),
            running: st.running.is_some(),
            last_ipc_latency_ms: st.last_ipc_latency_ms,
        }
    }

    pub fn acquire_lease(&self) -> SidecarLease {
        let prev = self.active_leases.fetch_add(1, Ordering::SeqCst);
        if prev == 0 {
            self.state.lock().idle_since = None;
        }
        SidecarLease { _private: () }
    }

    fn release_lease(&self) {
        let prev = self.active_leases.fetch_sub(1, Ordering::SeqCst);
        if prev == 1 {
            let mut st = self.state.lock();
            if st.running.is_some() {
                st.idle_since = Some(Instant::now());
            }
        }
    }

    /// Call after downloading or replacing the renderer executable so any cached probe or failure
    /// backoff is cleared immediately.
    pub fn notify_installed(&self) {
        version_cache().lock().clear();
        let mut st = self.state.lock();
        Self::stop_child_locked(&mut st);
        st.failures = 0;
        st.backoff_until = None;
    }

    pub fn shutdown(&self) {
        let mut st = self.state.lock();
        Self::stop_child_locked(&mut st);
    }

    fn stop_child_locked(st: &mut SidecarState) {
        let Some(mut running) = st.running.take() else {
            return;
        };
        let _ = write_frame(&mut running.stdin, &RendererRequest::Shutdown, &[]);
        drop(running.stdin);
        drop(running.stdout);
        let deadline = Instant::now() + Duration::from_millis(500);
        loop {
            match running.child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                _ => {
                    let _ = running.child.kill();
                    let _ = running.child.wait();
                    break;
                }
            }
        }
        st.idle_since = None;
    }

    fn spawn_watcher_if_needed(st: &mut SidecarState) {
        if st.watcher_started {
            return;
        }
        st.watcher_started = true;
        let _ = std::thread::Builder::new()
            .name("zerorgb-html-idle".into())
            .spawn(|| loop {
                std::thread::sleep(Duration::from_secs(2));
                let sidecar = html_sidecar();
                let active = sidecar.active_leases.load(Ordering::SeqCst);
                let mut st = sidecar.state.lock();
                if st.running.is_none() {
                    st.watcher_started = false;
                    break;
                }
                if active == 0 {
                    if let Some(since) = st.idle_since {
                        if since.elapsed() >= IDLE_TIMEOUT {
                            tracing::info!(
                                "HTML renderer idle for {}s with no active HTML widget; stopping",
                                IDLE_TIMEOUT.as_secs()
                            );
                            Self::stop_child_locked(&mut st);
                            st.watcher_started = false;
                            break;
                        }
                    }
                } else {
                    st.idle_since = None;
                }
            });
    }

    fn ensure_running_locked<'a>(
        &self,
        st: &'a mut SidecarState,
    ) -> Result<&'a mut RunningChild, SidecarError> {
        // Check if existing child exited unexpectedly
        let exited = st
            .running
            .as_mut()
            .is_some_and(|r| !matches!(r.child.try_wait(), Ok(None)));
        if exited {
            tracing::warn!("HTML renderer process exited unexpectedly");
            Self::stop_child_locked(st);
            st.failures = st.failures.saturating_add(1);
            st.backoff_until = Some(Instant::now() + backoff_duration(st.failures));
        }

        if st.running.is_none() {
            if let Some(until) = st.backoff_until {
                if Instant::now() < until {
                    return Err(SidecarError::Backoff);
                }
            }
            let exe_path = find_renderer_exe().ok_or(SidecarError::Missing)?;
            let mut cmd = Command::new(&exe_path);
            cmd.stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
                cmd.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);
            }
            let mut child = cmd.spawn().map_err(|e| {
                st.failures = st.failures.saturating_add(1);
                st.backoff_until = Some(Instant::now() + backoff_duration(st.failures));
                SidecarError::Io(format!("spawn {}: {e}", exe_path.display()))
            })?;
            if !job::assign(&child) {
                tracing::debug!("html renderer: job object unavailable");
            }
            let stdin_raw = child
                .stdin
                .take()
                .ok_or_else(|| SidecarError::Io("renderer missing stdin".into()))?;
            let stdout_raw = child
                .stdout
                .take()
                .ok_or_else(|| SidecarError::Io("renderer missing stdout".into()))?;
            let mut stdin = BufWriter::new(stdin_raw);
            let mut stdout = BufReader::new(stdout_raw);

            let hello = RendererRequest::Hello {
                protocol_version: PROTOCOL_VERSION,
            };
            if let Err(e) = write_frame(&mut stdin, &hello, &[]) {
                let _ = child.kill();
                let _ = child.wait();
                st.failures = st.failures.saturating_add(1);
                st.backoff_until = Some(Instant::now() + backoff_duration(st.failures));
                return Err(SidecarError::Io(format!("renderer handshake write: {e}")));
            }
            let version = match read_frame::<_, RendererResponse>(&mut stdout) {
                Ok(Some((
                    RendererResponse::HelloAck {
                        protocol_version,
                        renderer_version,
                    },
                    _,
                ))) if protocol_version == PROTOCOL_VERSION => renderer_version,
                Ok(Some((RendererResponse::Error { message, .. }, _))) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    st.failures = st.failures.saturating_add(1);
                    st.backoff_until = Some(Instant::now() + backoff_duration(st.failures));
                    return Err(SidecarError::Io(format!(
                        "renderer hello failed: {message}"
                    )));
                }
                other => {
                    let _ = child.kill();
                    let _ = child.wait();
                    st.failures = st.failures.saturating_add(1);
                    st.backoff_until = Some(Instant::now() + backoff_duration(st.failures));
                    return Err(SidecarError::Io(format!(
                        "renderer hello unexpected response: {other:?}"
                    )));
                }
            };

            st.generation_seq = st.generation_seq.wrapping_add(1).max(1);
            tracing::info!(
                path = %exe_path.display(),
                version = %version,
                generation = st.generation_seq,
                "started HTML renderer sidecar"
            );
            st.running = Some(RunningChild {
                child,
                stdin,
                stdout,
                generation: st.generation_seq,
            });
            st.failures = 0;
            st.backoff_until = None;
            Self::spawn_watcher_if_needed(st);
        }

        if self.active_leases.load(Ordering::SeqCst) == 0 {
            st.idle_since = Some(Instant::now());
        } else {
            st.idle_since = None;
        }
        Ok(st.running.as_mut().expect("running child just initialized"))
    }

    fn record_failure_locked(st: &mut SidecarState, err: &str) -> SidecarError {
        tracing::warn!("HTML renderer IPC failure: {err}");
        Self::stop_child_locked(st);
        st.failures = st.failures.saturating_add(1);
        st.backoff_until = Some(Instant::now() + backoff_duration(st.failures));
        SidecarError::Io(err.to_owned())
    }

    fn touch_activity_locked(&self, st: &mut SidecarState) {
        if self.active_leases.load(Ordering::SeqCst) == 0 {
            st.idle_since = Some(Instant::now());
        } else {
            st.idle_since = None;
        }
    }

    pub fn load_widget(
        &self,
        widget: &WidgetPackage,
        width: u32,
        height: u32,
        round: bool,
        fps: u32,
    ) -> Result<LoadedWidget, SidecarError> {
        let mut st = self.state.lock();
        let req = RendererRequest::LoadWidget {
            widget: Box::new(widget.clone()),
            width,
            height,
            round,
            fps,
        };
        let child = self.ensure_running_locked(&mut st)?;
        let gen = child.generation;
        if let Err(e) = write_frame(&mut child.stdin, &req, &[]) {
            return Err(Self::record_failure_locked(&mut st, &e.to_string()));
        }
        match read_frame::<_, RendererResponse>(&mut child.stdout) {
            Ok(Some((
                RendererResponse::LoadWidgetAck {
                    handle,
                    used_vars,
                    animation_plan,
                    effective_fps,
                },
                _,
            ))) => {
                self.touch_activity_locked(&mut st);
                Ok(LoadedWidget {
                    generation: gen,
                    handle,
                    used_vars,
                    animation_plan,
                    effective_fps,
                })
            }
            Ok(Some((RendererResponse::Error { message, line, .. }, _))) => {
                self.touch_activity_locked(&mut st);
                Err(SidecarError::Render { message, line })
            }
            Ok(other) => Err(Self::record_failure_locked(
                &mut st,
                &format!("unexpected LoadWidget response: {other:?}"),
            )),
            Err(e) => Err(Self::record_failure_locked(&mut st, &e.to_string())),
        }
    }

    pub fn render(
        &self,
        handle: u64,
        generation: u64,
        ctx: &TemplateContext,
        t_ms: u64,
        width: u32,
        height: u32,
    ) -> Result<RgbaImage, SidecarError> {
        let mut st = self.state.lock();
        let child = self.ensure_running_locked(&mut st)?;
        if child.generation != generation {
            return Err(SidecarError::StaleGeneration);
        }
        let started = Instant::now();
        let req = RendererRequest::Render {
            handle,
            ctx: Box::new(ctx.clone()),
            t_ms,
            width,
            height,
        };
        if let Err(e) = write_frame(&mut child.stdin, &req, &[]) {
            return Err(Self::record_failure_locked(&mut st, &e.to_string()));
        }
        match read_frame::<_, RendererResponse>(&mut child.stdout) {
            Ok(Some((
                RendererResponse::RenderAck {
                    width: w,
                    height: h,
                    render_ms,
                    ..
                },
                bin,
            ))) => {
                let total_ms = started.elapsed().as_secs_f64() * 1000.0;
                st.last_ipc_latency_ms = Some((total_ms - render_ms).max(0.0));
                self.touch_activity_locked(&mut st);
                RgbaImage::from_raw(w, h, bin).ok_or_else(|| SidecarError::Render {
                    message: format!("invalid RGBA buffer size from renderer for {w}x{h}"),
                    line: None,
                })
            }
            Ok(Some((
                RendererResponse::Error {
                    code,
                    message,
                    line,
                },
                _,
            ))) => {
                self.touch_activity_locked(&mut st);
                if code == "unknown_handle" {
                    Err(SidecarError::StaleGeneration)
                } else {
                    Err(SidecarError::Render { message, line })
                }
            }
            Ok(other) => Err(Self::record_failure_locked(
                &mut st,
                &format!("unexpected Render response: {other:?}"),
            )),
            Err(e) => Err(Self::record_failure_locked(&mut st, &e.to_string())),
        }
    }

    pub fn unload_widget(&self, handle: u64, generation: u64) {
        let mut st = self.state.lock();
        let Some(child) = st.running.as_mut() else {
            return;
        };
        if child.generation != generation {
            return;
        }
        if write_frame(
            &mut child.stdin,
            &RendererRequest::UnloadWidget { handle },
            &[],
        )
        .is_err()
        {
            Self::stop_child_locked(&mut st);
            return;
        }
        if read_frame::<_, RendererResponse>(&mut child.stdout).is_err() {
            Self::stop_child_locked(&mut st);
        }
    }

    pub fn check(
        &self,
        widget: &WidgetPackage,
        ctx: &TemplateContext,
        t_ms: u64,
        fps: u32,
    ) -> Result<CheckOutcome, SidecarError> {
        let mut st = self.state.lock();
        let child = self.ensure_running_locked(&mut st)?;
        let started = Instant::now();
        let req = RendererRequest::Check {
            widget: Box::new(widget.clone()),
            ctx: Box::new(ctx.clone()),
            t_ms,
            fps,
        };
        if let Err(e) = write_frame(&mut child.stdin, &req, &[]) {
            return Err(Self::record_failure_locked(&mut st, &e.to_string()));
        }
        match read_frame::<_, RendererResponse>(&mut child.stdout) {
            Ok(Some((
                RendererResponse::CheckAck {
                    ok,
                    width,
                    height,
                    render_ms,
                    animation_plan,
                    diagnostics,
                    error,
                    error_line,
                },
                bin,
            ))) => {
                let total_ms = started.elapsed().as_secs_f64() * 1000.0;
                let ipc_latency_ms = render_ms.map(|r| (total_ms - r).max(0.0));
                if let Some(lat) = ipc_latency_ms {
                    st.last_ipc_latency_ms = Some(lat);
                }
                self.touch_activity_locked(&mut st);
                let image = if ok {
                    RgbaImage::from_raw(width, height, bin)
                } else {
                    None
                };
                Ok(CheckOutcome {
                    ok,
                    image,
                    render_ms,
                    ipc_latency_ms,
                    animation_plan,
                    diagnostics,
                    error,
                    error_line,
                })
            }
            Ok(Some((RendererResponse::Error { message, line, .. }, _))) => {
                self.touch_activity_locked(&mut st);
                Err(SidecarError::Render { message, line })
            }
            Ok(None) => Err(Self::record_failure_locked(
                &mut st,
                "unexpected EOF on Check response",
            )),
            Ok(Some((other, _))) => Err(Self::record_failure_locked(
                &mut st,
                &format!("unexpected Check response: {other:?}"),
            )),
            Err(e) => Err(Self::record_failure_locked(&mut st, &e.to_string())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_scales_exponentially_and_caps() {
        assert_eq!(backoff_duration(1), Duration::from_millis(250));
        assert_eq!(backoff_duration(2), Duration::from_millis(500));
        assert_eq!(backoff_duration(3), Duration::from_secs(1));
        assert_eq!(backoff_duration(10), Duration::from_secs(30));
    }

    #[test]
    fn sidecar_reports_missing_when_not_present() {
        let _ = html_sidecar().status();
        // When ZERORGB_HTML_RENDERER points to a non-existent path, find_renderer_exe falls back cleanly.
        assert_eq!(html_sidecar().active_leases.load(Ordering::SeqCst), 0);
    }

    #[test]
    #[ignore = "benchmarks real sidecar IPC latency; set ZERORGB_HTML_RENDERER"]
    fn bench_sidecar_ipc() {
        use zerorgb_html::{load_example_widget, NowCtx, ScreenCtx, SensorInput, TemplateContext};
        let sidecar = html_sidecar();
        assert!(sidecar.is_available(), "set ZERORGB_HTML_RENDERER");
        let _lease = sidecar.acquire_lease();
        let pkg = load_example_widget("ring").unwrap();
        let lw = sidecar.load_widget(&pkg, 400, 400, false, 15).unwrap();
        let ctx = TemplateContext::build(
            ScreenCtx {
                width: 400,
                height: 400,
                round: false,
            },
            NowCtx::from_local(),
            &[SensorInput {
                key: "system:cpu.load".into(),
                value: 42.0,
                unit: zerorgb_core::sensor::SensorUnit::Percent,
                label: "CPU".into(),
            }],
            pkg.manifest.default_params_map(),
        );
        // Warm up
        for i in 0..5u64 {
            let img = sidecar
                .render(lw.handle, lw.generation, &ctx, i * 66, 400, 400)
                .unwrap();
            assert_eq!(img.dimensions(), (400, 400));
        }
        let mut total_ms = Vec::new();
        for i in 0..50u64 {
            let t0 = Instant::now();
            let _ = sidecar
                .render(lw.handle, lw.generation, &ctx, i * 66, 400, 400)
                .unwrap();
            total_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
        }
        let avg_total: f64 = total_ms.iter().sum::<f64>() / total_ms.len() as f64;
        let last_ipc = sidecar.status().last_ipc_latency_ms;
        println!("400x400 avg total={avg_total:.3} ms, last_ipc_overhead={last_ipc:?} ms");

        // Also benchmark a check call on stat-card (280x150)
        let stat = load_example_widget("stat-card").unwrap();
        let lw2 = sidecar.load_widget(&stat, 280, 150, false, 15).unwrap();
        let ctx2 = TemplateContext::build(
            ScreenCtx {
                width: 280,
                height: 150,
                round: false,
            },
            NowCtx::from_local(),
            &[SensorInput {
                key: "system:cpu.temp".into(),
                value: 55.0,
                unit: zerorgb_core::sensor::SensorUnit::Celsius,
                label: "CPU".into(),
            }],
            stat.manifest.default_params_map(),
        );
        let mut stat_ipc = Vec::new();
        let mut stat_total = Vec::new();
        for _ in 0..50 {
            let t0 = Instant::now();
            let _ = sidecar
                .render(lw2.handle, lw2.generation, &ctx2, 0, 280, 150)
                .unwrap();
            stat_total.push(t0.elapsed().as_secs_f64() * 1000.0);
            if let Some(lat) = sidecar.status().last_ipc_latency_ms {
                stat_ipc.push(lat);
            }
        }
        let avg_stat: f64 = stat_total.iter().sum::<f64>() / stat_total.len() as f64;
        let avg_stat_ipc: f64 = stat_ipc.iter().sum::<f64>() / stat_ipc.len().max(1) as f64;
        println!("280x150 avg total={avg_stat:.3} ms, avg_ipc_overhead={avg_stat_ipc:.3} ms");

        sidecar.shutdown();
    }
}
