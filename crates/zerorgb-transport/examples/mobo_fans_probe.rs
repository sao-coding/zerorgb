//! Reads motherboard fan speeds through PawnIO a few times (needs PawnIO + Administrator).
//! Run: `cargo run -p zerorgb-transport --example mobo_fans_probe --release`

use std::time::Duration;
use zerorgb_transport::PawnioMoboFans;

fn main() {
    let f = match PawnioMoboFans::open() {
        Ok(f) => f,
        Err(e) => {
            eprintln!("open failed: {e}");
            std::process::exit(1);
        }
    };
    println!("chip: {}", f.chip_name());
    for _ in 0..5 {
        match f.read_rpms() {
            Ok(rpms) => {
                let line: Vec<String> = rpms
                    .iter()
                    .enumerate()
                    .map(|(i, r)| match r {
                        Some(r) => format!("fan{}={r}", i + 1),
                        None => format!("fan{}=-", i + 1),
                    })
                    .collect();
                println!("{}", line.join(" "));
            }
            Err(e) => println!("read failed: {e}"),
        }
        std::thread::sleep(Duration::from_millis(1000));
    }
}
