use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

#[derive(Debug, Clone, Copy, Default)]
struct CpuRaw {
    user: u64,
    nice: u64,
    system: u64,
    idle: u64,
    iowait: u64,
    irq: u64,
    softirq: u64,
    steal: u64,
}

impl CpuRaw {
    fn total(&self) -> u64 {
        self.user
            + self.nice
            + self.system
            + self.idle
            + self.iowait
            + self.irq
            + self.softirq
            + self.steal
    }
    fn work(&self) -> u64 {
        self.total() - self.idle - self.iowait
    }
}

/// A single point-in-time sample of system metrics.
#[derive(Debug, Clone, Copy, Default)]
pub struct Sample {
    pub cpu_usage: f32,
    pub mem_usage: f32,
    pub net_rx_rate: f32,
    pub net_tx_rate: f32,
    pub io_read_rate: f32,
    pub io_write_rate: f32,
}

/// Collects system metrics by reading from `/proc` files.
///
/// Holds open file handles and delta state so that each call to
/// [`sample()`](SystemSampler::sample) returns rates computed from
/// the difference since the previous call.
pub struct SystemSampler {
    interval_sec: f32,
    net_source: Option<String>,
    io_source: Option<String>,
    last_cpu: CpuRaw,
    last_net: (u64, u64),
    last_io: (u64, u64),
    file_stat: File,
    file_mem: File,
    file_net: File,
    file_io: File,
    read_buffer: String,
}

impl SystemSampler {
    pub fn new(interval_ms: u64, net_source: &Option<String>, io_source: &Option<String>) -> Self {
        let io_source = match io_source {
            Some(_) => io_source.clone(),
            None => detect_home_disk(),
        };

        let mut file_stat = File::open("/proc/stat").expect("Failed to open /proc/stat");
        let file_mem = File::open("/proc/meminfo").expect("Failed to open /proc/meminfo");
        let mut file_net = File::open("/proc/net/dev").expect("Failed to open /proc/net/dev");
        let mut file_io = File::open("/proc/diskstats").expect("Failed to open /proc/diskstats");

        let mut buf = String::with_capacity(4096);

        read_to_buffer(&mut file_stat, &mut buf);
        let initial_cpu = parse_cpu_stat(&buf);
        read_to_buffer(&mut file_net, &mut buf);
        let initial_net = parse_net_dev(&buf, net_source);
        read_to_buffer(&mut file_io, &mut buf);
        let initial_io = parse_disk_io(&buf, &io_source);

        SystemSampler {
            interval_sec: interval_ms as f32 / 1000.0,
            net_source: net_source.clone(),
            io_source,
            last_cpu: initial_cpu,
            last_net: initial_net,
            last_io: initial_io,
            file_stat,
            file_mem,
            file_net,
            file_io,
            read_buffer: buf,
        }
    }

    /// Read all sources and return the latest [`Sample`].
    pub fn sample(&mut self) -> Sample {
        // CPU
        read_to_buffer(&mut self.file_stat, &mut self.read_buffer);
        let current_cpu = parse_cpu_stat(&self.read_buffer);
        let diff_total = current_cpu.total().saturating_sub(self.last_cpu.total());
        let cpu_usage = if diff_total == 0 {
            0.0
        } else {
            (current_cpu.work().saturating_sub(self.last_cpu.work()) as f32
                / diff_total as f32)
                * 100.0
        };
        self.last_cpu = current_cpu;

        // Memory
        read_to_buffer(&mut self.file_mem, &mut self.read_buffer);
        let (total_m, avail_m) = parse_mem_info(&self.read_buffer);
        let mem_usage = if total_m > 0 {
            (total_m.saturating_sub(avail_m) as f32 / total_m as f32) * 100.0
        } else {
            0.0
        };

        // Network
        read_to_buffer(&mut self.file_net, &mut self.read_buffer);
        let (rx, tx) = parse_net_dev(&self.read_buffer, &self.net_source);
        let net_rx_rate = (rx.saturating_sub(self.last_net.0) as f32) / self.interval_sec;
        let net_tx_rate = (tx.saturating_sub(self.last_net.1) as f32) / self.interval_sec;
        self.last_net = (rx, tx);

        // Disk IO
        read_to_buffer(&mut self.file_io, &mut self.read_buffer);
        let (rb, wb) = parse_disk_io(&self.read_buffer, &self.io_source);
        let io_read_rate = (rb.saturating_sub(self.last_io.0) as f32) / self.interval_sec;
        let io_write_rate = (wb.saturating_sub(self.last_io.1) as f32) / self.interval_sec;
        self.last_io = (rb, wb);

        Sample {
            cpu_usage,
            mem_usage,
            net_rx_rate,
            net_tx_rate,
            io_read_rate,
            io_write_rate,
        }
    }
}

