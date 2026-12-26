//! The ScreenCast desktop portal with PipeWire on Wayland ([`portal`]), the
//! X server directly on X11 ([`x11`]). Both read back full frames at most [`MAX_FPS`] times a
//! second and average them into the grid; frames never leave this thread.

mod portal;
mod x11;

use futures::channel::oneshot;
use futures::future::{select, Either};
use std::future::Future;
use std::pin::pin;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use zerorgb_engine::signals::{
    region_preset_rect, ScreenGrid, SignalSource, SignalWriter, SourceSettings, GRID_ROWS,
};

const MAX_FPS: u32 = 30;
const RETRY_MIN: Duration = Duration::from_millis(250);
const RETRY_MAX: Duration = Duration::from_secs(5);
/// How long the last grid stays published while the capture is down.
const STALE_AFTER: Duration = Duration::from_secs(1);
/// How long stopping waits for the portal and PipeWire, so that they cannot keep the app open.
const STOP_PATIENCE: Duration = Duration::from_secs(2);
/// Pixel rows averaged per grid row. Large screens skip rows in between.
const ROWS_PER_CELL: usize = 8;

pub fn capture(screencast_tokens_path: Option<std::path::PathBuf>) -> Capture {
    Capture {
        screencast_tokens_path,
    }
}

pub struct Capture {
    screencast_tokens_path: Option<std::path::PathBuf>,
}

impl SignalSource for Capture {
    fn start(&self, out: SignalWriter) -> Box<dyn Send> {
        let (stop_tx, stop_rx) = oneshot::channel();
        let tokens_path = self.screencast_tokens_path.clone();
        let join = std::thread::Builder::new()
            .name("zerorgb-screen".into())
            .spawn(move || run(&out, &mut Stop(stop_rx), tokens_path))
            .map_err(|e| tracing::warn!("screen: cannot spawn capture thread: {e}"))
            .ok();
        Box::new(Guard {
            stop: Some(stop_tx),
            join,
        })
    }

    fn reset(&self, out: &SignalWriter) {
        out.set_screen(&ScreenGrid::default());
    }
}

struct Guard {
    stop: Option<oneshot::Sender<()>>,
    join: Option<JoinHandle<()>>,
}

