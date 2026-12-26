use serde::Serialize;
use sysinfo::{Disks, MemoryRefreshKind, Networks, System};

#[derive(Debug, Serialize)]
pub struct SysInfo {
    pub hostname: String,
    pub os: String,
    pub kernel: String,
    pub arch: String,
    pub uptime: u64,
    pub cpus: usize,
    pub host_cpu_percent: f64,
    pub cpu_per_core: Vec<f64>,
    pub total_mem: u64,
    pub used_mem: u64,
    pub available_mem: u64,
    pub total_swap: u64,
    pub used_swap: u64,
    pub load1: f64,
    pub load5: f64,
    pub load15: f64,
    pub disks: Vec<DiskInfo>,
    pub rx_bps: f64,
    pub tx_bps: f64,
    pub rx_total: u64,
    pub tx_total: u64,
}

#[derive(Debug, Serialize)]
pub struct DiskInfo {
    pub name: String,
    pub mount: String,
    pub fs: String,
    pub total: u64,
    pub available: u64,
    pub used: u64,
    pub percent: f64,
}

#[derive(Debug, Serialize)]
pub struct ProcInfo {
    pub pid: u32,
    pub name: String,
    pub cpu: f64,
    pub mem: u64,
    pub command: String,
    pub user: String,
    pub started: u64,
}

pub struct Sampler {
    sys: System,
    disks: Disks,
    networks: Networks,
    last_rx: u64,
    last_tx: u64,
    last_ts: std::time::Instant,
}

impl Sampler {
    pub fn new() -> Self {
        let mut sys = System::new();
        sys.refresh_memory_specifics(MemoryRefreshKind::everything());
        sys.refresh_cpu_usage();
        let disks = Disks::new_with_refreshed_list();
        let networks = Networks::new_with_refreshed_list();
        let (rx, tx) = nets_totals(&networks);
        Self {
            sys,
            disks,
            networks,
            last_rx: rx,
            last_tx: tx,
            last_ts: std::time::Instant::now(),
        }
    }

    pub fn sample(&mut self) -> SysInfo {
        self.sys.refresh_cpu_usage();
        self.sys
            .refresh_memory_specifics(MemoryRefreshKind::everything());
        self.disks.refresh();
        self.networks.refresh();

        let (rx, tx) = nets_totals(&self.networks);
        let elapsed = self.last_ts.elapsed().as_secs_f64().max(0.001);
        let rx_bps = rx.saturating_sub(self.last_rx) as f64 / elapsed;
        let tx_bps = tx.saturating_sub(self.last_tx) as f64 / elapsed;
        self.last_rx = rx;
        self.last_tx = tx;
        self.last_ts = std::time::Instant::now();

        let load = System::load_average();
        let cpus = self.sys.cpus();
        let cpu_per_core: Vec<f64> = cpus.iter().map(|c| c.cpu_usage() as f64).collect();
        let mut candidates: Vec<&sysinfo::Disk> = self
            .disks
            .list()
            .iter()
            .filter(|d| {
                let mp = d.mount_point().to_string_lossy();
                d.total_space() > 0
                    && !mp.starts_with("/snap")
                    && !mp.starts_with("/var/lib/docker")
                    && !mp.starts_with("/run")
                    && !d.file_system().to_string_lossy().contains("squashfs")
                    && !d.is_removable()
            })
            .collect();
        // Prefer the shortest mount path for each backing device+size so
        // overlay/bind duplicates of "/" collapse into a single entry.
        candidates.sort_by_key(|d| d.mount_point().to_string_lossy().len());
        let mut seen = std::collections::HashSet::new();
        let disks: Vec<DiskInfo> = candidates
            .into_iter()
            .filter(|d| seen.insert((d.name().to_string_lossy().to_string(), d.total_space())))
            .map(|d| {
                let total = d.total_space();
                let available = d.available_space();
                let used = total.saturating_sub(available);
                DiskInfo {
                    name: d.name().to_string_lossy().to_string(),
                    mount: d.mount_point().to_string_lossy().to_string(),
                    fs: d.file_system().to_string_lossy().to_string(),
                    total,
                    available,
                    used,
                    percent: if total > 0 {
                        used as f64 / total as f64 * 100.0
                    } else {
                        0.0
                    },
                }
            })
            .collect();

        SysInfo {
            hostname: System::host_name().unwrap_or_default(),
            os: System::long_os_version().unwrap_or_default(),
            kernel: System::kernel_version().unwrap_or_default(),
            arch: System::cpu_arch().unwrap_or_default(),
            uptime: System::uptime(),
            cpus: cpus.len(),
            host_cpu_percent: self.sys.global_cpu_usage() as f64,
            cpu_per_core,
            total_mem: self.sys.total_memory(),
            used_mem: self.sys.used_memory(),
            available_mem: self.sys.available_memory(),
            total_swap: self.sys.total_swap(),
            used_swap: self.sys.used_swap(),
            load1: load.one,
            load5: load.five,
            load15: load.fifteen,
            disks,
            rx_bps,
            tx_bps,
            rx_total: rx,
            tx_total: tx,
        }
    }

