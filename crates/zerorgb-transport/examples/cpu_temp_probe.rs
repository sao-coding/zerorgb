//! Reads the CPU package temperature a few times (Windows: needs PawnIO + Administrator).
//! Run: `cargo run -p zerorgb-transport --example cpu_temp_probe --release`

use std::time::Duration;
use zerorgb_transport::CpuTempReader;

fn main() {
    let t = match CpuTempReader::open() {
        Ok(t) => t,
        Err(e) => {
            eprintln!("open failed: {e}");
            std::process::exit(1);
        }
    };
    println!("source: {}", t.name());
    for _ in 0..10 {
        match t.read_celsius() {
            Ok(c) => println!("{c:.1} C"),
            Err(e) => println!("read failed: {e}"),
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}
