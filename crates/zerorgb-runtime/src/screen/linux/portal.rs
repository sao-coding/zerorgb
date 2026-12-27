//! Capture through the ScreenCast desktop portal: the desktop asks the user which monitor to
//! share and hands out a PipeWire stream of it.
//!
//! The portal returns a restore token with every permission, which starts the next capture
//! without the question. There is one token per monitor choice of the effect, so choosing
//! another monitor in the app brings the question up again.

use super::{Ended, Frame, Stop, MAX_FPS};
use ashpd::desktop::screencast::{CursorMode, Screencast, SelectSourcesOptions, SourceType};
use ashpd::desktop::{PersistMode, ResponseError, Session};
use ashpd::zbus;
use futures::{FutureExt, StreamExt};
use gst::prelude::*;
use gst_video::{VideoFormat, VideoFrameRef, VideoInfo};
use gstreamer as gst;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;
use std::collections::BTreeMap;
use std::os::fd::{AsRawFd, OwnedFd};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use zerorgb_engine::signals::SignalWriter;

/// How often settings and the stop signal are checked while no frames arrive.
const TICK: gst::ClockTime = gst::ClockTime::from_mseconds(100);
/// Portal failures with a stored permission before giving up, so that a desktop that rejects the
/// token cannot ask again and again.
const MAX_FAILURES: u8 = 3;

const CLOSED: &str = "closed by the desktop";

#[derive(Default)]
pub struct Portal {
    failures: u8,
    lock_screen: LockScreen,
    tokens_path: Option<PathBuf>,
}

impl Portal {
    pub fn new(tokens_path: Option<PathBuf>) -> Self {
        Self {
            failures: 0,
            lock_screen: LockScreen::default(),
            tokens_path,
        }
    }
}

struct Granted {
    portal: Screencast,
    session: Session<Screencast>,
    node: u32,
    fd: OwnedFd,
}

impl Portal {
    pub fn capture(&mut self, out: &SignalWriter, stop: &mut Stop, live: &mut bool) -> Ended {
        // Desktops end screen sharing when the screen is locked. Wait for the user to come back.
        match stop.or(self.lock_screen.active()) {
            None => return Ended::Stopped,
            Some(true) => return Ended::Locked,
            Some(false) => {}
        }
        let display = out.settings().display;
        let monitors = super::list_displays();
        let granted = match self.open(display.as_deref().unwrap_or_default(), stop) {
            Ok(g) => g,
            Err(ended) => return ended,
        };
        let listed = match &display {
            Some(id) => monitors.iter().find(|d| d.id == *id),
            None => monitors.iter().find(|d| d.primary),
        }
        .map(|d| (d.width, d.height));

        let session = &granted.session;
        let ended = match stop.or(session.receive_closed()) {
            None => Ended::Stopped,
            Some(Err(e)) => Ended::Lost(e.to_string()),
            Some(Ok(closed)) => {
                let mut closed = Box::pin(closed);
                let mut is_closed = move || closed.next().now_or_never().is_some();
                let ended = stream(
                    &granted.fd,
                    granted.node,
                    listed,
                    out,
                    stop,
                    live,
                    &mut is_closed,
                )
                .unwrap_or_else(|e| Ended::Lost(e.to_string()));
                match ended {
                    Ended::Lost(why) => self.why_lost(why, &mut is_closed, stop, &monitors),
                    other => other,
                }
            }
        };
        let _ = futures::executor::block_on(session.close());
        drop(granted.portal);
        ended
    }

