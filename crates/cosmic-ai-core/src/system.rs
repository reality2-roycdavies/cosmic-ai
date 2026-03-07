use anyhow::Result;
use serde::Serialize;
use std::process::Command;

/// Snapshot of current system state for AI context
#[derive(Debug, Serialize)]
pub struct SystemContext {
    pub hostname: String,
    pub os_release: String,
    pub kernel: String,
    pub uptime: String,
    pub failed_units: Vec<String>,
    pub recent_errors: Vec<String>,
    pub disk_usage: Vec<DiskUsage>,
    pub memory: MemoryInfo,
    pub network_status: NetworkStatus,
}

#[derive(Debug, Serialize)]
pub struct DiskUsage {
    pub mount: String,
    pub total: String,
    pub used: String,
    pub percent: String,
}

#[derive(Debug, Serialize)]
pub struct MemoryInfo {
    pub total_mb: u64,
    pub available_mb: u64,
    pub swap_total_mb: u64,
    pub swap_free_mb: u64,
}

#[derive(Debug, Serialize)]
pub struct NetworkStatus {
    pub has_internet: bool,
    pub interfaces: Vec<String>,
}

impl SystemContext {
    /// Gather a full system context snapshot
    pub fn gather() -> Result<Self> {
        Ok(Self {
            hostname: run_cmd("hostname", &[])?,
            os_release: read_os_release()?,
            kernel: run_cmd("uname", &["-r"])?,
            uptime: run_cmd("uptime", &["-p"])?,
            failed_units: gather_failed_units()?,
            recent_errors: gather_recent_errors()?,
            disk_usage: gather_disk_usage()?,
            memory: gather_memory()?,
            network_status: gather_network_status()?,
        })
    }

    /// Format as a concise system prompt section
    pub fn as_prompt(&self) -> String {
        let mut s = String::new();
        s.push_str(&format!("Host: {} | OS: {} | Kernel: {} | {}\n",
            self.hostname, self.os_release, self.kernel, self.uptime));
        s.push_str(&format!("Memory: {}MB available / {}MB total\n",
            self.memory.available_mb, self.memory.total_mb));
        s.push_str(&format!("Internet: {}\n",
            if self.network_status.has_internet { "yes" } else { "no" }));

        if !self.failed_units.is_empty() {
            s.push_str(&format!("Failed systemd units: {}\n", self.failed_units.join(", ")));
        }
        if !self.recent_errors.is_empty() {
            s.push_str("Recent system errors:\n");
            for e in &self.recent_errors {
                s.push_str(&format!("  {}\n", e));
            }
        }
        for d in &self.disk_usage {
            s.push_str(&format!("Disk {}: {} used ({})\n", d.mount, d.used, d.percent));
        }
        s
    }
}

fn run_cmd(cmd: &str, args: &[&str]) -> Result<String> {
    let output = Command::new(cmd).args(args).output()?;
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn read_os_release() -> Result<String> {
    let content = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    for line in content.lines() {
        if let Some(name) = line.strip_prefix("PRETTY_NAME=") {
            return Ok(name.trim_matches('"').to_string());
        }
    }
    Ok("Unknown".into())
}

fn gather_failed_units() -> Result<Vec<String>> {
    let output = run_cmd("systemctl", &["--failed", "--no-legend", "--plain"])?;
    Ok(output.lines()
        .filter_map(|l| l.split_whitespace().next())
        .map(String::from)
        .collect())
}

fn gather_recent_errors() -> Result<Vec<String>> {
    let output = Command::new("journalctl")
        .args(["--no-pager", "-p", "err", "-b", "--lines=10", "--output=short"])
        .output()?;
    let text = String::from_utf8_lossy(&output.stdout);
    Ok(text.lines()
        .map(|l| if l.len() > 200 { format!("{}...", &l[..200]) } else { l.to_string() })
        .collect())
}

fn gather_disk_usage() -> Result<Vec<DiskUsage>> {
    let output = run_cmd("df", &["-h", "--output=target,size,used,pcent", "-x", "tmpfs", "-x", "devtmpfs", "-x", "squashfs"])?;
    Ok(output.lines()
        .skip(1)
        .filter_map(|line| {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() >= 4 {
                Some(DiskUsage {
                    mount: parts[0].into(),
                    total: parts[1].into(),
                    used: parts[2].into(),
                    percent: parts[3].into(),
                })
            } else {
                None
            }
        })
        .collect())
}

fn gather_memory() -> Result<MemoryInfo> {
    let content = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let mut total = 0u64;
    let mut available = 0u64;
    let mut swap_total = 0u64;
    let mut swap_free = 0u64;

    for line in content.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() >= 2 {
            let val: u64 = parts[1].parse().unwrap_or(0) / 1024; // kB to MB
            match parts[0] {
                "MemTotal:" => total = val,
                "MemAvailable:" => available = val,
                "SwapTotal:" => swap_total = val,
                "SwapFree:" => swap_free = val,
                _ => {}
            }
        }
    }

    Ok(MemoryInfo { total_mb: total, available_mb: available, swap_total_mb: swap_total, swap_free_mb: swap_free })
}

fn gather_network_status() -> Result<NetworkStatus> {
    // Quick connectivity check
    let has_internet = Command::new("ping")
        .args(["-c", "1", "-W", "2", "1.1.1.1"])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);

    let interfaces = run_cmd("ip", &["-br", "link", "show", "up"])?;
    let ifaces: Vec<String> = interfaces.lines()
        .filter_map(|l| l.split_whitespace().next())
        .filter(|name| *name != "lo")
        .map(String::from)
        .collect();

    Ok(NetworkStatus { has_internet, interfaces: ifaces })
}
