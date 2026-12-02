//! Host awareness and adaptive throttling (REQ-PERFORMANCE-001/002): memory pressure, swap,
//! thermal state and battery from the OS; a governor that turns them into a work level with
//! hysteresis; process RSS measurement. Real readers parse the output of `sysctl`, `pmset` and `ps`
//! (no unsafe code, no root); tests inject signals through [`FakeProbe`].

use std::process::Command;
use std::sync::Mutex;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Pressure {
    Normal,
    Warn,
    Critical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Thermal {
    Nominal,
    Fair,
    Serious,
    Critical,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signals {
    pub pressure: Pressure,
    /// Percentage of memory the kernel considers available, when readable.
    pub mem_available_percent: Option<u8>,
    pub swap_used_mib: u64,
    pub thermal: Thermal,
    pub on_battery: Option<bool>,
    pub battery_percent: Option<u8>,
}

impl Default for Signals {
    fn default() -> Self {
        Self {
            pressure: Pressure::Normal,
            mem_available_percent: None,
            swap_used_mib: 0,
            thermal: Thermal::Nominal,
            on_battery: None,
            battery_percent: None,
        }
    }
}

pub trait Probe: Send + Sync + std::fmt::Debug {
    fn read(&self) -> Signals;
}

// ---- parsers (pure; tested against real captured output) ----

/// `kern.memorystatus_vm_pressure_level`: 1 normal, 2 warning, 4 critical.
pub fn parse_pressure(level: &str) -> Option<Pressure> {
    match level.trim().parse::<u32>().ok()? {
        1 => Some(Pressure::Normal),
        2 => Some(Pressure::Warn),
        4 => Some(Pressure::Critical),
        _ => None,
    }
}

/// `vm.swapusage`: "total = 2048.00M  used = 12.50M  free = ...".
pub fn parse_swap_used_mib(text: &str) -> Option<u64> {
    let rest = text.split("used =").nth(1)?.trim_start();
    let num: String = rest
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    let unit = rest[num.len()..].chars().next()?;
    let v: f64 = num.parse().ok()?;
    let mib = match unit {
        'K' => v / 1024.0,
        'M' => v,
        'G' => v * 1024.0,
        _ => return None,
    };
    Some(mib.ceil() as u64)
}

/// `pmset -g therm`: "No ... warning level has been recorded" is nominal; `*_Limit = N` below 100
/// means the OS is already limiting the CPU. Apple only exposes the precise thermal state through
/// `ProcessInfo.thermalState`, so this is a conservative approximation.
pub fn parse_thermal(text: &str) -> Thermal {
    let min_limit = text
        .lines()
        .filter_map(|l| {
            let (k, v) = l.split_once('=')?;
            k.trim()
                .ends_with("_Limit")
                .then(|| v.trim().parse::<u32>().ok())
                .flatten()
        })
        .min();
    match min_limit {
        None | Some(100..) => Thermal::Nominal,
        Some(80..=99) => Thermal::Fair,
        Some(50..=79) => Thermal::Serious,
        Some(_) => Thermal::Critical,
    }
}

/// `pmset -g batt`: returns (on_battery, percent).
pub fn parse_battery(text: &str) -> (Option<bool>, Option<u8>) {
    let on_battery = text.lines().next().map(|l| l.contains("Battery Power"));
    let percent = text.lines().find_map(|l| {
        let (before, _) = l.split_once('%')?;
        let digits: String = before
            .chars()
            .rev()
            .take_while(char::is_ascii_digit)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        digits.parse::<u8>().ok()
    });
    (on_battery, percent)
}

fn run(cmd: &str, args: &[&str]) -> Option<String> {
    let o = Command::new(cmd)
        .args(args)
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    String::from_utf8(o.stdout).ok()
}

/// The word printed by the `jarvis-thermal` helper (`ProcessInfo.thermalState`).
pub fn parse_thermal_state(text: &str) -> Option<Thermal> {
    match text.trim() {
        "nominal" => Some(Thermal::Nominal),
        "fair" => Some(Thermal::Fair),
        "serious" => Some(Thermal::Serious),
        "critical" => Some(Thermal::Critical),
        _ => None,
    }
}

/// Run the thermal helper and read its answer; `None` when it is missing, fails or answers with
/// something unknown (callers then use the `pmset` approximation).
pub fn thermal_from_helper(helper: &std::path::Path) -> Option<Thermal> {
    let out = Command::new(helper)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    parse_thermal_state(&String::from_utf8_lossy(&out.stdout))
}

/// Real macOS readings. A reading that cannot be taken falls back to its calm default. The precise
/// thermal state comes from the `jarvis-thermal` helper named by `JARVIS_THERMAL_HELPER` when set.
#[derive(Debug)]
pub struct SystemProbe;

/// Like [`SystemProbe`] with an explicit thermal helper instead of the environment variable.
#[derive(Debug)]
pub struct HelperProbe(pub std::path::PathBuf);

impl Probe for HelperProbe {
    fn read(&self) -> Signals {
        read_signals(Some(&self.0))
    }
}

impl Probe for SystemProbe {
    fn read(&self) -> Signals {
        let helper = std::env::var_os("JARVIS_THERMAL_HELPER").map(std::path::PathBuf::from);
        read_signals(helper.as_deref())
    }
}

fn read_signals(helper: Option<&std::path::Path>) -> Signals {
    {
        let pressure = run(
            "/usr/sbin/sysctl",
            &["-n", "kern.memorystatus_vm_pressure_level"],
        )
        .and_then(|t| parse_pressure(&t))
        .unwrap_or(Pressure::Normal);
        let mem_available_percent = run("/usr/sbin/sysctl", &["-n", "kern.memorystatus_level"])
            .and_then(|t| t.trim().parse::<u8>().ok());
        let swap_used_mib = run("/usr/sbin/sysctl", &["-n", "vm.swapusage"])
            .and_then(|t| parse_swap_used_mib(&t))
            .unwrap_or(0);
        let thermal = helper.and_then(thermal_from_helper).unwrap_or_else(|| {
            run("/usr/bin/pmset", &["-g", "therm"]).map_or(Thermal::Nominal, |t| parse_thermal(&t))
        });
        let (on_battery, battery_percent) =
            run("/usr/bin/pmset", &["-g", "batt"]).map_or((None, None), |t| parse_battery(&t));
        Signals {
            pressure,
            mem_available_percent,
            swap_used_mib,
            thermal,
            on_battery,
            battery_percent,
        }
    }
}

/// Test double: whatever was last set.
#[derive(Default, Debug)]
pub struct FakeProbe(Mutex<Signals>);

impl FakeProbe {
    pub fn new(s: Signals) -> Self {
        Self(Mutex::new(s))
    }
    pub fn set(&self, s: Signals) {
        *self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = s;
    }
    pub fn update(&self, f: impl FnOnce(&mut Signals)) {
        f(&mut self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner));
    }
}

impl Probe for FakeProbe {
    fn read(&self) -> Signals {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

/// Resident set size of a process in KiB (`ps`), or `None` if it is gone.
pub fn rss_kib(pid: u32) -> Option<u64> {
    run("/bin/ps", &["-o", "rss=", "-p", &pid.to_string()])?
        .trim()
        .parse()
        .ok()
}

/// `ps -o time=` output (`[[dd-]hh:]mm:ss[.ff]`) as seconds.
pub fn parse_cpu_time(text: &str) -> Option<f64> {
    let t = text.trim();
    let (days, rest) = match t.split_once('-') {
        Some((d, r)) => (d.parse::<f64>().ok()?, r),
        None => (0.0, t),
    };
    let mut secs = 0.0;
    for part in rest.split(':') {
        secs = secs * 60.0 + part.parse::<f64>().ok()?;
    }
    Some(days * 86_400.0 + secs)
}

/// CPU time consumed so far by a process, in seconds (`ps`), or `None` if it is gone.
pub fn cpu_seconds(pid: u32) -> Option<f64> {
    parse_cpu_time(&run("/bin/ps", &["-o", "time=", "-p", &pid.to_string()])?)
}

/// Physical memory in bytes.
pub fn total_memory_bytes() -> Option<u64> {
    run("/usr/sbin/sysctl", &["-n", "hw.memsize"])?
        .trim()
        .parse()
        .ok()
}

// ---- governor ----

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Level {
    #[default]
    Normal,
    Reduced,
    Paused,
}

impl Level {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Normal => "NORMAL",
            Self::Reduced => "REDUCED",
            Self::Paused => "PAUSED",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Throttle {
    pub swap_limit_mib: u64,
    pub low_battery_percent: u8,
    /// Consecutive calmer samples required before relaxing one level.
    pub hysteresis_samples: u32,
    pub pause_on_pressure: bool,
    pub pause_on_thermal: bool,
}

impl Default for Throttle {
    fn default() -> Self {
        Self {
            swap_limit_mib: 2048,
            low_battery_percent: 20,
            hysteresis_samples: 3,
            pause_on_pressure: true,
            pause_on_thermal: true,
        }
    }
}

/// Concurrency allowed at a level: interactive work is always served first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub total: usize,
    pub background: usize,
}

pub fn limits(level: Level, max_active: usize) -> Limits {
    let max_active = max_active.max(1);
    match level {
        Level::Normal => Limits {
            total: max_active,
            background: max_active,
        },
        Level::Reduced => Limits {
            total: max_active,
            background: max_active.saturating_sub(1).min(1),
        },
        Level::Paused => Limits {
            total: 1,
            background: 0,
        },
    }
}

pub struct Governor {
    cfg: Throttle,
    level: Level,
    calm_streak: u32,
}

impl Governor {
    pub fn new(cfg: Throttle) -> Self {
        Self {
            cfg,
            level: Level::Normal,
            calm_streak: 0,
        }
    }

    pub fn level(&self) -> Level {
        self.level
    }

    fn raw(&self, s: &Signals) -> Level {
        let c = &self.cfg;
        let severe_pressure = s.pressure == Pressure::Critical;
        let severe_thermal = s.thermal >= Thermal::Serious;
        if (c.pause_on_pressure && severe_pressure)
            || (c.pause_on_thermal && severe_thermal)
            || s.swap_used_mib > c.swap_limit_mib
        {
            return Level::Paused;
        }
        let low_battery = s.on_battery == Some(true)
            && s.battery_percent.is_some_and(|p| p < c.low_battery_percent);
        if s.pressure >= Pressure::Warn || s.thermal >= Thermal::Fair || low_battery {
            return Level::Reduced;
        }
        Level::Normal
    }

    /// Feed one sample. Worsening is immediate; relaxing needs `hysteresis_samples` calmer samples
    /// in a row and moves one level at a time, so a flapping signal cannot make work stop and start.
    pub fn observe(&mut self, s: &Signals) -> Level {
        let raw = self.raw(s);
        if raw >= self.level {
            self.level = raw;
            self.calm_streak = 0;
        } else {
            self.calm_streak += 1;
            if self.calm_streak >= self.cfg.hysteresis_samples {
                self.level = match self.level {
                    Level::Paused => Level::Reduced.max(raw),
                    _ => raw,
                };
                self.calm_streak = 0;
            }
        }
        self.level
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const THERM_QUIET: &str = "Note: No thermal warning level has been recorded\nNote: No performance warning level has been recorded\nNote: No CPU power status has been recorded\n";
    const THERM_LIMITED: &str =
        "CPU_Scheduler_Limit = 100\nCPU_Available_CPUs = 10\nCPU_Speed_Limit = 70\n";
    const BATT: &str = "Now drawing from 'Battery Power'\n -InternalBattery-0 (id=23658595)\t60%; discharging; 6:45 remaining present: true\n";
    const BATT_AC: &str = "Now drawing from 'AC Power'\n -InternalBattery-0 (id=1)\t100%; charged; 0:00 remaining present: true\n";

    #[test]
    fn parsers_handle_real_macos_output() {
        assert_eq!(parse_pressure("1\n"), Some(Pressure::Normal));
        assert_eq!(
            (
                parse_pressure("2"),
                parse_pressure("4"),
                parse_pressure("3"),
                parse_pressure("x")
            ),
            (Some(Pressure::Warn), Some(Pressure::Critical), None, None)
        );
        assert_eq!(
            parse_swap_used_mib("total = 0.00M  used = 0.00M  free = 0.00M  (encrypted)"),
            Some(0)
        );
        assert_eq!(
            parse_swap_used_mib("total = 4096.00M  used = 1536.25M  free = 2559.75M  (encrypted)"),
            Some(1537)
        );
        assert_eq!(
            parse_swap_used_mib("total = 8.00G  used = 2.00G  free = 6.00G"),
            Some(2048)
        );
        assert_eq!(parse_swap_used_mib("garbage"), None);
        assert_eq!(parse_thermal(THERM_QUIET), Thermal::Nominal);
        assert_eq!(parse_thermal(THERM_LIMITED), Thermal::Serious);
        assert_eq!(parse_thermal("CPU_Speed_Limit = 90"), Thermal::Fair);
        assert_eq!(parse_thermal("CPU_Speed_Limit = 30"), Thermal::Critical);
        assert_eq!(parse_thermal(""), Thermal::Nominal);
        assert_eq!(parse_battery(BATT), (Some(true), Some(60)));
        assert_eq!(parse_battery(BATT_AC), (Some(false), Some(100)));
        assert_eq!(parse_battery("nothing"), (Some(false), None));
    }

    #[test]
    fn the_real_probe_returns_sane_values_on_this_machine() {
        let s = SystemProbe.read();
        assert!(s.swap_used_mib < 1_000_000);
        assert!(s.mem_available_percent.is_none_or(|p| p <= 100));
        assert!(s.battery_percent.is_none_or(|p| p <= 100));
        let total = total_memory_bytes().expect("hw.memsize");
        assert!(total >= 1 << 30, "{total}");
        let rss = rss_kib(std::process::id()).expect("own rss");
        assert!((1_000..8_000_000).contains(&rss), "{rss} KiB");
        assert_eq!(rss_kib(u32::MAX - 1), None);
    }

    fn sig(p: Pressure, t: Thermal) -> Signals {
        Signals {
            pressure: p,
            thermal: t,
            ..Signals::default()
        }
    }

    #[test]
    fn test_performance_001_levels_follow_the_signals() {
        let mut g = Governor::new(Throttle::default());
        assert_eq!(
            g.observe(&sig(Pressure::Normal, Thermal::Nominal)),
            Level::Normal
        );
        assert_eq!(
            g.observe(&sig(Pressure::Warn, Thermal::Nominal)),
            Level::Reduced,
            "worsening is immediate"
        );
        assert_eq!(
            g.observe(&sig(Pressure::Critical, Thermal::Nominal)),
            Level::Paused
        );
        let mut g = Governor::new(Throttle::default());
        assert_eq!(
            g.observe(&sig(Pressure::Normal, Thermal::Serious)),
            Level::Paused
        );
        let mut g = Governor::new(Throttle::default());
        assert_eq!(
            g.observe(&Signals {
                swap_used_mib: 2049,
                ..Signals::default()
            }),
            Level::Paused,
            "swap above the limit"
        );
        let mut g = Governor::new(Throttle::default());
        assert_eq!(
            g.observe(&Signals {
                swap_used_mib: 2048,
                ..Signals::default()
            }),
            Level::Normal
        );
        let low = Signals {
            on_battery: Some(true),
            battery_percent: Some(15),
            ..Signals::default()
        };
        assert_eq!(g.observe(&low), Level::Reduced);
        let mut g = Governor::new(Throttle::default());
        assert_eq!(
            g.observe(&Signals {
                on_battery: Some(false),
                battery_percent: Some(5),
                ..Signals::default()
            }),
            Level::Normal,
            "low charge on AC power is fine"
        );
    }

    #[test]
    fn profile_flags_decide_whether_severe_signals_pause_or_only_reduce() {
        let mut g = Governor::new(Throttle {
            pause_on_pressure: false,
            pause_on_thermal: false,
            ..Throttle::default()
        });
        assert_eq!(
            g.observe(&sig(Pressure::Critical, Thermal::Critical)),
            Level::Reduced
        );
    }

    #[test]
    fn test_performance_001_hysteresis_prevents_flapping_and_relaxes_one_step_at_a_time() {
        let mut g = Governor::new(Throttle {
            hysteresis_samples: 3,
            ..Throttle::default()
        });
        g.observe(&sig(Pressure::Critical, Thermal::Nominal));
        let calm = sig(Pressure::Normal, Thermal::Nominal);
        assert_eq!(
            (g.observe(&calm), g.observe(&calm)),
            (Level::Paused, Level::Paused)
        );
        // A spike resets the calm streak.
        assert_eq!(
            g.observe(&sig(Pressure::Critical, Thermal::Nominal)),
            Level::Paused
        );
        assert_eq!(
            (g.observe(&calm), g.observe(&calm)),
            (Level::Paused, Level::Paused)
        );
        assert_eq!(
            g.observe(&calm),
            Level::Reduced,
            "third calm sample relaxes one step"
        );
        assert_eq!(
            (g.observe(&calm), g.observe(&calm)),
            (Level::Reduced, Level::Reduced)
        );
        assert_eq!(g.observe(&calm), Level::Normal);
    }

    #[test]
    fn limits_always_leave_room_for_interactive_work() {
        assert_eq!(
            limits(Level::Normal, 2),
            Limits {
                total: 2,
                background: 2
            }
        );
        assert_eq!(
            limits(Level::Reduced, 2),
            Limits {
                total: 2,
                background: 1
            }
        );
        assert_eq!(
            limits(Level::Reduced, 1),
            Limits {
                total: 1,
                background: 0
            }
        );
        assert_eq!(
            limits(Level::Paused, 4),
            Limits {
                total: 1,
                background: 0
            }
        );
        assert_eq!(limits(Level::Paused, 0).total, 1);
    }

    #[test]
    fn cpu_time_formats_parse() {
        assert_eq!(parse_cpu_time("0:00.12"), Some(0.12));
        assert_eq!(parse_cpu_time("  1:02.50 "), Some(62.5));
        assert_eq!(parse_cpu_time("1:02:03"), Some(3723.0));
        assert_eq!(parse_cpu_time("2-01:00:00"), Some(2.0 * 86_400.0 + 3600.0));
        assert_eq!(parse_cpu_time("nonsense"), None);
        assert_eq!(parse_cpu_time(""), None);
        assert!(cpu_seconds(std::process::id()).is_some());
        assert_eq!(cpu_seconds(u32::MAX - 1), None);
    }

    #[test]
    fn fake_probe_round_trips() {
        let f = FakeProbe::default();
        f.update(|s| s.swap_used_mib = 7);
        assert_eq!(f.read().swap_used_mib, 7);
        f.set(Signals::default());
        assert_eq!(f.read(), Signals::default());
    }
}