    /// Asks for permission, or reuses the one stored for `key`.
    fn open(&mut self, key: &str, stop: &mut Stop) -> Result<Granted, Ended> {
        let mut tokens = Tokens::load(self.tokens_path.as_deref());
        let token = tokens.map.get(key).cloned();
        let failed = |e: ashpd::Error| Ended::Lost(e.to_string());

        let (portal, session) = stop
            .or(async {
                let portal = Screencast::new().await?;
                let session = portal.create_session(Default::default()).await?;
                let options = SelectSourcesOptions::default()
                    .set_sources(ashpd::enumflags2::BitFlags::from(SourceType::Monitor))
                    .set_multiple(false)
                    .set_cursor_mode(CursorMode::Hidden)
                    .set_persist_mode(PersistMode::ExplicitlyRevoked)
                    .set_restore_token(token.as_deref());
                portal.select_sources(&session, options).await?.response()?;
                Ok((portal, session))
            })
            .ok_or(Ended::Stopped)?
            .map_err(failed)?;
        if token.is_none() {
            tracing::info!("screen: asking the desktop for permission to capture the screen");
        }
        let started = stop.or(async {
            portal
                .start(&session, None, Default::default())
                .await?
                .response()
        });
        let ended = match started {
            // Closing the session also closes the desktop's dialog.
            None => Ended::Stopped,
            Some(Ok(streams)) => {
                self.failures = 0;
                tokens.set(key, streams.restore_token());
                match streams.streams().first() {
                    None => Ended::Lost("the desktop returned no stream".into()),
                    Some(s) => {
                        let node = s.pipe_wire_node_id();
                        let opened =
                            stop.or(portal.open_pipe_wire_remote(&session, Default::default()));
                        match opened {
                            None => Ended::Stopped,
                            Some(Err(e)) => failed(e),
                            Some(Ok(fd)) => {
                                return Ok(Granted {
                                    portal,
                                    session,
                                    node,
                                    fd,
                                })
                            }
                        }
                    }
                }
            }
            Some(Err(ashpd::Error::Response(ResponseError::Cancelled))) => {
                Ended::Declined("screen sharing was declined")
            }
            Some(Err(e @ ashpd::Error::Response(ResponseError::Other))) => {
                self.failures += 1;
                if token.is_none() || self.failures >= MAX_FAILURES {
                    self.failures = 0;
                    Ended::Declined("the desktop refused screen sharing")
                } else {
                    failed(e)
                }
            }
            Some(Err(e)) => failed(e),
        };
        let _ = futures::executor::block_on(session.close());
        Err(ended)
    }

    /// Tells a user who pressed "stop sharing" from a locked screen, an unplugged monitor or a
    /// PipeWire failure.
    fn why_lost(
        &mut self,
        why: String,
        is_closed: &mut impl FnMut() -> bool,
        stop: &mut Stop,
        monitors: &[zerorgb_api::DisplayOption],
    ) -> Ended {
        let mut closed = why == CLOSED;
        // The signals of these events arrive in no fixed order.
        for _ in 0..8 {
            closed |= is_closed();
            match stop.or(self.lock_screen.active()) {
                None => return Ended::Stopped,
                Some(true) => return Ended::Locked,
                Some(false) => {}
            }
            if super::list_displays() != monitors {
                return Ended::Lost("monitor layout changed".into());
            }
            if stop.wait(Duration::from_millis(250)) {
                return Ended::Stopped;
            }
        }
        if closed {
            Ended::Declined("screen sharing was stopped")
        } else {
            Ended::Lost(why)
        }
    }
}

/// Asks whether the screen is locked or behind the lock screen's curtain.
#[derive(Default)]
struct LockScreen {
    system: Option<zbus::Connection>,
    session: Option<zbus::Connection>,
}

impl LockScreen {
    async fn active(&mut self) -> bool {
        if self.system.is_none() {
            self.system = zbus::Connection::system().await.ok();
        }
        if self.session.is_none() {
            self.session = zbus::Connection::session().await.ok();
        }
        let hint = async {
            let name = "org.freedesktop.login1";
            let path = "/org/freedesktop/login1/session/auto";
            let interface = "org.freedesktop.login1.Session";
            zbus::Proxy::new(self.system.as_ref()?, name, path, interface)
                .await
                .ok()?
                .get_property("LockedHint")
                .await
                .ok()
        };
        let screensaver = async |name: &str, path: &str| -> Option<bool> {
            zbus::Proxy::new(self.session.as_ref()?, name, path, name)
                .await
                .ok()?
                .call("GetActive", &())
                .await
                .ok()
        };
        let (hint, gnome, other) = futures::join!(
            hint,
            screensaver("org.gnome.ScreenSaver", "/org/gnome/ScreenSaver"),
            screensaver(
                "org.freedesktop.ScreenSaver",
                "/org/freedesktop/ScreenSaver"
            ),
        );
        [hint, gnome, other].into_iter().any(|r| r.unwrap_or(false))
    }
}

/// Restore tokens by monitor choice (empty = default), in `screencast.json`.
struct Tokens {
    path: PathBuf,
    map: BTreeMap<String, String>,
}

impl Tokens {
    fn path(configured: Option<&std::path::Path>) -> PathBuf {
        configured.map_or_else(
            || zerorgb_core::AppPaths::default_for_user().screencast_tokens_file(),
            std::path::Path::to_path_buf,
        )
    }

    fn load(configured: Option<&std::path::Path>) -> Self {
        let path = Self::path(configured);
        let map = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Self { path, map }
    }

