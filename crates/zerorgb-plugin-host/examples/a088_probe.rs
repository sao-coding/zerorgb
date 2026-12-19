//! Experiment tool for the Lian Li 8.8" Universal Screen (USB 1cbe:a088): how often does the
//! panel take a full-frame transparent PNG overlay (command 0x66) over a JPEG or an H.264
//! background? Not product code. The panel is exclusive, so stop zerorgb first.
//!
//! ```text
//! a088_probe --rate 10 --secs 20 --pngs <dir with ov-*.png> --jpeg bg.jpg
//! a088_probe --rate 10 --secs 20 --pngs <dir> --h264 bg.h264 --fps 30
//! ```
//!
//! Protocol facts (header layout, commands) are those of `plugins/lianli-universal-screen`.

use anyhow::{anyhow, bail, Context, Result};
use clap::Parser;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use zerorgb_core::transport::{UsbBackend, UsbDevice};
use zerorgb_transport::NusbBackend;

const EP_OUT: u8 = 0x01;
const EP_IN: u8 = 0x81;
const KEY: &[u8; 8] = b"slv3tuzx";

#[derive(Parser)]
struct Args {
    /// Overlays per second (0 = none).
    #[arg(long, default_value_t = 1.0)]
    rate: f64,
    #[arg(long, default_value_t = 20)]
    secs: u64,
    /// Directory with ov-*.png (cycled).
    #[arg(long)]
    pngs: Option<PathBuf>,
    #[arg(long)]
    jpeg: Option<PathBuf>,
    #[arg(long)]
    h264: Option<PathBuf>,
    #[arg(long, default_value_t = 30)]
    fps: u8,
    /// Clear overlays at the end and exit without running a test.
    #[arg(long)]
    clear_only: bool,
}

struct Link {
    dev: Box<dyn UsbDevice>,
    ts: u32,
    start: Instant,
}

impl Link {
    fn header(&mut self, cmd: u8, params: &[u8]) -> Vec<u8> {
        use cbc::cipher::{block_padding::Pkcs7, BlockModeEncrypt, KeyIvInit};
        let mut plain = vec![0u8; 500];
        plain[0] = cmd;
        plain[2] = 0x1A;
        plain[3] = 0x6D;
        let raw = self.start.elapsed().as_millis() as u32;
        self.ts = if raw <= self.ts { self.ts + 1 } else { raw };
        plain[4..8].copy_from_slice(&self.ts.to_le_bytes());
        plain[8..8 + params.len()].copy_from_slice(params);
        let enc = cbc::Encryptor::<des::Des>::new_from_slices(KEY, KEY)
            .unwrap()
            .encrypt_padded_vec::<Pkcs7>(&plain);
        let mut out = vec![0u8; 512];
        out[..504].copy_from_slice(&enc);
        out[510] = 0xA1;
        out[511] = 0x1A;
        out
    }

    /// Write one packet, read the 512-byte reply (`wait_ms`), drain stragglers. Returns the reply.
    fn exchange(&mut self, packet: &[u8], wait_ms: u32) -> Result<Vec<u8>> {
        self.dev.write_endpoint(EP_OUT, packet, 2000)?;
        let mut buf = [0u8; 512];
        let n = self.dev.read_endpoint(EP_IN, &mut buf, wait_ms)?;
        let reply = buf[..n].to_vec();
        for _ in 0..4 {
            if self.dev.read_endpoint(EP_IN, &mut buf, 1)? == 0 {
                break;
            }
        }
        Ok(reply)
    }

    fn cmd(&mut self, cmd: u8, params: &[u8]) -> Result<Vec<u8>> {
        let h = self.header(cmd, params);
        self.exchange(&h, 300)
    }

    fn with_payload(&mut self, cmd: u8, payload: &[u8]) -> Vec<u8> {
        let mut p = self.header(cmd, &(payload.len() as u32).to_be_bytes());
        p.extend_from_slice(payload);
        p
    }
}

