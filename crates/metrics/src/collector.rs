//! Turns kernel counters into samples. Clocks are passed in, so tests control time.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use deskroost_proto::{DriveSample, Millis, NetSample, Sample, SensorSample};

use crate::drives::{Drive, SpaceProber, parse_diskstats, real_drives};
use crate::files::{number, read};
use crate::nets::{Interface, read_interfaces};
use crate::system::{
    CpuReading, Sensor, busy_percent, core_percents, find_cpu_temp, find_gpus, find_sensors,
    parse_cpu, parse_load1, parse_meminfo, read_gpu, read_temp,
};

/// Two clocks that ignore changes of the wall clock. Only the second runs while the PC sleeps.
#[derive(Debug, Clone, Copy)]
pub struct Moment {
    pub awake: Instant,
    pub since_boot: Duration,
}

impl Moment {
    pub fn now() -> Self {
        let mut t = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: `t` is valid for writing. The clock exists since Linux 2.6.39.
        unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut t) };
        Self {
            awake: Instant::now(),
            since_boot: Duration::new(t.tv_sec.unsigned_abs(), t.tv_nsec.unsigned_abs() as u32),
        }
    }

    /// Seconds usable for rates. `None` across a suspend: drivers may reset or replay counters.
    fn seconds_since(&self, earlier: &Moment) -> Option<f64> {
        let awake = self.awake.checked_duration_since(earlier.awake)?;
        let total = self.since_boot.checked_sub(earlier.since_boot)?;
        let slept = total.saturating_sub(awake);
        (slept < Duration::from_secs(1) && !awake.is_zero()).then_some(awake.as_secs_f64())
    }
}

struct Previous {
    moment: Moment,
    cpu: Option<CpuReading>,
    /// Kernel block name, bytes read, bytes written.
    disks: Vec<(String, u64, u64)>,
    nets: Vec<Interface>,
}

pub struct Collector {
    proc_root: PathBuf,
    sys_root: PathBuf,
    previous: Option<Previous>,
    mounts: String,
    drives: Vec<Drive>,
    space: SpaceProber,
    temps: Vec<PathBuf>,
    sensors: (Vec<Sensor>, Vec<Sensor>),
    gpus: Vec<PathBuf>,
    searched: Option<Instant>,
}

/// Sensors can appear late, for example when a driver loads.
const SEARCH_EVERY: Duration = Duration::from_secs(60);
const FIRST_SPACE_LIMIT: Duration = Duration::from_millis(500);

fn rate(old: u64, new: u64, seconds: f64) -> Option<u64> {
    new.checked_sub(old)
        .map(|d| (d as f64 / seconds).round() as u64)
}

fn readings(
    sensors: &[Sensor],
    read: impl Fn(&Sensor) -> Option<f32>,
) -> impl Iterator<Item = SensorSample> {
    sensors.iter().filter_map(move |s| {
        Some(SensorSample {
            name: s.name.clone(),
            value: read(s)?,
        })
    })
}

impl Collector {
    pub fn new(proc_root: PathBuf, sys_root: PathBuf) -> Self {
        Self {
            proc_root,
            sys_root,
            previous: None,
            mounts: String::new(),
            drives: Vec::new(),
            space: SpaceProber::new(),
            temps: Vec::new(),
            sensors: Default::default(),
            gpus: Vec::new(),
            searched: None,
        }
    }

    /// Waits a moment for free space, so that the drives are not missing at first.
    pub fn first_sample(&mut self, at: Millis, moment: Moment) -> Result<Sample> {
        self.find_drives()?;
        self.space.refresh(&self.drives, moment.awake);
        self.space.settle(FIRST_SPACE_LIMIT);
        self.sample(at, moment)
    }

    fn find_drives(&mut self) -> Result<()> {
        let mounts = read(&self.proc_root.join("self/mountinfo")).context("mountinfo")?;
        if mounts != self.mounts {
            self.drives = real_drives(&mounts, &self.sys_root);
            self.mounts = mounts;
        }
        Ok(())
    }

