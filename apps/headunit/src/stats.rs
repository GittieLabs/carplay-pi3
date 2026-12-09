//! What headunit logs every few seconds for M2's "CPU logged": system and own CPU from /proc,
//! video frames per second, and the Pi's throttle flags. Parsing is kept apart from reading
//! so it can be tested on any OS.

use std::time::{Duration, Instant};

/// Cumulative CPU time across all cores, in clock ticks, from the first line of /proc/stat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CpuTimes {
    pub busy: u64,
    pub total: u64,
}

impl CpuTimes {
    /// user nice system idle iowait irq softirq steal; busy is all but idle and iowait.
    pub fn parse_proc_stat(text: &str) -> Option<Self> {
        let line = text.lines().next()?.strip_prefix("cpu ")?;
        let v: Vec<u64> = line
            .split_whitespace()
            .take(8)
            .map(|f| f.parse().ok())
            .collect::<Option<_>>()?;
        let total: u64 = v.iter().sum();
        let idle = v.get(3)? + v.get(4)?;
        Some(Self {
            busy: total - idle,
            total,
        })
    }

    /// Percent of all cores busy between `earlier` and `self`.
    pub fn percent_since(&self, earlier: &Self) -> f64 {
        let total = self.total.saturating_sub(earlier.total);
        if total == 0 {
            return 0.0;
        }
        self.busy.saturating_sub(earlier.busy) as f64 * 100.0 / total as f64
    }
}

/// utime + stime from /proc/self/stat, in clock ticks. Fields are counted after the last ')',
/// since the process name can hold spaces and parens.
pub fn process_ticks(text: &str) -> Option<u64> {
    let rest = &text[text.rfind(')')? + 1..];
    let f: Vec<&str> = rest.split_whitespace().collect();
    // f[0] is field 3 (state), so utime (14) and stime (15) are f[11] and f[12].
    Some(f.get(11)?.parse::<u64>().ok()? + f.get(12)?.parse::<u64>().ok()?)
}

/// `vcgencmd get_throttled` prints `throttled=0x50005`. 0 means no undervoltage or throttling.
pub fn parse_throttled(text: &str) -> Option<u32> {
    let hex = text.trim().strip_prefix("throttled=0x")?;
    u32::from_str_radix(hex, 16).ok()
}

/// Video frames and bytes since the last report.
#[derive(Debug, Default)]
pub struct VideoCounter {
    frames: u64,
    bytes: u64,
}

impl VideoCounter {
    pub fn frame(&mut self, bytes: usize) {
        self.frames += 1;
        self.bytes += bytes as u64;
    }

    /// Frames per second and KiB per second over `elapsed`, then reset.
    pub fn take(&mut self, elapsed: Duration) -> (f64, f64) {
        let secs = elapsed.as_secs_f64();
        let out = if secs > 0.0 {
            (self.frames as f64 / secs, self.bytes as f64 / 1024.0 / secs)
        } else {
            (0.0, 0.0)
        };
        *self = Self::default();
        out
    }
}

/// Reads the counters every `every` and logs one line. Reading failures (not a Pi, no
/// vcgencmd) just leave that field out; stats must never stop the head unit.
pub struct Reporter {
    every: Duration,
    last: Instant,
    cpu: Option<CpuTimes>,
    own: Option<u64>,
    pub video: VideoCounter,
}

impl Reporter {
    pub fn new(every: Duration) -> Self {
        Self {
            every,
            last: Instant::now(),
            cpu: read_cpu(),
            own: read_own(),
            video: VideoCounter::default(),
        }
    }

    /// Log a line if `every` has passed since the last one.
    pub fn tick(&mut self) {
        let elapsed = self.last.elapsed();
        if elapsed < self.every {
            return;
        }
        self.last = Instant::now();
        let (cpu_now, own_now) = (read_cpu(), read_own());
        let cpu = cpu_now.zip(self.cpu).map(|(n, p)| n.percent_since(&p));
        let own = own_now
            .zip(self.own)
            .zip(cpu_now.zip(self.cpu))
            .map(|((n, p), (cn, cp))| {
                let total = cn.total.saturating_sub(cp.total).max(1);
                n.saturating_sub(p) as f64 * 100.0 / total as f64
            });
        (self.cpu, self.own) = (cpu_now, own_now);
        let (fps, kib_s) = self.video.take(elapsed);
        let throttled = read_throttled().map(|t| format!("{t:#x}"));
        tracing::info!(
            cpu = cpu.map(|c| format!("{c:.1}%")),
            headunit_cpu = own.map(|c| format!("{c:.1}%")),
            fps = format!("{fps:.1}"),
            kib_s = format!("{kib_s:.0}"),
            throttled,
            "stats"
        );
    }
}

fn read_cpu() -> Option<CpuTimes> {
    CpuTimes::parse_proc_stat(&std::fs::read_to_string("/proc/stat").ok()?)
}

fn read_own() -> Option<u64> {
    process_ticks(&std::fs::read_to_string("/proc/self/stat").ok()?)
}

fn read_throttled() -> Option<u32> {
    let out = std::process::Command::new("vcgencmd")
        .arg("get_throttled")
        .output()
        .ok()?;
    parse_throttled(&String::from_utf8_lossy(&out.stdout))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Real lines from our Pi 3 (Dec 7, 2026).
    const STAT: &str =
        "cpu  54129 1206 31075 2313557 22130 0 2407 0 0 0\ncpu0 1 2 3 4 5 6 7 8 0 0\n";
    const SELF_STAT: &str = "11871 (cut) R 11870 11871 11871 0 -1 4194304 463 966 0 2 0 0 1 3 20 0";

    #[test]
    fn cpu_totals_from_proc_stat() {
        let t = CpuTimes::parse_proc_stat(STAT).unwrap();
        // busy = everything but idle (2313557) and iowait (22130)
        assert_eq!(t.total, 54129 + 1206 + 31075 + 2313557 + 22130 + 2407);
        assert_eq!(t.busy, 54129 + 1206 + 31075 + 2407);
    }

    #[test]
    fn cpu_percent_is_busy_over_total_between_samples() {
        let a = CpuTimes {
            busy: 100,
            total: 1000,
        };
        let b = CpuTimes {
            busy: 150,
            total: 1200,
        };
        assert_eq!(b.percent_since(&a), 25.0);
        assert_eq!(
            a.percent_since(&a),
            0.0,
            "no time passed, no division by zero"
        );
    }

    #[test]
    fn own_cpu_ticks_are_utime_plus_stime() {
        assert_eq!(process_ticks(SELF_STAT), Some(0));
        // A name with spaces and parens must not shift the fields.
        let odd = "42 (a (b) c) S 1 1 1 0 -1 0 0 0 0 0 250 50 0 0 20 0";
        assert_eq!(process_ticks(odd), Some(300));
    }

    #[test]
    fn throttled_flags_parse_from_vcgencmd() {
        assert_eq!(parse_throttled("throttled=0x0\n"), Some(0));
        assert_eq!(parse_throttled("throttled=0x50005\n"), Some(0x50005));
        assert_eq!(parse_throttled("error"), None);
    }

    #[test]
    fn fps_counts_frames_over_the_window() {
        let mut v = VideoCounter::default();
        for _ in 0..30 {
            v.frame(1000);
        }
        let (fps, kib_s) = v.take(std::time::Duration::from_secs(2));
        assert_eq!(fps, 15.0);
        assert!((kib_s - 30_000.0 / 1024.0 / 2.0).abs() < 1e-9);
        assert_eq!(
            v.take(std::time::Duration::from_secs(2)),
            (0.0, 0.0),
            "take resets"
        );
    }
}