fn main() -> Result<()> {
    let a = Args::parse();
    let backend = NusbBackend::new().map_err(|e| anyhow!("{e}"))?;
    let info = backend
        .enumerate()
        .map_err(|e| anyhow!("{e}"))?
        .into_iter()
        .find(|d| d.vendor_id == 0x1cbe && d.product_id == 0xa088)
        .context("no 1cbe:a088 screen found")?;
    let dev = backend.open(&info, 0).map_err(|e| anyhow!("open: {e}"))?;
    let mut l = Link {
        dev,
        ts: 0,
        start: Instant::now(),
    };
    // init, as the plugin does
    l.cmd(0x7B, &[])?;
    std::thread::sleep(Duration::from_millis(150));
    let ver = l.cmd(0x0A, &[])?;
    println!("version reply {} bytes", ver.len());
    l.cmd(0x0F, &[if a.h264.is_some() { a.fps } else { 120 }])?;
    l.cmd(0x11, &[])?;
    l.cmd(0x34, &[0])?;
    let clear = std::fs::read(
        a.pngs
            .as_ref()
            .map_or_else(|| PathBuf::from("clear.png"), |d| d.join("clear.png")),
    )
    .ok();
    let clear_png = |l: &mut Link| -> Result<()> {
        if let Some(c) = &clear {
            let p = l.with_payload(0x66, c);
            l.exchange(&p, 500)?;
        }
        Ok(())
    };
    clear_png(&mut l)?;
    if a.clear_only {
        return Ok(());
    }

    let mut pngs: Vec<Vec<u8>> = Vec::new();
    if let Some(dir) = &a.pngs {
        let mut names: Vec<_> = std::fs::read_dir(dir)?
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| {
                p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                    n.starts_with("ov-") && n.to_ascii_lowercase().ends_with(".png")
                })
            })
            .collect();
        names.sort();
        for n in names {
            pngs.push(std::fs::read(n)?);
        }
    }
    if a.rate > 0.0 && pngs.is_empty() {
        bail!("--pngs needs ov-*.png files");
    }
    let png_bytes: usize = pngs.iter().map(Vec::len).sum::<usize>() / pngs.len().max(1);

    // background
    let h264 = match &a.h264 {
        Some(p) => Some(std::fs::read(p)?),
        None => None,
    };
    if let Some(p) = &a.jpeg {
        let jpg = std::fs::read(p)?;
        let pkt = l.with_payload(0x65, &jpg);
        l.exchange(&pkt, 500)?;
    }

    let deadline = Instant::now() + Duration::from_secs(a.secs);
    let overlay_gap = (a.rate > 0.0).then(|| Duration::from_secs_f64(1.0 / a.rate));
    let mut next_overlay = Instant::now();
    let chunk_gap =
        Duration::from_secs_f64(1.0 / f64::from(a.fps.max(1))).max(Duration::from_millis(30));
    let mut next_chunk = Instant::now();
    let (mut sent, mut write_ms, mut reply_ms, mut errors, mut empty_replies) =
        (0u32, Vec::<f64>::new(), Vec::<f64>::new(), 0u32, 0u32);
    let (mut chunks, mut off) = (0u32, 0usize);
    let chunk = 202_752usize;
    let started = Instant::now();
    let mut seq = 0usize;
    while Instant::now() < deadline {
        let now = Instant::now();
        if let Some(h) = &h264 {
            if now >= next_chunk {
                let end = (off + chunk).min(h.len());
                let last = end == h.len();
                let mut params = ((end - off) as u32).to_be_bytes().to_vec();
                params.push(u8::from(last));
                params.push(1); // play count
                params.extend_from_slice(&0u32.to_be_bytes()); // play tick
                let mut pkt = l.header(0x79, &params);
                pkt.extend_from_slice(&h[off..end]);
                let reply = l.exchange(&pkt, 300)?;
                let level = reply.get(8).copied().unwrap_or(0);
                let mut level = level;
                let mut polls = 0;
                while level > 3 && polls < 40 {
                    std::thread::sleep(Duration::from_millis(50));
                    let q = l.cmd(0x7A, &[])?;
                    level = q.get(8).copied().unwrap_or(0);
                    polls += 1;
                }
                chunks += 1;
                off = if last { 0 } else { end };
                next_chunk += chunk_gap;
                if next_chunk < Instant::now() {
                    next_chunk = Instant::now() + chunk_gap;
                }
            }
        }
        if let Some(gap) = overlay_gap {
            if now >= next_overlay {
                let t0 = Instant::now();
                let fr = l.header(0x0F, &[a.fps]);
                let png = &pngs[seq % pngs.len()];
                seq += 1;
                let pkt = l.with_payload(0x66, png);
                let r = (|| -> Result<(f64, usize)> {
                    l.exchange(&fr, 300)?;
                    l.dev.write_endpoint(EP_OUT, &pkt, 2000)?;
                    let w = t0.elapsed().as_secs_f64() * 1000.0;
                    let mut buf = [0u8; 512];
                    let n = l.dev.read_endpoint(EP_IN, &mut buf, 500)?;
                    for _ in 0..4 {
                        if l.dev.read_endpoint(EP_IN, &mut buf, 1)? == 0 {
                            break;
                        }
                    }
                    Ok((w, n))
                })();
                match r {
                    Ok((w, n)) => {
                        sent += 1;
                        write_ms.push(w);
                        reply_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
                        if n == 0 {
                            empty_replies += 1;
                        }
                    }
                    Err(e) => {
                        errors += 1;
                        eprintln!("overlay error: {e}");
                    }
                }
                next_overlay += gap;
                if next_overlay < Instant::now() {
                    next_overlay = Instant::now();
                }
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let secs = started.elapsed().as_secs_f64();
    let stat = |v: &mut Vec<f64>| -> (f64, f64) {
        if v.is_empty() {
            return (0.0, 0.0);
        }
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        (
            v.iter().sum::<f64>() / v.len() as f64,
            v[(v.len() * 95 / 100).min(v.len() - 1)],
        )
    };
    let (wm, w95) = stat(&mut write_ms);
    let (rm, r95) = stat(&mut reply_ms);
    println!(
        "bg={} want {:.0}/s png {} KiB: sent {} in {:.1}s = {:.2}/s, errors {}, empty replies {}, \
         per overlay avg {:.1} ms (p95 {:.1}), until reply avg {:.1} ms (p95 {:.1}), h264 chunks {}",
        if h264.is_some() { "h264" } else if a.jpeg.is_some() { "jpeg" } else { "none" },
        a.rate,
        png_bytes / 1024,
        sent,
        secs,
        f64::from(sent) / secs,
        errors,
        empty_replies,
        wm,
        w95,
        rm,
        r95,
        chunks
    );
    if h264.is_some() {
        l.cmd(0x7B, &[])?;
    }
    clear_png(&mut l)?;
    Ok(())
}
