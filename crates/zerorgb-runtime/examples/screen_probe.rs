//! Prints the screen signal for a few seconds: average color and a few grid cells.
//! `cargo run -p zerorgb-runtime --example screen_probe [seconds] [monitor id]`

use std::time::{Duration, Instant};
use zerorgb_engine::signals::{SignalKind, SourceSettings};

fn main() {
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::DEBUG)
        .init();
    let mut args = std::env::args().skip(1);
    let seconds = args.next().and_then(|a| a.parse().ok()).unwrap_or(5);
    for d in zerorgb_runtime::audio::list_sources().displays {
        println!("{d:?}");
    }
    let hub = zerorgb_runtime::audio::default_hub();
    hub.set_settings(SourceSettings {
        display: args.next(),
        ..Default::default()
    });
    let Some(sub) = hub.subscribe(SignalKind::ScreenGrid) else {
        println!("screen signal unavailable on this platform");
        return;
    };
    let start = Instant::now();
    let mut frames = 0u32;
    let mut last = hub.read().screen;
    while start.elapsed() < Duration::from_secs(seconds) {
        std::thread::sleep(Duration::from_millis(100));
        let g = hub.read().screen;
        if g != last {
            frames += 1;
            last = g;
        }
        let avg = g.average();
        println!(
            "{:>4} ms  avg=({:3},{:3},{:3})  top-left={:?}  bottom-right={:?}",
            start.elapsed().as_millis(),
            avg.r,
            avg.g,
            avg.b,
            g.cells[0],
            g.cells[g.cells.len() - 1]
        );
    }
    println!("grid changed {frames} times in {seconds} s");
    drop(sub);
    println!(
        "after unsubscribe average = {:?}",
        hub.read().screen.average()
    );
}
