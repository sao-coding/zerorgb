//! `system:cpu.load`, `system:ram.load`, `system:ram.used_mb` through Win32, or procfs on
//! Linux.

use std::time::Instant;
use zerorgb_core::sensor::{keys, SensorReading, SensorSnapshot, SensorSource, SensorUnit};

#[derive(Default)]
pub struct SystemSource {
    prev: Option<(u64, u64)>,
}

impl SystemSource {
    pub fn new() -> Self {
        Self::default()
    }
}

/// CPU load in percent from two (idle, total) tick samples.
fn cpu_load(prev: (u64, u64), now: (u64, u64)) -> Option<f32> {
    let total = now.1.checked_sub(prev.1)?;
    let idle = now.0.checked_sub(prev.0)?;
    if total == 0 {
        return None;
    }
    Some((total.saturating_sub(idle) as f64 / total as f64 * 100.0).clamp(0.0, 100.0) as f32)
}

/// (idle, total) ticks of all CPUs from `/proc/stat`.
#[cfg(any(not(windows), test))]
fn parse_proc_stat(text: &str) -> Option<(u64, u64)> {
    // cpu user nice system idle iowait irq softirq steal [guest guest_nice: already in user/nice]
    let ticks: Vec<u64> = text
        .lines()
        .next()?
        .strip_prefix("cpu ")?
        .split_whitespace()
        .take(8)
        .map_while(|v| v.parse().ok())
        .collect();
    let idle = ticks.get(3)? + ticks.get(4).unwrap_or(&0);
    Some((idle, ticks.iter().sum()))
}

/// (total, available) memory in KiB from `/proc/meminfo`.
#[cfg(any(not(windows), test))]
fn parse_meminfo(text: &str) -> Option<(u64, u64)> {
    let field = |name: &str| {
        text.lines().find_map(|l| {
            l.strip_prefix(name)?
                .split_whitespace()
                .next()?
                .parse()
                .ok()
        })
    };
    Some((field("MemTotal:")?, field("MemAvailable:")?))
}

#[cfg(windows)]
mod ffi {
    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    pub struct FileTime {
        pub low: u32,
        pub high: u32,
    }
    impl FileTime {
        pub fn as_u64(self) -> u64 {
            (u64::from(self.high) << 32) | u64::from(self.low)
        }
    }
    #[repr(C)]
    pub struct MemoryStatusEx {
        pub length: u32,
        pub memory_load: u32,
        pub total_phys: u64,
        pub avail_phys: u64,
        pub total_page_file: u64,
        pub avail_page_file: u64,
        pub total_virtual: u64,
        pub avail_virtual: u64,
        pub avail_extended_virtual: u64,
    }
    #[link(name = "kernel32")]
    extern "system" {
        pub fn GetSystemTimes(
            idle: *mut FileTime,
            kernel: *mut FileTime,
            user: *mut FileTime,
        ) -> i32;
        pub fn GlobalMemoryStatusEx(buf: *mut MemoryStatusEx) -> i32;
    }
}

impl SensorSource for SystemSource {
    fn id(&self) -> &'static str {
        "system"
    }

    fn label(&self, key: &str) -> String {
        match key {
            keys::CPU_LOAD => "CPU load",
            keys::RAM_LOAD => "RAM load",
            keys::RAM_USED_MB => "RAM used",
            _ => key,
        }
        .to_owned()
    }

    #[cfg(windows)]
    fn poll(&mut self, out: &mut SensorSnapshot) {
        let at = Instant::now();
        let mut put = |k: &str, value: f32, unit| {
            out.readings
                .insert(k.to_owned(), SensorReading { value, unit, at });
        };
        let (mut idle, mut kernel, mut user) = Default::default();
        // SAFETY: valid out pointers to plain structs.
        if unsafe { ffi::GetSystemTimes(&raw mut idle, &raw mut kernel, &raw mut user) } != 0 {
            let cur = (idle.as_u64(), kernel.as_u64() + user.as_u64());
            if let Some(load) = self.prev.and_then(|p| cpu_load(p, cur)) {
                put(keys::CPU_LOAD, load, SensorUnit::Percent);
            }
            self.prev = Some(cur);
        }
        let mut m: ffi::MemoryStatusEx = unsafe { std::mem::zeroed() };
        m.length = std::mem::size_of::<ffi::MemoryStatusEx>() as u32;
        // SAFETY: `length` is set as required.
        if unsafe { ffi::GlobalMemoryStatusEx(&raw mut m) } != 0 {
            put(keys::RAM_LOAD, m.memory_load as f32, SensorUnit::Percent);
            put(
                keys::RAM_USED_MB,
                (m.total_phys.saturating_sub(m.avail_phys) / (1024 * 1024)) as f32,
                SensorUnit::Megabytes,
            );
        }
    }

    #[cfg(not(windows))]
    fn poll(&mut self, out: &mut SensorSnapshot) {
        let at = Instant::now();
        let mut put = |k: &str, value: f32, unit| {
            out.readings
                .insert(k.to_owned(), SensorReading { value, unit, at });
        };
        let read = |path| std::fs::read_to_string(path).unwrap_or_default();
        if let Some(cur) = parse_proc_stat(&read("/proc/stat")) {
            if let Some(load) = self.prev.and_then(|p| cpu_load(p, cur)) {
                put(keys::CPU_LOAD, load, SensorUnit::Percent);
            }
            self.prev = Some(cur);
        }
        if let Some((total, available)) = parse_meminfo(&read("/proc/meminfo")) {
            let used = total.saturating_sub(available);
            let load = used as f64 / total.max(1) as f64 * 100.0;
            put(keys::RAM_LOAD, load as f32, SensorUnit::Percent);
            put(
                keys::RAM_USED_MB,
                (used / 1024) as f32,
                SensorUnit::Megabytes,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_procfs() {
        let stat = "cpu  100 5 50 800 40 0 5 0 30 0\ncpu0 1 1 1 1 1 1 1 1 1 1\n";
        assert_eq!(parse_proc_stat(stat), Some((840, 1000)));
        assert_eq!(parse_proc_stat(""), None);
        let mem = "MemTotal:       32768000 kB\nMemFree:  1 kB\nMemAvailable:   16384000 kB\n";
        assert_eq!(parse_meminfo(mem), Some((32_768_000, 16_384_000)));
        assert_eq!(parse_meminfo("MemTotal: 1 kB\n"), None);
    }

    #[test]
    fn load_math() {
        assert_eq!(cpu_load((0, 0), (50, 100)), Some(50.0));
        assert_eq!(cpu_load((10, 10), (10, 10)), None);
        assert_eq!(cpu_load((100, 100), (50, 50)), None);
    }
}