    /// A token works once; every start returns the next one.
    fn set(&mut self, key: &str, token: Option<&str>) {
        match token {
            Some(t) => self.map.insert(key.to_owned(), t.to_owned()),
            None => self.map.remove(key),
        };
        if let Err(e) = self.save() {
            tracing::warn!("screen: cannot store the screen sharing permission: {e}");
        }
    }

    fn save(&self) -> std::io::Result<()> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&self.path, serde_json::to_vec_pretty(&self.map)?)
    }
}

/// Stops the stream when dropped.
struct Pipeline(gst::Pipeline);

impl Drop for Pipeline {
    fn drop(&mut self) {
        let _ = self.0.set_state(gst::State::Null);
    }
}

/// 8 bits per channel RGB. Desktops that can limit their frame rate get the first choice.
fn caps() -> gst::Caps {
    let format = || {
        gst::Structure::builder("video/x-raw")
            .field("format", gst::List::new(["BGRx", "BGRA", "RGBx", "RGBA"]))
    };
    gst::Caps::builder_full()
        .structure(
            format()
                .field("max-framerate", gst::Fraction::new(MAX_FPS as i32, 1))
                .build(),
        )
        .structure(format().build())
        .build()
}

fn stream(
    fd: &OwnedFd,
    node: u32,
    listed: Option<(u32, u32)>,
    out: &SignalWriter,
    stop: &mut Stop,
    live: &mut bool,
    is_closed: &mut impl FnMut() -> bool,
) -> Result<Ended, Box<dyn std::error::Error>> {
    gst::init()?;
    let source = gst::ElementFactory::make("pipewiresrc")
        .property("fd", fd.as_raw_fd())
        .property("path", node.to_string())
        .build()
        .map_err(|e| format!("{e} (is the PipeWire plugin of GStreamer installed?)"))?;
    // Keeps only the newest frame.
    let sink = gst_app::AppSink::builder()
        .caps(&caps())
        .max_buffers(1)
        .drop(true)
        .sync(false)
        .build();
    let pipeline = Pipeline(gst::Pipeline::new());
    pipeline.0.add_many([&source, sink.upcast_ref()])?;
    source.link(&sink)?;
    let source_pad = source.static_pad("src").ok_or("no source pad")?;
    let bus = pipeline.0.bus().ok_or("no message bus")?;
    pipeline.0.set_state(gst::State::Playing)?;

    let display = out.settings().display;
    loop {
        let sample = sink.try_pull_sample(TICK);
        let started = Instant::now();
        if stop.requested() {
            return Ok(Ended::Stopped);
        }
        let settings = out.settings();
        if settings.display != display {
            return Ok(Ended::DisplayChanged);
        }
        while let Some(message) = bus.pop() {
            match message.view() {
                gst::MessageView::Error(e) => return Ok(Ended::Lost(e.error().to_string())),
                gst::MessageView::Eos(_) => return Ok(Ended::Lost("stream ended".into())),
                _ => {}
            }
        }
        // GNOME 42 takes the stream away without the closed signal. pipewiresrc reports no error
        // then, its thread just pauses.
        let ended = *live && source_pad.task_state() == gst::TaskState::Paused;
        if ended || is_closed() {
            return Ok(Ended::Lost(CLOSED.into()));
        }
        let Some(sample) = sample else { continue };
        let info = VideoInfo::from_caps(sample.caps().ok_or("frame without a format")?)?;
        let buffer = sample.buffer().ok_or("empty frame")?;
        // Desktops also send buffers without a picture, for example for the mouse pointer.
        if buffer.size() == 0 || buffer.flags().contains(gst::BufferFlags::CORRUPTED) {
            continue;
        }
        let frame = VideoFrameRef::from_buffer_ref_readable(buffer, &info)?;
        if !*live {
            tracing::info!(
                "screen: capturing {}x{} through the desktop portal",
                info.width(),
                info.height()
            );
        }
        let frame = Frame {
            data: frame.plane_data(0)?,
            width: info.width() as usize,
            height: info.height() as usize,
            stride: usize::try_from(frame.plane_stride()[0])?,
            red_first: matches!(info.format(), VideoFormat::Rgbx | VideoFormat::Rgba),
        };
        out.set_screen(&frame.reduce(&settings, listed));
        *live = true;
        if stop.wait((Duration::from_secs(1) / MAX_FPS).saturating_sub(started.elapsed())) {
            return Ok(Ended::Stopped);
        }
    }
}