    /// Fails only without memory or mount data, which the contract cannot leave out.
    pub fn sample(&mut self, at: Millis, moment: Moment) -> Result<Sample> {
        let proc_file = |name: &str| {
            read(&self.proc_root.join(name)).with_context(|| format!("cannot read {name}"))
        };
        let memory = parse_meminfo(&proc_file("meminfo")?)?;
        let cpu = proc_file("stat").ok().and_then(|t| parse_cpu(&t));
        let load1 = proc_file("loadavg").ok().and_then(|t| parse_load1(&t));
        let diskstats = proc_file("diskstats").unwrap_or_default();
        let nets = read_interfaces(&proc_file("net/dev").unwrap_or_default(), &self.sys_root);
        self.find_drives()?;
        self.space.refresh(&self.drives, moment.awake);

        let mut cpu_temp_c = read_temp(&self.temps);
        let due = self
            .searched
            .is_none_or(|t| moment.awake.saturating_duration_since(t) >= SEARCH_EVERY);
        if due {
            self.searched = Some(moment.awake);
            self.gpus = find_gpus(&self.sys_root);
            self.sensors = find_sensors(&self.sys_root);
            if cpu_temp_c.is_none() {
                self.temps = find_cpu_temp(&self.sys_root);
                cpu_temp_c = read_temp(&self.temps);
            }
        }

        let degrees = |s: &Sensor| read_temp(std::slice::from_ref(&s.file));
        let temps = cpu_temp_c
            .map(|value| SensorSample {
                name: "Processor".into(),
                value,
            })
            .into_iter()
            .chain(readings(&self.sensors.0, degrees))
            .collect();
        let fans = readings(&self.sensors.1, |s| number(&s.file)).collect();

        let previous = self.previous.take();
        let since = previous
            .as_ref()
            .and_then(|p| Some((p, moment.seconds_since(&p.moment)?)));
        let (cpu_percent, cores_percent) = match (since.and_then(|s| s.0.cpu.as_ref()), &cpu) {
            (Some(old), Some(new)) => (busy_percent(old.all, new.all), core_percents(old, new)),
            _ => (None, Vec::new()),
        };

        let activity = parse_diskstats(&diskstats);
        let mut disks = Vec::with_capacity(self.drives.len());
        let mut drive_samples = Vec::with_capacity(self.drives.len());
        for d in &self.drives {
            let now = activity.get(d.block.as_str()).copied();
            let mut rates = (None, None);
            if let Some((read, written)) = now {
                if let Some((p, secs)) = since
                    && let Some(old) = p.disks.iter().find(|o| o.0 == d.block)
                {
                    rates = (rate(old.1, read, secs), rate(old.2, written, secs));
                }
                disks.push((d.block.clone(), read, written));
            }
            // Without a size there is nothing true to say: the contract has no "unknown" here.
            if let Some(space) = self.space.space(d) {
                drive_samples.push(DriveSample {
                    mount: d.mount.clone(),
                    device: d.source.clone(),
                    fs: d.fs.clone(),
                    total: space.total,
                    available: space.available,
                    read_bps: rates.0,
                    write_bps: rates.1,
                });
            }
        }

        let net_samples = nets
            .iter()
            .map(|n| {
                let old = since.and_then(|(p, secs)| {
                    let same = |o: &&Interface| o.name == n.name && o.index == n.index;
                    Some((p.nets.iter().find(same)?, secs))
                });
                NetSample {
                    name: n.name.clone(),
                    kind: n.kind,
                    up: n.up,
                    rx_bps: old.and_then(|(o, secs)| rate(o.rx, n.rx, secs)),
                    tx_bps: old.and_then(|(o, secs)| rate(o.tx, n.tx, secs)),
                    rx_total: n.rx,
                    tx_total: n.tx,
                }
            })
            .collect();

        self.previous = Some(Previous {
            moment,
            cpu,
            disks,
            nets,
        });
        Ok(Sample {
            at,
            cpu_percent,
            cores_percent,
            load1,
            cpu_temp_c,
            mem_total: memory.total,
            mem_available: memory.available,
            swap_total: memory.swap_total,
            swap_used: memory.swap_used,
            gpu_percent: read_gpu(&self.gpus),
            drives: drive_samples,
            nets: net_samples,
            temps,
            fans,
        })
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::files::testing::Tree;

    struct Pc {
        proc: Tree,
        sys: Tree,
        collector: Collector,
        start: Instant,
    }

    impl Pc {
        fn new() -> Self {
            let (proc, sys) = (Tree::new(), Tree::new());
            proc.file("loadavg", "1.50 1 1 1/2 3\n");
            proc.file(
                "meminfo",
                "MemTotal: 100 kB\nMemAvailable: 40 kB\nSwapTotal: 0 kB\nSwapFree: 0 kB\n",
            );
            // The mount point must exist for statvfs.
            proc.file(
                "self/mountinfo",
                "1 0 253:7 / / rw - ext4 /dev/mapper/v rw\n",
            );
            sys.link("dev/block/253:7", "../../devices/virtual/block/dm-7");
            sys.file("class/net/eth7/device/uevent", "");
            sys.file("class/net/eth7/type", "1");
            sys.file("class/net/eth7/ifindex", "2");
            let collector = Collector::new(proc.path().into(), sys.path().into());
            let pc = Self {
                proc,
                sys,
                collector,
                start: Instant::now(),
            };
            pc.counters(100, 100, 1000);
            pc
        }

        fn counters(&self, busy: u64, idle: u64, bytes: u64) {
            self.proc.file(
                "stat",
                format!("cpu {busy} 0 0 {idle}\ncpu0 {busy} 0 0 {idle}\n"),
            );
            self.proc.file(
                "net/dev",
                format!("eth7: {bytes} 0 0 0 0 0 0 0 {bytes} 0 0 0 0 0 0 0\n"),
            );
            let sectors = bytes / 2;
            self.proc.file(
                "diskstats",
                format!("253 7 dm-7 0 0 {sectors} 0 0 0 {sectors} 0 0 0 0\n259 0 disk 0 0 999999 0 0 0 9 0 0 0 0\n"),
            );
        }

        fn at(&mut self, awake: u64, slept: u64) -> Sample {
            let moment = Moment {
                awake: self.start + Duration::from_secs(awake),
                since_boot: Duration::from_secs(awake + slept),
            };
            self.collector.first_sample(0, moment).unwrap()
        }
    }

    fn rates(s: &Sample) -> [Option<u64>; 4] {
        let (d, n) = (&s.drives[0], &s.nets[0]);
        [d.read_bps, d.write_bps, n.rx_bps, n.tx_bps]
    }

    #[test]
    fn rates_use_the_real_elapsed_time() {
        let mut pc = Pc::new();
        let first = pc.at(0, 0);
        assert_eq!(first.cpu_percent, None);
        assert!(first.cores_percent.is_empty());
        assert_eq!(rates(&first), [None; 4]);
        assert_eq!((first.load1, first.nets[0].rx_total), (Some(1.5), 1000));
        assert_eq!((first.cpu_temp_c, first.gpu_percent), (None, None));

        pc.counters(125, 175, 9000);
        let s = pc.at(4, 0);
        assert_eq!((s.cpu_percent, s.cores_percent), (Some(25.0), vec![25.0]));
        assert_eq!(s.nets[0].rx_bps, Some(2000));
        // 4000 sectors of 512 bytes in 4 s, from the mapped device and not the disk below it.
        assert_eq!(s.drives[0].read_bps, Some(512_000));
    }

    #[test]
    fn counters_going_back_give_none_and_then_recover() {
        let mut pc = Pc::new();
        pc.at(0, 0);
        pc.counters(50, 50, 10);
        let s = pc.at(2, 0);
        assert_eq!((s.cpu_percent, rates(&s)), (None, [None; 4]));
        pc.counters(60, 60, 30);
        let s = pc.at(4, 0);
        assert_eq!((s.cpu_percent, s.nets[0].rx_bps), (Some(50.0), Some(10)));
    }

    #[test]
    fn suspend_drops_one_interval() {
        let mut pc = Pc::new();
        pc.at(0, 0);
        pc.counters(200, 200, 900_000);
        let s = pc.at(2, 3600);
        assert_eq!((s.cpu_percent, rates(&s)), (None, [None; 4]));
        pc.counters(210, 230, 900_200);
        let s = pc.at(4, 3600);
        assert_eq!((s.cpu_percent, s.nets[0].rx_bps), (Some(25.0), Some(100)));
    }

    #[test]
    fn a_replaced_interface_starts_over() {
        let mut pc = Pc::new();
        pc.at(0, 0);
        pc.sys.file("class/net/eth7/ifindex", "9");
        pc.counters(110, 110, 5_000_000);
        assert_eq!(pc.at(2, 0).nets[0].rx_bps, None);
    }

    #[test]
    fn memory_is_required_but_the_rest_is_optional() {
        let mut pc = Pc::new();
        for f in ["stat", "loadavg", "diskstats", "net/dev"] {
            pc.proc.remove(f);
        }
        let s = pc.at(0, 0);
        assert_eq!((s.mem_total, s.load1, s.nets.len()), (102_400, None, 0));
        pc.proc.remove("meminfo");
        let moment = Moment::now();
        assert!(pc.collector.sample(0, moment).is_err());
    }
}
