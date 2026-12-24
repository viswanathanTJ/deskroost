//! CPU, memory, load, temperature and GPU readings.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::files::{entries, number, read};

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CpuTimes {
    pub busy: u64,
    pub idle: u64,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct CpuReading {
    pub all: CpuTimes,
    /// Kernel core number and its times. Offline cores are absent.
    pub cores: Vec<(u32, CpuTimes)>,
}

pub fn parse_cpu(text: &str) -> Option<CpuReading> {
    let mut all = None;
    let mut cores = Vec::new();
    for line in text.lines().take_while(|l| l.starts_with("cpu")) {
        let mut fields = line.split_ascii_whitespace();
        let name = fields.next()?;
        // user nice system idle iowait irq softirq steal. Guest time is already part of user.
        let mut t = [0u64; 8];
        for (slot, field) in t.iter_mut().zip(fields) {
            *slot = field.parse().ok()?;
        }
        let times = CpuTimes {
            busy: t[0] + t[1] + t[2] + t[5] + t[6] + t[7],
            idle: t[3] + t[4],
        };
        match name.strip_prefix("cpu")? {
            "" => all = Some(times),
            n => cores.push((n.parse().ok()?, times)),
        }
    }
    Some(CpuReading { all: all?, cores })
}

pub fn busy_percent(prev: CpuTimes, now: CpuTimes) -> Option<f32> {
    let busy = now.busy.checked_sub(prev.busy)?;
    let idle = now.idle.checked_sub(prev.idle)?;
    let total = busy + idle;
    (total > 0).then(|| (busy as f64 * 100.0 / total as f64) as f32)
}

/// Empty unless every core has a rate: the contract has no way to mark a single core as unknown.
pub fn core_percents(prev: &CpuReading, now: &CpuReading) -> Vec<f32> {
    if prev.cores.len() != now.cores.len() {
        return Vec::new();
    }
    prev.cores
        .iter()
        .zip(&now.cores)
        .map(|(p, n)| (p.0 == n.0).then(|| busy_percent(p.1, n.1)).flatten())
        .collect::<Option<_>>()
        .unwrap_or_default()
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Memory {
    pub total: u64,
    pub available: u64,
    pub swap_total: u64,
    pub swap_used: u64,
}

pub fn parse_meminfo(text: &str) -> Result<Memory> {
    let field = |name: &str| -> Result<u64> {
        text.lines()
            .find_map(|l| l.strip_prefix(name)?.strip_prefix(':'))
            .and_then(|v| v.split_ascii_whitespace().next()?.parse::<u64>().ok())
            .map(|kib| kib * 1024)
            .with_context(|| format!("meminfo has no {name}"))
    };
    let swap_total = field("SwapTotal")?;
    Ok(Memory {
        total: field("MemTotal")?,
        available: field("MemAvailable")?,
        swap_total,
        swap_used: swap_total.saturating_sub(field("SwapFree")?),
    })
}

pub fn parse_load1(text: &str) -> Option<f32> {
    text.split_ascii_whitespace().next()?.parse().ok()
}

/// Files holding the CPU temperature in thousandths of a degree. More than one on a PC with
/// several CPU packages.
pub fn find_cpu_temp(sys: &Path) -> Vec<PathBuf> {
    let mut best: Option<(u8, Vec<PathBuf>)> = None;
    let mut offer = |rank: u8, path: PathBuf| match &mut best {
        Some((r, paths)) if *r == rank => paths.push(path),
        Some((r, _)) if *r < rank => {}
        _ => best = Some((rank, vec![path])),
    };
    for chip in entries(&sys.join("class/hwmon")) {
        let Ok(name) = read(&chip.join("name")) else {
            continue;
        };
        let name = name.trim();
        if !matches!(name, "coretemp" | "k10temp" | "zenpower" | "cpu_thermal") {
            continue;
        }
        for file in entries(&chip) {
            let Some(stem) = file
                .file_name()
                .and_then(|f| f.to_str())
                .and_then(|f| f.strip_suffix("_input"))
                .filter(|f| f.starts_with("temp"))
            else {
                continue;
            };
            let label = read(&chip.join(format!("{stem}_label"))).unwrap_or_default();
            let label = label.trim();
            if label.starts_with("Package id") || label == "Tctl" {
                offer(0, file);
            } else if label == "Tdie" {
                offer(1, file);
            } else if stem == "temp1" {
                offer(2, file);
            }
        }
    }
    for zone in entries(&sys.join("class/thermal")) {
        let kind = read(&zone.join("type")).unwrap_or_default();
        if matches!(kind.trim(), "x86_pkg_temp" | "cpu-thermal" | "cpu_thermal") {
            offer(3, zone.join("temp"));
        }
    }
    best.map(|b| b.1).unwrap_or_default()
}

/// A sensor worth showing.
#[derive(Debug, Clone, PartialEq)]
pub struct Sensor {
    pub name: String,
    pub file: PathBuf,
}

/// Temperatures and fans under names that a person knows. The processor has its own reading, and
/// sensors nobody can name are left out.
pub fn find_sensors(sys: &Path) -> (Vec<Sensor>, Vec<Sensor>) {
    let (mut temps, mut fans) = (Vec::<Sensor>::new(), Vec::<Sensor>::new());
    for chip in entries(&sys.join("class/hwmon")) {
        let chip_name = read(&chip.join("name")).unwrap_or_default();
        let chip_name = chip_name.trim();
        for file in entries(&chip) {
            let Some(stem) = file
                .file_name()
                .and_then(|f| f.to_str())
                .and_then(|f| f.strip_suffix("_input"))
            else {
                continue;
            };
            let label = read(&chip.join(format!("{stem}_label"))).unwrap_or_default();
            let label = label.trim();
            if stem.starts_with("fan") {
                let name = if label.is_empty() { "Fan" } else { label };
                fans.push(Sensor {
                    name: name.to_owned(),
                    file,
                });
                continue;
            }
            if !stem.starts_with("temp") {
                continue;
            }
            let first = stem == "temp1";
            let name = match (chip_name, label) {
                ("nvme", "Composite") => "Drive (NVMe)",
                ("drivetemp", _) if first => "Drive",
                ("amdgpu" | "nouveau" | "radeon" | "xe" | "i915", "edge" | "pkg" | "") if first => {
                    "Graphics"
                }
                ("amdgpu", "junction") => "Graphics, hottest spot",
                ("amdgpu", "mem") => "Graphics memory",
                (c, _) if first && c.starts_with("BAT") => "Battery",
                (c, _)
                    if first
                        && (c.starts_with("iwlwifi")
                            || c.starts_with("mt7")
                            || c.starts_with("ath")) =>
                {
                    "Wi-Fi"
                }
                (_, "SODIMM" | "DIMM") => "Memory",
                (c, _) if first && (c == "spd5118" || c == "jc42") => "Memory",
                _ => continue,
            };
            temps.push(Sensor {
                name: name.to_owned(),
                file,
            });
        }
    }
    // Two drivers of one maker can report the same fans, and only one of them knows their names.
    if fans.iter().any(|f| f.name != "Fan") {
        fans.retain(|f| f.name != "Fan");
    }
    for list in [&mut temps, &mut fans] {
        for i in 0..list.len() {
            let name = list[i].name.clone();
            let same: Vec<usize> = (0..list.len()).filter(|j| list[*j].name == name).collect();
            if same.len() > 1 {
                for (n, j) in same.into_iter().enumerate() {
                    list[j].name = format!("{name} {}", n + 1);
                }
            }
        }
    }
    (temps, fans)
}

pub fn read_temp(paths: &[PathBuf]) -> Option<f32> {
    paths
        .iter()
        .filter_map(|p| number::<i64>(p))
        .map(|milli| milli as f32 / 1000.0)
        .filter(|c| (1.0..150.0).contains(c))
        .reduce(f32::max)
}

/// Device folders of graphics cards whose driver reports how busy they are.
pub fn find_gpus(sys: &Path) -> Vec<PathBuf> {
    entries(&sys.join("class/drm"))
        .into_iter()
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_prefix("card"))
                .is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()))
        })
        .map(|p| p.join("device"))
        .filter(|p| p.join("gpu_busy_percent").exists())
        .collect()
}

