//! royuan-capture-decode: decode / diff Royuan keyboard feature reports from USBPcap captures.
//! Read-only: opens capture files, never touches a device. See `docs/hardware/royuan-keyboard.md`.

use anyhow::Result;
use clap::Parser;
use royuan_capture_decode::{frames, read_capture, render_decode, render_diff, Filter};
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    version,
    about = "Decode the HID SET_REPORT traffic of a Royuan keyboard (VID 0x3151, interface 2) \
             from a USBPcap .pcapng, or diff two captures."
)]
struct Args {
    /// Capture to decode.
    capture: Option<PathBuf>,
    /// Compare two captures: which payload byte offsets differ.
    #[arg(long, num_args = 2, value_names = ["A", "B"], conflicts_with = "capture")]
    diff: Option<Vec<PathBuf>>,
    /// USB vendor id (hex) of the keyboard.
    #[arg(long, default_value = "3151", value_parser = parse_hex)]
    vid: u16,
    /// HID interface number (wIndex of the SET_REPORT).
    #[arg(long, default_value_t = 2)]
    interface: u16,
    /// Do not filter by vendor id.
    #[arg(long)]
    any_vendor: bool,
    /// Drop transfers of devices whose descriptor is not in the capture.
    #[arg(long)]
    known_only: bool,
}

fn parse_hex(s: &str) -> Result<u16, String> {
    u16::from_str_radix(s.trim_start_matches("0x"), 16).map_err(|e| e.to_string())
}

fn main() -> Result<()> {
    let args = Args::parse();
    let filter = Filter {
        vid: args.vid,
        interface: args.interface,
        include_unknown_device: !args.known_only,
        any_vendor: args.any_vendor,
    };
    let load = |p: &PathBuf| -> Result<Vec<_>> {
        let cap = read_capture(p)?;
        if cap.incomplete > 0 {
            eprintln!(
                "{}: {} control transfer(s) without a data stage ignored",
                p.display(),
                cap.incomplete
            );
        }
        Ok(frames(&cap, &filter))
    };
    if let Some(d) = &args.diff {
        let (a, b) = (load(&d[0])?, load(&d[1])?);
        print!("{}", render_diff(&a, &b));
    } else if let Some(c) = &args.capture {
        print!("{}", render_decode(&load(c)?));
    } else {
        anyhow::bail!("give a capture file or --diff A B (see --help)");
    }
    Ok(())
}