impl Drop for Guard {
    fn drop(&mut self) {
        drop(self.stop.take());
        let Some(join) = self.join.take() else {
            return;
        };
        let end = Instant::now() + STOP_PATIENCE;
        while !join.is_finished() {
            if Instant::now() > end {
                // It only waits to say goodbye and publishes nothing any more.
                tracing::warn!("screen: the desktop does not answer, stopping without it");
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let _ = join.join();
    }
}

/// Resolves when the guard is dropped.
struct Stop(oneshot::Receiver<()>);

impl Stop {
    fn requested(&mut self) -> bool {
        !matches!(self.0.try_recv(), Ok(None))
    }

    /// Sleeps for `time`; true when the capture has to stop.
    fn wait(&mut self, time: Duration) -> bool {
        let end = Instant::now() + time;
        loop {
            if self.requested() {
                return true;
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            std::thread::sleep(left.min(Duration::from_millis(50)));
        }
    }

    /// Runs `work` to its end, or gives up on it (`None`) when the capture has to stop.
    fn or<T>(&mut self, work: impl Future<Output = T>) -> Option<T> {
        futures::executor::block_on(async {
            match select(pin!(work), &mut self.0).await {
                Either::Left((v, _)) => Some(v),
                Either::Right(_) => None,
            }
        })
    }
}

/// Why a capture ended.
#[derive(Debug, PartialEq, Eq)]
enum Ended {
    Stopped,
    /// Another monitor was chosen.
    DisplayChanged,
    /// Broken or not possible right now; worth another try.
    Lost(String),
    /// The desktop allows no capture behind the lock screen.
    Locked,
    /// The user said no. Asking again without being told to would only annoy.
    Declined(&'static str),
}

fn run(out: &SignalWriter, stop: &mut Stop, tokens_path: Option<std::path::PathBuf>) {
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
    let mut portal = portal::Portal::new(tokens_path);
    let mut retry = RETRY_MIN;
    let mut down_since: Option<Instant> = None;
    let mut warned = false;
    loop {
        let display = out.settings().display;
        let mut live = false;
        let ended = if wayland {
            portal.capture(out, stop, &mut live)
        } else {
            x11::capture(out, stop, &mut live)
        };
        if live {
            (retry, down_since, warned) = (RETRY_MIN, None, false);
        }
        match ended {
            Ended::Stopped => return,
            Ended::DisplayChanged => continue,
            Ended::Declined(why) => {
                tracing::info!("screen: {why}; not capturing until the effect or monitor changes");
                out.set_screen(&ScreenGrid::default());
                while out.settings().display == display {
                    if stop.wait(Duration::from_millis(200)) {
                        return;
                    }
                }
                continue;
            }
            Ended::Locked => tracing::debug!("screen: waiting for the screen to be unlocked"),
            Ended::Lost(why) if live => tracing::info!("screen: capture lost ({why}), reopening"),
            Ended::Lost(why) if !warned => {
                tracing::warn!("screen: cannot capture the screen: {why}");
                warned = true;
            }
            Ended::Lost(why) => tracing::debug!("screen: cannot capture the screen: {why}"),
        }
        let since = *down_since.get_or_insert_with(Instant::now);
        let stale_in = STALE_AFTER.saturating_sub(since.elapsed());
        let mut wait = retry;
        if stale_in < retry {
            if stop.wait(stale_in) {
                return;
            }
            out.set_screen(&ScreenGrid::default());
            wait -= stale_in;
        }
        if stop.wait(wait) {
            return;
        }
        retry = (retry * 2).min(RETRY_MAX);
    }
}

pub fn is_available() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
        || std::env::var_os("DISPLAY").is_some_and(|v| !v.is_empty())
}

/// Monitors by X11 output name. Wayland sessions list them through XWayland.
pub fn list_displays() -> Vec<zerorgb_api::DisplayOption> {
    x11::monitors().unwrap_or_else(|e| {
        tracing::debug!("screen: cannot list monitors: {e}");
        Vec::new()
    })
}

/// One picture with 4 bytes per pixel.
struct Frame<'a> {
    data: &'a [u8],
    width: usize,
    height: usize,
    /// Bytes per row.
    stride: usize,
    /// Red comes first (RGBx) instead of blue (BGRx).
    red_first: bool,
}

impl Frame<'_> {
    /// The grid of the region chosen in `settings`. `listed` is the monitor size the region
    /// refers to, which differs from the frame size when the desktop is scaled.
    fn reduce(&self, settings: &SourceSettings, listed: Option<(u32, u32)>) -> ScreenGrid {
        let (fw, fh) = (self.width as u32, self.height as u32);
        let rect = settings
            .region_preset
            .as_deref()
            .and_then(|p| region_preset_rect(p, fw, fh))
            .or_else(|| settings.region.map(|r| scale_region(r, listed, (fw, fh))));
        // Clamped to the frame; empty or outside = whole frame.
        let (x, y, w, h) = match rect {
            Some([x, y, w, h]) if x < fw && y < fh && w > 0 && h > 0 => {
                (x, y, w.min(fw - x), h.min(fh - y))
            }
            _ => (0, 0, fw, fh),
        };
        let (x, y, w, h) = (x as usize, y as usize, w as usize, h as usize);
        let step = (h / (GRID_ROWS * ROWS_PER_CELL)).max(1);
        let data = self.data.get(y * self.stride + x * 4..).unwrap_or(&[]);
        let mut grid = ScreenGrid::from_bgra(data, w, h / step, self.stride * step);
        if self.red_first {
            for c in &mut grid.cells {
                c.swap(0, 2);
            }
        }
        grid
    }
}

fn scale_region(r: [u32; 4], listed: Option<(u32, u32)>, frame: (u32, u32)) -> [u32; 4] {
    let Some((lw, lh)) = listed.filter(|(w, h)| *w > 0 && *h > 0) else {
        return r;
    };
    let scale = |v: u32, to: u32, from: u32| {
        u32::try_from(u64::from(v) * u64::from(to) / u64::from(from)).unwrap_or(u32::MAX)
    };
    [
        scale(r[0], frame.0, lw),
        scale(r[1], frame.1, lh),
        scale(r[2], frame.0, lw),
        scale(r[3], frame.1, lh),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Left half red, right half blue, with padding after each row.
    fn picture(w: usize, h: usize, red_first: bool) -> (Vec<u8>, usize) {
        let stride = w * 4 + 32;
        let mut data = vec![0xAA; stride * h];
        for row in data.chunks_mut(stride) {
            for (x, px) in row[..w * 4].as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let red = x < w / 2;
                *px = if red == red_first {
                    [255, 0, 0, 0]
                } else {
                    [0, 0, 255, 0]
                };
            }
        }
        (data, stride)
    }

    fn grid(red_first: bool, settings: &SourceSettings, listed: Option<(u32, u32)>) -> ScreenGrid {
        let (data, stride) = picture(1920, 1080, red_first);
        Frame {
            data: &data,
            width: 1920,
            height: 1080,
            stride,
            red_first,
        }
        .reduce(settings, listed)
    }

    #[test]
    fn both_channel_orders_give_the_same_picture() {
        for red_first in [false, true] {
            let g = grid(red_first, &SourceSettings::default(), None);
            assert_eq!(g.cells[0], [255, 0, 0]);
            assert_eq!(g.cells[g.cells.len() - 1], [0, 0, 255]);
        }
    }

    #[test]
    fn a_region_is_scaled_from_the_listed_size() {
        // The right half of a monitor that is listed at half its real size.
        let s = SourceSettings {
            region: Some([480, 0, 480, 540]),
            ..Default::default()
        };
        let g = grid(false, &s, Some((960, 540)));
        assert!(g.cells.iter().all(|c| *c == [0, 0, 255]));
        // Taken as frame pixels it is the left half.
        let g = grid(false, &s, None);
        assert!(g.cells.iter().all(|c| *c == [255, 0, 0]));
    }

    #[test]
    fn a_region_outside_the_frame_means_everything() {
        let s = SourceSettings {
            region: Some([5000, 0, 10, 10]),
            ..Default::default()
        };
        assert_eq!(
            grid(false, &s, None),
            grid(false, &SourceSettings::default(), None)
        );
    }

    #[test]
    fn a_desktop_that_hangs_does_not_block_stopping() {
        let (stop, _rx) = oneshot::channel();
        let (_keep, hang) = std::sync::mpsc::channel::<()>();
        let guard = Guard {
            stop: Some(stop),
            join: Some(std::thread::spawn(move || {
                let _ = hang.recv();
            })),
        };
        let start = Instant::now();
        drop(guard);
        assert!(start.elapsed() < STOP_PATIENCE * 2);
    }

    #[test]
    fn stop_ends_waiting_and_pending_work() {
        let (tx, rx) = oneshot::channel::<()>();
        let mut stop = Stop(rx);
        assert!(!stop.wait(Duration::from_millis(1)));
        assert_eq!(stop.or(async { 5 }), Some(5));
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            drop(tx);
        });
        assert_eq!(stop.or(std::future::pending::<()>()), None);
        assert!(stop.wait(Duration::from_secs(60)));
        t.join().unwrap();
    }
}
