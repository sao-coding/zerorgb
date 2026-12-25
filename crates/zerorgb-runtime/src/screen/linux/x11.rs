//! Capture from the X server through a shared memory segment (MIT-SHM), and the monitor list
//! (RandR).

use super::{Ended, Frame, Stop, MAX_FPS};
use memmap2::MmapMut;
use std::error::Error;
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::shm::ConnectionExt as _;
use x11rb::protocol::xproto::{ConnectionExt as _, ImageFormat, ImageOrder, Screen};
use x11rb::rust_connection::RustConnection;
use zerorgb_api::DisplayOption;
use zerorgb_engine::signals::SignalWriter;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

/// How often the monitor layout is checked while capturing.
const LAYOUT_CHECK: Duration = Duration::from_secs(2);

pub fn monitors() -> Result<Vec<DisplayOption>> {
    let (conn, screen) = x11rb::connect(None)?;
    query_monitors(&conn, conn.setup().roots[screen].root)
}

fn query_monitors(conn: &RustConnection, root: u32) -> Result<Vec<DisplayOption>> {
    let mut list = Vec::new();
    for m in conn.randr_get_monitors(root, true)?.reply()?.monitors {
        let id = String::from_utf8_lossy(&conn.get_atom_name(m.name)?.reply()?.name).into_owned();
        list.push(DisplayOption {
            name: format!("{id} ({}\u{d7}{})", m.width, m.height),
            id,
            width: u32::from(m.width),
            height: u32::from(m.height),
            primary: m.primary,
            x: i32::from(m.x),
            y: i32::from(m.y),
        });
    }
    // Without a primary monitor in the X server's settings, take the one at the origin.
    if !list.iter().any(|d| d.primary) {
        if let Some(d) = list.iter_mut().min_by_key(|d| (d.x, d.y)) {
            d.primary = true;
        }
    }
    list.sort_by(|a, b| b.primary.cmp(&a.primary).then(a.id.cmp(&b.id)));
    Ok(list)
}

/// The chosen monitor, else the primary one.
fn pick(list: Vec<DisplayOption>, display: Option<&str>) -> Option<DisplayOption> {
    let i = display
        .and_then(|id| list.iter().position(|d| d.id == id))
        .or_else(|| list.iter().position(|d| d.primary))?;
    list.into_iter().nth(i)
}

pub fn capture(out: &SignalWriter, stop: &mut Stop, live: &mut bool) -> Ended {
    run(out, stop, live).unwrap_or_else(|e| Ended::Lost(e.to_string()))
}

fn run(out: &SignalWriter, stop: &mut Stop, live: &mut bool) -> Result<Ended> {
    let (conn, screen) = x11rb::connect(None)?;
    let screen = &conn.setup().roots[screen];
    check_format(&conn, screen)?;
    let display = out.settings().display;
    let monitor =
        pick(query_monitors(&conn, screen.root)?, display.as_deref()).ok_or("no monitor")?;
    let (w, h) = (monitor.width as usize, monitor.height as usize);

    conn.shm_query_version()?.reply()?;
    let segment = conn.generate_id()?;
    let size = u32::try_from(w * h * 4)?;
    let fd = conn
        .shm_create_segment(segment, size, false)?
        .reply()?
        .shm_fd;
    // SAFETY: the segment is private to this connection. The X server writes to it only while it
    // answers a request below, and the pixels are only read after its reply.
    let pixels = unsafe { MmapMut::map_mut(&fd)? };
    if pixels.len() < w * h * 4 {
        return Err("shared memory segment too small".into());
    }

    tracing::info!("screen: capturing {}", monitor.name);
    let mut layout_checked = Instant::now();
    loop {
        let started = Instant::now();
        let settings = out.settings();
        if settings.display != display {
            return Ok(Ended::DisplayChanged);
        }
        if layout_checked.elapsed() >= LAYOUT_CHECK {
            layout_checked = started;
            let now = pick(query_monitors(&conn, screen.root)?, display.as_deref());
            if now.as_ref() != Some(&monitor) {
                return Ok(Ended::Lost("monitor layout changed".into()));
            }
        }
        conn.shm_get_image(
            screen.root,
            i16::try_from(monitor.x)?,
            i16::try_from(monitor.y)?,
            u16::try_from(w)?,
            u16::try_from(h)?,
            !0,
            ImageFormat::Z_PIXMAP.into(),
            segment,
            0,
        )?
        .reply()?;
        let frame = Frame {
            data: &pixels,
            width: w,
            height: h,
            stride: w * 4,
            red_first: false,
        };
        out.set_screen(&frame.reduce(&settings, None));
        *live = true;
        if stop.wait((Duration::from_secs(1) / MAX_FPS).saturating_sub(started.elapsed())) {
            return Ok(Ended::Stopped);
        }
    }
}

/// Only the usual 8 bits per channel BGRx layout is supported.
fn check_format(conn: &RustConnection, screen: &Screen) -> Result<()> {
    let setup = conn.setup();
    let bits = setup
        .pixmap_formats
        .iter()
        .find(|f| f.depth == screen.root_depth)
        .map(|f| f.bits_per_pixel);
    let red = screen
        .allowed_depths
        .iter()
        .flat_map(|d| &d.visuals)
        .find(|v| v.visual_id == screen.root_visual)
        .map(|v| v.red_mask);
    if bits == Some(32)
        && red == Some(0x00ff_0000)
        && setup.image_byte_order == ImageOrder::LSB_FIRST
    {
        Ok(())
    } else {
        Err(format!("unsupported screen format (depth {})", screen.root_depth).into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_monitor_falls_back_to_the_primary_one() {
        let m = |id: &str, primary| DisplayOption {
            id: id.into(),
            name: id.into(),
            width: 1,
            height: 1,
            primary,
            x: 0,
            y: 0,
        };
        let list = || vec![m("HDMI-1", false), m("DP-1", true)];
        assert_eq!(pick(list(), Some("HDMI-1")).unwrap().id, "HDMI-1");
        assert_eq!(pick(list(), Some("gone")).unwrap().id, "DP-1");
        assert_eq!(pick(list(), None).unwrap().id, "DP-1");
        assert_eq!(pick(Vec::new(), None), None);
    }
}