/// Auto-detect the diskstats device name backing the home directory.
///
/// Reads `/proc/self/mountinfo` to find the mount source for `/home`
/// (falling back to `/`), resolves it to the real block device path,
/// then matches the basename against `/proc/diskstats`.
fn detect_home_disk() -> Option<String> {
    let mountinfo = fs::read_to_string("/proc/self/mountinfo").ok()?;

    // mountinfo format:
    //   mount_id parent_id major:minor root mount_point opts ... - fstype source super_opts
    // Find mount source for /home first, then / as fallback.
    let mut root_source = None;
    let mut home_source = None;
    for line in mountinfo.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        // mount_point is field 4 (0-indexed), source is after the "-" separator
        if fields.len() < 6 {
            continue;
        }
        let mount_point = fields[4];
        if let Some(dash_pos) = fields.iter().position(|&f| f == "-")
            && dash_pos + 2 < fields.len()
        {
            let source = fields[dash_pos + 2];
            if source.starts_with("/dev/") {
                if mount_point == "/home" {
                    home_source = Some(source.to_string());
                } else if mount_point == "/" {
                    root_source = Some(source.to_string());
                }
            }
        }
    }

    let dev_path = home_source.or(root_source)?;

    // Resolve symlinks (e.g. /dev/mapper/root -> /dev/dm-0)
    let resolved = fs::canonicalize(&dev_path)
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_else(|| {
            // Fallback: just use the basename of the original path
            Path::new(&dev_path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        });

    if resolved.is_empty() {
        return None;
    }

    // Verify it exists in /proc/diskstats
    if let Ok(diskstats) = fs::read_to_string("/proc/diskstats") {
        for line in diskstats.lines() {
            let p: Vec<&str> = line.split_whitespace().collect();
            if p.len() >= 3 && p[2] == resolved {
                return Some(resolved);
            }
        }
    }

    None
}

/// Get the default network source name (always "all" for multi-interface aggregation).
pub fn get_default_net_source() -> &'static str {
    "all"
}

/// Get the default IO (disk) device name by auto-detecting the home disk.
pub fn get_default_io_source() -> Option<String> {
    detect_home_disk()
}

/// Print available network interfaces and disk devices to stdout, with defaults highlighted.
pub fn list_system_sources() {
    let default_net = get_default_net_source();
    let default_io = get_default_io_source();

    println!("--- Available Network Interfaces ---");
    println!("  > {} (DEFAULT - monitors all interfaces)", default_net);
    if let Ok(content) = fs::read_to_string("/proc/net/dev") {
        for line in content.lines().skip(2) {
            if let Some((name, _)) = line.split_once(':') {
                let name = name.trim();
                if name != "lo" {
                    println!("  > {}", name);
                }
            }
        }
    }
    println!("\n--- Available Disks (IO) --- (use name with -i)");
    if let Ok(content) = fs::read_to_string("/proc/diskstats") {
        let mut found_default = false;
        for line in content.lines() {
            let p: Vec<&str> = line.split_whitespace().collect();
            if p.len() >= 14 {
                let name = p[2];
                let reads: u64 = p[5].parse().unwrap_or(0);
                let writes: u64 = p[9].parse().unwrap_or(0);
                if reads > 0 || writes > 0 {
                    let is_default = default_io.as_ref().map(|d| d == name).unwrap_or(false);
                    let marker = if is_default {
                        found_default = true;
                        " (DEFAULT)"
                    } else {
                        ""
                    };
                    println!(
                        "  > {:<16} reads: {:>10}  writes: {:>10}{}",
                        name,
                        reads * 512,
                        writes * 512,
                        marker
                    );
                }
            }
        }
        if !found_default {
            if let Some(default) = default_io {
                println!("  (auto-detected default: {})", default);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Internal helpers
// ---------------------------------------------------------------------------

fn read_to_buffer(file: &mut File, buffer: &mut String) {
    buffer.clear();
    file.seek(SeekFrom::Start(0)).ok();
    file.read_to_string(buffer).ok();
}

fn parse_cpu_stat(content: &str) -> CpuRaw {
    if let Some(line) = content.lines().next() {
        let p: Vec<&str> = line.split_whitespace().skip(1).collect();
        if p.len() >= 8 {
            return CpuRaw {
                user: p[0].parse().unwrap_or(0),
                nice: p[1].parse().unwrap_or(0),
                system: p[2].parse().unwrap_or(0),
                idle: p[3].parse().unwrap_or(0),
                iowait: p[4].parse().unwrap_or(0),
                irq: p[5].parse().unwrap_or(0),
                softirq: p[6].parse().unwrap_or(0),
                steal: p[7].parse().unwrap_or(0),
            };
        }
    }
    CpuRaw::default()
}

fn parse_mem_info(content: &str) -> (u64, u64) {
    let (mut t, mut a) = (0, 0);
    for line in content.lines() {
        if line.starts_with("MemTotal:") {
            t = line
                .split_whitespace()
                .nth(1)
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
        } else if line.starts_with("MemAvailable:") {
            a = line
                .split_whitespace()
                .nth(1)
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
        }
    }
    (t, a)
}

fn parse_net_dev(content: &str, target: &Option<String>) -> (u64, u64) {
    let (mut rx, mut tx) = (0, 0);
    for line in content.lines().skip(2) {
        if let Some((name, stats)) = line.split_once(':')
            && target.as_ref().is_none_or(|s| name.trim() == s)
        {
            let p: Vec<&str> = stats.split_whitespace().collect();
            if p.len() >= 9 {
                rx += p[0].parse::<u64>().unwrap_or(0);
                tx += p[8].parse::<u64>().unwrap_or(0);
            }
        }
    }
    (rx, tx)
}

fn parse_disk_io(content: &str, target: &Option<String>) -> (u64, u64) {
    for line in content.lines() {
        let p: Vec<&str> = line.split_whitespace().collect();
        if p.len() >= 14 && target.as_ref().is_none_or(|t| p[2].contains(t)) {
            return (
                p[5].parse::<u64>().unwrap_or(0) * 512,
                p[9].parse::<u64>().unwrap_or(0) * 512,
            );
        }
    }
    (0, 0)
}
