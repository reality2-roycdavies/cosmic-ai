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
    pub cpu: CpuInfo,
    pub gpu: Vec<String>,
    pub memory: MemoryInfo,
    pub disk_usage: Vec<DiskUsage>,
    pub network_status: NetworkStatus,
    pub desktop: DesktopInfo,
    pub failed_units: Vec<String>,
    pub recent_errors: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct CpuInfo {
    pub model: String,
    pub cores: usize,
    pub threads: usize,
    pub architecture: String,
}

#[derive(Debug, Serialize)]
pub struct DesktopInfo {
    pub session_type: String,
    pub compositor: String,
    pub desktop_env: String,
    pub display_server: String,
    pub shell: String,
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
            cpu: gather_cpu_info()?,
            gpu: gather_gpu_info(),
            memory: gather_memory()?,
            disk_usage: gather_disk_usage()?,
            network_status: gather_network_status()?,
            desktop: gather_desktop_info(),
            failed_units: gather_failed_units()?,
            recent_errors: gather_recent_errors()?,
        })
    }

    /// Format as a concise system prompt section
    pub fn as_prompt(&self) -> String {
        let mut s = String::new();
        s.push_str(&format!("Host: {} | OS: {} | Kernel: {} | {}\n",
            self.hostname, self.os_release, self.kernel, self.uptime));
        s.push_str(&format!("CPU: {} ({} cores / {} threads, {})\n",
            self.cpu.model, self.cpu.cores, self.cpu.threads, self.cpu.architecture));
        for gpu in &self.gpu {
            s.push_str(&format!("GPU: {}\n", gpu));
        }
        s.push_str(&format!("Memory: {}MB available / {}MB total",
            self.memory.available_mb, self.memory.total_mb));
        if self.memory.swap_total_mb > 0 {
            s.push_str(&format!(" | Swap: {}MB / {}MB",
                self.memory.swap_free_mb, self.memory.swap_total_mb));
        }
        s.push('\n');
        s.push_str(&format!("Desktop: {} | Compositor: {} | Session: {} | Shell: {}\n",
            self.desktop.desktop_env, self.desktop.compositor,
            self.desktop.session_type, self.desktop.shell));
        s.push_str(&format!("Internet: {}\n",
            if self.network_status.has_internet { "yes" } else { "no" }));
        if !self.network_status.interfaces.is_empty() {
            s.push_str(&format!("Interfaces: {}\n", self.network_status.interfaces.join(", ")));
        }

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
            s.push_str(&format!("Disk {}: {} used of {} ({})\n", d.mount, d.used, d.total, d.percent));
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

fn gather_cpu_info() -> Result<CpuInfo> {
    let cpuinfo = std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default();

    let model = cpuinfo.lines()
        .find(|l| l.starts_with("model name"))
        .and_then(|l| l.split(':').nth(1))
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| "Unknown".into());

    // Count physical cores vs threads
    let threads = cpuinfo.lines()
        .filter(|l| l.starts_with("processor"))
        .count();

    // Try to get physical core count
    let cores_output = run_cmd("nproc", &[]).unwrap_or_default();
    let cores_from_lscpu = run_cmd("lscpu", &[])
        .unwrap_or_default()
        .lines()
        .find(|l| l.starts_with("Core(s) per socket:"))
        .and_then(|l| l.split(':').nth(1))
        .and_then(|s| s.trim().parse::<usize>().ok());

    let sockets = run_cmd("lscpu", &[])
        .unwrap_or_default()
        .lines()
        .find(|l| l.starts_with("Socket(s):"))
        .and_then(|l| l.split(':').nth(1))
        .and_then(|s| s.trim().parse::<usize>().ok())
        .unwrap_or(1);

    let cores = cores_from_lscpu
        .map(|c| c * sockets)
        .unwrap_or_else(|| cores_output.parse().unwrap_or(threads));

    let architecture = run_cmd("uname", &["-m"]).unwrap_or_else(|_| "unknown".into());

    Ok(CpuInfo { model, cores, threads, architecture })
}

fn gather_gpu_info() -> Vec<String> {
    let mut gpus = Vec::new();

    // Try lspci for GPU info
    if let Ok(output) = Command::new("lspci").output() {
        let text = String::from_utf8_lossy(&output.stdout);
        for line in text.lines() {
            let lower = line.to_lowercase();
            if lower.contains("vga") || lower.contains("3d controller") || lower.contains("display") {
                // Extract the description after the device class
                if let Some(desc) = line.split(": ").nth(1) {
                    gpus.push(desc.trim().to_string());
                }
            }
        }
    }

    // Also check for AMD ROCm
    if let Ok(output) = Command::new("rocm-smi").args(["--showproductname"]).output() {
        if output.status.success() {
            let text = String::from_utf8_lossy(&output.stdout);
            for line in text.lines() {
                let trimmed = line.trim();
                if !trimmed.is_empty() && !trimmed.starts_with('=') && !trimmed.contains("GPU") {
                    // Already have lspci info, skip duplicates
                }
            }
        }
    }

    // Check for nvidia
    if let Ok(output) = Command::new("nvidia-smi")
        .args(["--query-gpu=name,driver_version,memory.total", "--format=csv,noheader"])
        .output()
    {
        if output.status.success() {
            let text = String::from_utf8_lossy(&output.stdout);
            for line in text.lines() {
                if !line.trim().is_empty() && !gpus.iter().any(|g| line.contains(g)) {
                    gpus.push(format!("NVIDIA: {}", line.trim()));
                }
            }
        }
    }

    if gpus.is_empty() {
        gpus.push("Unknown".into());
    }
    gpus
}

fn gather_desktop_info() -> DesktopInfo {
    let session_type = std::env::var("XDG_SESSION_TYPE").unwrap_or_else(|_| "unknown".into());
    let desktop_env = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_else(|_| "unknown".into());
    let display_server = std::env::var("WAYLAND_DISPLAY")
        .map(|d| format!("Wayland ({})", d))
        .unwrap_or_else(|_| {
            std::env::var("DISPLAY")
                .map(|d| format!("X11 ({})", d))
                .unwrap_or_else(|_| "none (TTY)".into())
        });
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "unknown".into());

    // Detect compositor
    let compositor = detect_compositor();

    DesktopInfo {
        session_type,
        compositor,
        desktop_env,
        display_server,
        shell,
    }
}

fn detect_compositor() -> String {
    // Check for known compositors by process
    let compositors = [
        ("cosmic-comp", "cosmic-comp (COSMIC)"),
        ("kwin_wayland", "KWin (KDE)"),
        ("mutter", "Mutter (GNOME)"),
        ("sway", "Sway"),
        ("hyprland", "Hyprland"),
        ("weston", "Weston"),
        ("labwc", "LabWC"),
    ];

    for (proc_name, display_name) in compositors {
        if let Ok(output) = Command::new("pgrep").arg("-x").arg(proc_name).output() {
            if output.status.success() {
                return display_name.to_string();
            }
        }
    }

    "unknown".into()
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