    pub fn processes(&mut self) -> Vec<ProcInfo> {
        // Refresh processes on demand so CPU% is the delta since the last
        // /api/processes call (the dashboard polls every 5s).
        self.sys.refresh_processes_specifics(
            sysinfo::ProcessesToUpdate::All,
            true,
            sysinfo::ProcessRefreshKind::new()
                .with_cpu()
                .with_memory()
                .with_user(sysinfo::UpdateKind::OnlyIfNotSet)
                .with_cmd(sysinfo::UpdateKind::OnlyIfNotSet),
        );
        let names = user_names();
        let mut procs: Vec<ProcInfo> = self
            .sys
            .processes()
            .values()
            // sysinfo also reports threads on Linux.
            .filter(|p| p.thread_kind().is_none())
            .map(|p| ProcInfo {
                pid: p.pid().as_u32(),
                name: p.name().to_string_lossy().to_string(),
                cpu: p.cpu_usage() as f64,
                mem: p.memory(),
                command: p
                    .cmd()
                    .iter()
                    .map(|c| c.to_string_lossy().to_string())
                    .collect::<Vec<_>>()
                    .join(" "),
                user: p
                    .user_id()
                    .map(|u| names.get(&**u).cloned().unwrap_or_else(|| u.to_string()))
                    .unwrap_or_default(),
                started: p.start_time(),
            })
            .collect();
        procs.sort_by(|a, b| b.cpu.partial_cmp(&a.cpu).unwrap_or(std::cmp::Ordering::Equal));
        // Keep the busiest by CPU, then the largest by memory among the rest.
        let mut rest = procs.split_off(procs.len().min(100));
        rest.sort_by(|a, b| b.mem.cmp(&a.mem));
        rest.truncate(50);
        procs.extend(rest);
        procs
    }

    #[allow(dead_code)]
    pub fn disks(&self) -> Vec<DiskInfo> {
        self.disks
            .list()
            .iter()
            .map(|d| {
                let total = d.total_space();
                let available = d.available_space();
                let used = total.saturating_sub(available);
                DiskInfo {
                    name: d.name().to_string_lossy().to_string(),
                    mount: d.mount_point().to_string_lossy().to_string(),
                    fs: d.file_system().to_string_lossy().to_string(),
                    total,
                    available,
                    used,
                    percent: if total > 0 {
                        used as f64 / total as f64 * 100.0
                    } else {
                        0.0
                    },
                }
            })
            .collect()
    }
}

fn user_names() -> std::collections::HashMap<u32, String> {
    std::fs::read_to_string("/etc/passwd")
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let mut f = l.split(':');
            let name = f.next()?;
            Some((f.nth(1)?.parse().ok()?, name.to_string()))
        })
        .collect()
}

fn nets_totals(networks: &Networks) -> (u64, u64) {
    let mut rx = 0u64;
    let mut tx = 0u64;
    for (name, data) in networks {
        if name == "lo" || name.starts_with("docker") || name.starts_with("veth") {
            continue;
        }
        rx = rx.saturating_add(data.total_received());
        tx = tx.saturating_add(data.total_transmitted());
    }
    (rx, tx)
}

pub async fn run(state: crate::model::config::State) {
    // Use a dedicated sampler for metrics, but also refresh the shared sampler
    // used by /api/system and /api/processes on the same cadence so their
    // snapshots (especially per-process CPU) stay meaningful.
    let mut sampler = Sampler::new();
    // First tick after a short delay so CPU percentages have a baseline.
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    let mut interval = tokio::time::interval(std::time::Duration::from_secs(
        state.cfg.monitor_interval_secs.max(1),
    ));
    let mut n = 0u64;
    loop {
        interval.tick().await;
        let info = sampler.sample();
        let m = crate::model::db::Metric {
            ts: chrono::Utc::now().timestamp(),
            cpu: info.host_cpu_percent,
            mem: if info.total_mem > 0 {
                info.used_mem as f64 / info.total_mem as f64 * 100.0
            } else {
                0.0
            },
            load1: info.load1,
            rx: info.rx_bps,
            tx: info.tx_bps,
        };
        let _ = state.db.insert_metric(&m);
        n += 1;
        if n % 60 == 0 {
            let _ = state.db.prune_metrics(state.cfg.monitor_retention);
        }
        let current = serde_json::json!({
            "cpu": info.host_cpu_percent,
            "mem": m.mem,
            "load1": info.load1,
            "rx_bps": info.rx_bps,
            "tx_bps": info.tx_bps,
            "ts": m.ts,
            "disks": info.disks,
            "uptime": info.uptime,
            "total_mem": info.total_mem,
            "used_mem": info.used_mem,
            "cpus": info.cpus,
        });
        crate::model::realtime::publish("metrics", current).await;
    }
}
