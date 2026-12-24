use deskroost_proto::{DriveSample, Millis, NetSample, Sample, SensorSample};

#[derive(Default)]
struct Mean {
    sum: f64,
    count: u32,
}

impl Mean {
    fn add(&mut self, value: Option<f64>) {
        if let Some(v) = value {
            self.sum += v;
            self.count += 1;
        }
    }
    fn get(&self) -> Option<f64> {
        (self.count > 0).then(|| self.sum / f64::from(self.count))
    }
    /// Two decimals: more would only be stored noise.
    fn percent(&self) -> Option<f32> {
        self.get().map(|v| round(v as f32))
    }
    fn bytes(&self) -> Option<u64> {
        self.get().map(|v| v.round() as u64)
    }
}

pub fn round(v: f32) -> f32 {
    (v * 100.0).round() / 100.0
}

fn add_sensors(means: &mut Vec<(String, Mean)>, sensors: &[SensorSample]) {
    for s in sensors {
        let known = means.iter().position(|(name, _)| *name == s.name);
        let at = known.unwrap_or_else(|| {
            means.push((s.name.clone(), Mean::default()));
            means.len() - 1
        });
        means[at].1.add(Some(f64::from(s.value)));
    }
}

fn finish_sensors(means: Vec<(String, Mean)>) -> Vec<SensorSample> {
    means
        .into_iter()
        .filter_map(|(name, mean)| {
            Some(SensorSample {
                name,
                value: mean.get()? as f32,
            })
        })
        .collect()
}

/// Averages readings and rates, ignoring missing values. Sizes, counters and flags that are not
/// rates keep their latest value.
#[derive(Default)]
pub struct Average {
    last: Option<Sample>,
    cpu: Mean,
    cores: Vec<Mean>,
    load: Mean,
    temp: Mean,
    mem: Mean,
    swap: Mean,
    gpu: Mean,
    drives: Vec<(DriveSample, [Mean; 3])>,
    nets: Vec<(NetSample, [Mean; 2])>,
    temps: Vec<(String, Mean)>,
    fans: Vec<(String, Mean)>,
}

impl Average {
    pub fn add(&mut self, s: Sample) {
        self.cpu.add(s.cpu_percent.map(f64::from));
        if self.cores.len() < s.cores_percent.len() {
            self.cores.resize_with(s.cores_percent.len(), Mean::default);
        }
        for (mean, core) in self.cores.iter_mut().zip(&s.cores_percent) {
            mean.add(Some(f64::from(*core)));
        }
        self.load.add(s.load1.map(f64::from));
        self.temp.add(s.cpu_temp_c.map(f64::from));
        self.mem.add(Some(s.mem_available as f64));
        self.swap.add(Some(s.swap_used as f64));
        self.gpu.add(s.gpu_percent.map(f64::from));
        for d in &s.drives {
            let known = self
                .drives
                .iter()
                .position(|(o, _)| o.mount == d.mount && o.device == d.device);
            let at = known.unwrap_or_else(|| {
                self.drives.push((d.clone(), Default::default()));
                self.drives.len() - 1
            });
            let (latest, [available, read, write]) = &mut self.drives[at];
            latest.total = d.total;
            available.add(Some(d.available as f64));
            read.add(d.read_bps.map(|v| v as f64));
            write.add(d.write_bps.map(|v| v as f64));
        }
        for n in &s.nets {
            let known = self.nets.iter().position(|(o, _)| o.name == n.name);
            let at = known.unwrap_or_else(|| {
                self.nets.push((n.clone(), Default::default()));
                self.nets.len() - 1
            });
            let (latest, [rx, tx]) = &mut self.nets[at];
            if known.is_some() {
                *latest = n.clone();
            }
            rx.add(n.rx_bps.map(|v| v as f64));
            tx.add(n.tx_bps.map(|v| v as f64));
        }
        add_sensors(&mut self.temps, &s.temps);
        add_sensors(&mut self.fans, &s.fans);
        self.last = Some(s);
    }

    /// `None` when nothing was added.
    pub fn finish(self, at: Millis) -> Option<Sample> {
        let last = self.last?;
        Some(Sample {
            at,
            cpu_percent: self.cpu.percent(),
            cores_percent: self.cores.iter().filter_map(Mean::percent).collect(),
            load1: self.load.percent(),
            cpu_temp_c: self.temp.percent(),
            mem_total: last.mem_total,
            mem_available: self.mem.bytes().unwrap_or(last.mem_available),
            swap_total: last.swap_total,
            swap_used: self.swap.bytes().unwrap_or(last.swap_used),
            gpu_percent: self.gpu.percent(),
            drives: self
                .drives
                .into_iter()
                .map(|(d, [available, read, write])| DriveSample {
                    available: available.bytes().unwrap_or(d.available),
                    read_bps: read.bytes(),
                    write_bps: write.bytes(),
                    ..d
                })
                .collect(),
            nets: self
                .nets
                .into_iter()
                .map(|(n, [rx, tx])| NetSample {
                    rx_bps: rx.bytes(),
                    tx_bps: tx.bytes(),
                    ..n
                })
                .collect(),
            temps: finish_sensors(self.temps),
            fans: finish_sensors(self.fans),
        })
    }
}
