//! Shows what is in the Super-IO slots, then the fans a few times. Only reads. Needs PawnIO and
//! Administrator rights on Windows.
//! Run: `cargo run -p zerorgb-transport --example mobo_fans_probe --release`

use std::time::Duration;
use zerorgb_transport::{open_fan_controller, read_board_info, super_io_slots};

fn main() {
    println!("{:?}", read_board_info());
    match super_io_slots() {
        Ok(slots) => slots.iter().for_each(|s| println!("{s:x?}")),
        Err(e) => println!("slots: {e}"),
    }
    let fans = match open_fan_controller() {
        Ok(f) => f,
        Err(e) => {
            eprintln!("open failed: {e}");
            std::process::exit(1);
        }
    };
    println!("chip: {}", fans.chip_name());
    let rounds = std::env::args().nth(1).and_then(|n| n.parse().ok());
    for _ in 0..rounds.unwrap_or(5) {
        let rpms = fans.read_rpms().unwrap_or_default();
        let duties = fans.read_duties().unwrap_or_default();
        for i in 0..fans.channels() {
            println!(
                "fan{}: rpm {:?} duty {:?} controllable {} {:?}",
                i + 1,
                rpms.get(i).copied().flatten(),
                duties.get(i).copied().flatten(),
                fans.controllable(i),
                fans.read_output(i)
            );
        }
        println!();
        std::thread::sleep(Duration::from_secs(1));
    }
}