/// The busiest card. A sleeping card is skipped, because reading it can wake it.
pub fn read_gpu(devices: &[PathBuf]) -> Option<f32> {
    devices
        .iter()
        .filter(|d| !read(&d.join("power/runtime_status")).is_ok_and(|s| s.trim() == "suspended"))
        .filter_map(|d| number::<f32>(&d.join("gpu_busy_percent")))
        .filter(|p| (0.0..=100.0).contains(p))
        .reduce(f32::max)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::files::testing::Tree;

    const STAT: &str = "cpu  100 10 50 800 40 5 5 0 30 0\n\
                        cpu0 60 5 25 400 20 3 2 0 30 0\n\
                        cpu2 40 5 25 400 20 2 3 0 0 0\n\
                        intr 5 1\n";

    #[test]
    fn cpu_counts_iowait_as_idle_and_guest_once() {
        let r = parse_cpu(STAT).unwrap();
        assert_eq!(
            r.all,
            CpuTimes {
                busy: 170,
                idle: 840
            }
        );
        assert_eq!(r.cores.iter().map(|c| c.0).collect::<Vec<_>>(), [0, 2]);
        assert!(parse_cpu("cpu  1 2 x").is_none());
        assert!(parse_cpu("").is_none());
    }

    #[test]
    fn cpu_percent_needs_forward_counters() {
        let t = |busy, idle| CpuTimes { busy, idle };
        assert_eq!(busy_percent(t(10, 10), t(35, 85)), Some(25.0));
        assert_eq!(busy_percent(t(10, 10), t(9, 90)), None);
        assert_eq!(busy_percent(t(10, 10), t(90, 9)), None);
        assert_eq!(busy_percent(t(10, 10), t(10, 10)), None);
    }

    #[test]
    fn a_core_going_offline_does_not_shift_the_others() {
        let before = parse_cpu(STAT).unwrap();
        let mut after = before.clone();
        after.cores[1].0 = 3;
        assert!(core_percents(&before, &after).is_empty());
        after.cores.pop();
        assert!(core_percents(&before, &after).is_empty());
    }

    #[test]
    fn memory_uses_available_and_adds_all_swap() {
        let m = parse_meminfo(
            "MemTotal: 1000 kB\nMemFree: 10 kB\nMemAvailable: 400 kB\n\
             SwapCached: 7 kB\nSwapTotal: 300 kB\nSwapFree: 100 kB\n",
        )
        .unwrap();
        assert_eq!(m.total - m.available, 600 * 1024);
        assert_eq!(m.swap_used, 200 * 1024);
        assert!(parse_meminfo("MemTotal: 1 kB\n").is_err());
    }

    #[test]
    fn intel_package_wins_over_cores_and_other_chips() {
        let t = Tree::new();
        t.file("class/hwmon/hwmon0/name", "nvme\n");
        t.file("class/hwmon/hwmon0/temp1_input", "90000\n");
        t.file("class/hwmon/hwmon3/name", "coretemp\n");
        t.file("class/hwmon/hwmon3/temp1_label", "Package id 0\n");
        t.file("class/hwmon/hwmon3/temp1_input", "61000\n");
        t.file("class/hwmon/hwmon3/temp2_label", "Core 0\n");
        t.file("class/hwmon/hwmon3/temp2_input", "75000\n");
        t.file("class/thermal/thermal_zone0/type", "x86_pkg_temp\n");
        t.file("class/thermal/thermal_zone0/temp", "60000\n");
        assert_eq!(read_temp(&find_cpu_temp(t.path())), Some(61.0));
    }

    #[test]
    fn amd_tctl_then_thermal_zone_then_nothing() {
        let t = Tree::new();
        assert_eq!(read_temp(&find_cpu_temp(t.path())), None);
        t.file("class/thermal/thermal_zone1/type", "acpitz\n");
        t.file("class/thermal/thermal_zone1/temp", "27800\n");
        assert_eq!(read_temp(&find_cpu_temp(t.path())), None);
        t.file("class/thermal/thermal_zone2/type", "x86_pkg_temp\n");
        t.file("class/thermal/thermal_zone2/temp", "50000\n");
        assert_eq!(read_temp(&find_cpu_temp(t.path())), Some(50.0));
        t.file("class/hwmon/hwmon1/name", "k10temp\n");
        t.file("class/hwmon/hwmon1/temp3_label", "Tccd1\n");
        t.file("class/hwmon/hwmon1/temp3_input", "80000\n");
        t.file("class/hwmon/hwmon1/temp1_label", "Tctl\n");
        t.file("class/hwmon/hwmon1/temp1_input", "55125\n");
        assert_eq!(read_temp(&find_cpu_temp(t.path())), Some(55.125));
    }

    #[test]
    fn sensors_have_names_a_person_knows() {
        let t = Tree::new();
        for (file, text) in [
            ("0/name", "nvme"),
            ("0/temp1_label", "Composite"),
            ("0/temp1_input", "47850"),
            ("0/temp2_label", "Sensor 1"),
            ("0/temp2_input", "47850"),
            ("1/name", "nvme"),
            ("1/temp1_label", "Composite"),
            ("1/temp1_input", "50000"),
            ("5/name", "dell_ddv"),
            ("5/temp1_label", "CPU"),
            ("5/temp1_input", "77000"),
            ("5/temp2_label", "SODIMM"),
            ("5/temp2_input", "61000"),
            ("5/fan1_label", "CPU Fan"),
            ("5/fan1_input", "5016"),
            ("6/name", "dell_smm"),
            ("6/temp1_input", "77000"),
            ("6/fan1_input", "5016"),
            ("8/name", "mt7921_phy0"),
            ("8/temp1_input", "69000"),
        ] {
            t.file(&format!("class/hwmon/hwmon{file}"), text);
        }
        let (temps, fans) = find_sensors(t.path());
        let names = |s: &[Sensor]| s.iter().map(|s| s.name.clone()).collect::<Vec<_>>();
        assert_eq!(
            names(&temps),
            ["Drive (NVMe) 1", "Drive (NVMe) 2", "Memory", "Wi-Fi"]
        );
        assert_eq!(names(&fans), ["CPU Fan"]);
    }

    #[test]
    fn gpu_skips_sleeping_cards_and_cards_without_a_reading() {
        let t = Tree::new();
        t.file("class/drm/card0/device/vendor", "0x8086\n");
        assert_eq!(read_gpu(&find_gpus(t.path())), None);
        t.file("class/drm/card1/device/gpu_busy_percent", "37\n");
        t.file("class/drm/card2/device/gpu_busy_percent", "99\n");
        t.file("class/drm/card2/device/power/runtime_status", "suspended\n");
        t.file("class/drm/card1-DP-1/device/gpu_busy_percent", "88\n");
        assert_eq!(read_gpu(&find_gpus(t.path())), Some(37.0));
    }
}
