use std::collections::HashMap;
use tauri::Emitter;
use thiserror::Error;
use tokio::task::JoinHandle;

use crate::ssh::client::{SharedHandle, exec_on_connection};
use crate::state::{AppState, SystemStats};
use tauri::Manager;

#[derive(Debug, Error)]
pub enum CollectorError {
    #[error("Not connected to {0}")]
    NotConnected(String),
    #[error("Parse error: {0}")]
    ParseError(String),
    #[error("Command failed: {0}")]
    CommandFailed(String),
}

pub struct MonitoringCollector {
    tasks: HashMap<String, JoinHandle<()>>,
}

impl MonitoringCollector {
    pub fn new() -> Self {
        Self {
            tasks: HashMap::new(),
        }
    }

    /// `os` is the host's detected OS when the app knows it: a MikroTik
    /// (`mikrotik`) is read with RouterOS commands from the start. A host
    /// the app has not detected yet is tried as Linux, and a RouterOS answer
    /// switches it over.
    pub fn start(
        &mut self,
        connection_id: &str,
        handle: SharedHandle,
        app_handle: tauri::AppHandle,
        os: Option<String>,
    ) {
        // Stop existing task if any
        self.stop(connection_id);

        let id = connection_id.to_string();
        let routeros = os.as_deref() == Some("mikrotik");
        let task = tokio::spawn(async move {
            if routeros {
                routeros_monitoring_loop(id, handle, app_handle).await;
            } else {
                monitoring_loop(id, handle, app_handle).await;
            }
        });
        self.tasks.insert(connection_id.to_string(), task);
        tracing::info!("Started monitoring for {}", connection_id);
    }

    pub fn start_wsl(
        &mut self,
        connection_id: &str,
        distro: &str,
        app_handle: tauri::AppHandle,
    ) {
        self.stop(connection_id);

        let id = connection_id.to_string();
        let distro_name = distro.to_string();
        let task = tokio::spawn(async move {
            wsl_monitoring_loop(id, distro_name, app_handle).await;
        });
        self.tasks.insert(connection_id.to_string(), task);
        tracing::info!("Started WSL monitoring for {} ({})", connection_id, distro);
    }

    pub fn stop(&mut self, connection_id: &str) {
        if let Some(task) = self.tasks.remove(connection_id) {
            task.abort();
            tracing::info!("Stopped monitoring for {}", connection_id);
        }
    }

    pub fn is_monitoring(&self, connection_id: &str) -> bool {
        self.tasks.contains_key(connection_id)
    }
}

impl Default for MonitoringCollector {
    fn default() -> Self {
        Self::new()
    }
}

/// Single command that grabs memory, disk, and users in one shot.
/// CPU is handled separately with two snapshots.
/// Uses `w -hs` (more reliable than `who` on minimal systems), falls back to `who`.
const STATS_COMMAND: &str = concat!(
    "cat /proc/meminfo 2>/dev/null; echo '===REACH_SEP==='; ",
    "df -P / 2>/dev/null; echo '===REACH_SEP==='; ",
    "w -hs 2>/dev/null || who 2>/dev/null"
);

/// Read the first "cpu " line from /proc/stat.
const CPU_COMMAND: &str = "head -1 /proc/stat";

/// Read network interface counters from /proc/net/dev.
const NET_COMMAND: &str = "cat /proc/net/dev 2>/dev/null";

#[derive(Default, Clone, Copy)]
struct CpuSnapshot {
    total: u64,
    idle: u64,
}

#[derive(Default, Clone, Copy)]
struct NetSnapshot {
    rx_bytes: u64,
    tx_bytes: u64,
}

async fn monitoring_loop(
    connection_id: String,
    handle: SharedHandle,
    app_handle: tauri::AppHandle,
) {
    let event_name = format!("monitoring-{}", connection_id);
    let mut prev_cpu = CpuSnapshot::default();

    tracing::info!("Monitoring loop starting for {}", connection_id);

    loop {
        // The connection is gone (network drop, server restart): stop here
        // instead of failing every few seconds until the tab is closed, and
        // forget its last numbers so nothing shows them as current. A
        // reconnect gets a new id and its own loop. (Idea from the ReachQ
        // fork by CPTProgrammer, which cleaned up on the shell's exit.)
        if handle.lock().await.is_closed() {
            tracing::info!("Monitoring for {} stopped: connection closed", connection_id);
            let state = app_handle.state::<AppState>();
            state.monitoring.write().await.remove(&connection_id);
            break;
        }

        // Take first CPU + network snapshot
        let cpu1 = read_cpu_snapshot(&handle).await.unwrap_or_default();
        let net1 = read_net_snapshot(&handle).await.unwrap_or_default();
        tracing::debug!("CPU snapshot 1: total={}, idle={}", cpu1.total, cpu1.idle);

        // Small delay between readings for delta
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;

        // Take second CPU + network snapshot
        let cpu2 = read_cpu_snapshot(&handle).await.unwrap_or_default();
        let net2 = read_net_snapshot(&handle).await.unwrap_or_default();

        // Compute network bytes/sec (scale 500ms delta to per-second)
        let net_down = if net2.rx_bytes >= net1.rx_bytes { (net2.rx_bytes - net1.rx_bytes) * 2 } else { 0 };
        let net_up = if net2.tx_bytes >= net1.tx_bytes { (net2.tx_bytes - net1.tx_bytes) * 2 } else { 0 };

        // Compute CPU% from delta (or from previous loop iteration if delta is 0)
        let cpu = if cpu2.total > cpu1.total {
            let total_delta = cpu2.total - cpu1.total;
            let idle_delta = cpu2.idle - cpu1.idle;
            ((total_delta - idle_delta) as f64 / total_delta as f64 * 100.0).round()
        } else if cpu2.total > prev_cpu.total {
            let total_delta = cpu2.total - prev_cpu.total;
            let idle_delta = cpu2.idle - prev_cpu.idle;
            ((total_delta - idle_delta) as f64 / total_delta as f64 * 100.0).round()
        } else {
            0.0
        };
        prev_cpu = cpu2;

        // Fetch memory, disk, users
        match exec_on_connection(&handle, STATS_COMMAND).await {
            // RouterOS runs exec commands in its own CLI, which answers the
            // shell line with an error: read it the RouterOS way from now on.
            Ok(output)
                if !output.contains("===REACH_SEP===")
                    && looks_like_routeros_error(&output) =>
            {
                tracing::info!("Monitoring {}: RouterOS host, switching to RouterOS commands", connection_id);
                routeros_monitoring_loop(connection_id, handle, app_handle).await;
                return;
            }
            Ok(output) => {
                tracing::info!("Monitoring data: {} bytes, sections: {}", output.len(), output.matches("===REACH_SEP===").count());

                let sections: Vec<&str> = output.split("===REACH_SEP===").collect();

                let (ram_total, ram_used) = sections
                    .first()
                    .map(|s| parse_memory(s))
                    .unwrap_or((0, 0));
                let ram = if ram_total > 0 {
                    (ram_used as f64 / ram_total as f64) * 100.0
                } else {
                    0.0
                };
                let disk = sections.get(1).map(|s| parse_disk(s)).unwrap_or(0.0);
                let users = sections
                    .get(2)
                    .map(|s| parse_users(s))
                    .unwrap_or_default();

                let stats = SystemStats {
                    cpu,
                    ram,
                    ram_total,
                    ram_used,
                    disk,
                    users,
                    net_up,
                    net_down,
                    ..Default::default()
                };

                // Store in AppState for polling
                {
                    let state = app_handle.state::<AppState>();
                    let mut monitoring = state.monitoring.write().await;
                    monitoring.insert(connection_id.clone(), stats.clone());
                }

                // Also emit event for real-time listeners
                let _ = app_handle.emit(&event_name, &stats);
            }
            Err(e) => {
                tracing::warn!(
                    "Monitoring command failed for {}: {}",
                    connection_id,
                    e
                );
            }
        }

        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    }
}

async fn read_cpu_snapshot(handle: &SharedHandle) -> Option<CpuSnapshot> {
    let output = exec_on_connection(handle, CPU_COMMAND).await.ok()?;
    for line in output.lines() {
        if line.starts_with("cpu ") {
            let values: Vec<u64> = line
                .split_whitespace()
                .skip(1)
                .filter_map(|s| s.parse().ok())
                .collect();

            if values.len() >= 5 {
                let total: u64 = values.iter().sum();
                // idle (index 3) + iowait (index 4)
                let idle = values[3] + values.get(4).copied().unwrap_or(0);
                return Some(CpuSnapshot { total, idle });
            }
        }
    }
    None
}

/// Read total RX/TX bytes across all non-loopback interfaces from /proc/net/dev.
async fn read_net_snapshot(handle: &SharedHandle) -> Option<NetSnapshot> {
    let output = exec_on_connection(handle, NET_COMMAND).await.ok()?;
    let mut rx_total: u64 = 0;
    let mut tx_total: u64 = 0;

    for line in output.lines() {
        let line = line.trim();
        // Skip header lines and loopback
        if !line.contains(':') || line.starts_with("lo:") || line.starts_with("Inter") || line.starts_with("face") {
            continue;
        }
        // Format: "eth0: rx_bytes rx_packets ... tx_bytes tx_packets ..."
        if let Some(data) = line.split(':').nth(1) {
            let values: Vec<u64> = data.split_whitespace().filter_map(|s| s.parse().ok()).collect();
            if values.len() >= 10 {
                rx_total += values[0]; // receive bytes
                tx_total += values[8]; // transmit bytes
            }
        }
    }

    Some(NetSnapshot { rx_bytes: rx_total, tx_bytes: tx_total })
}

fn parse_memory(output: &str) -> (u64, u64) {
    let mut total: u64 = 0;
    let mut free: u64 = 0;
    let mut available: u64 = 0;
    let mut buffers: u64 = 0;
    let mut cached: u64 = 0;
    let mut has_available = false;

    for line in output.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() >= 2 {
            let value: u64 = parts[1].parse().unwrap_or(0);
            match parts[0] {
                "MemTotal:" => total = value * 1024,
                "MemFree:" => free = value * 1024,
                "MemAvailable:" => {
                    available = value * 1024;
                    has_available = true;
                }
                "Buffers:" => buffers = value * 1024,
                "Cached:" => cached = value * 1024,
                _ => {}
            }
        }
    }

    // Prefer MemAvailable (modern kernels), fall back to free+buffers+cached
    let used = if has_available {
        total.saturating_sub(available)
    } else {
        total.saturating_sub(free + buffers + cached)
    };
    (total, used)
}

fn parse_disk(output: &str) -> f64 {
    for line in output.lines().skip(1) {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() >= 5 {
            if let Some(pct) = parts[4].strip_suffix('%') {
                return pct.parse().unwrap_or(0.0);
            }
        }
    }
    0.0
}

fn parse_users(output: &str) -> Vec<String> {
    // `w -hs` format: "root  pts/0  192.168.1.1  0.00s -bash"
    // `who` format:   "root  pts/0  2024-01-01 12:00 (192.168.1.1)"
    let mut users: Vec<String> = output
        .lines()
        .filter_map(|line| {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                return None;
            }
            let parts: Vec<&str> = trimmed.split_whitespace().collect();
            if parts.len() < 2 {
                return parts.first().map(|s| s.to_string());
            }

            let user = parts[0];
            let tty = parts[1];

            // Extract source IP/hostname:
            // `who`: last field in parentheses, e.g. (178.202.144.245)
            // `w -hs`: 3rd field is the source host/IP
            let source = parts
                .iter()
                .rev()
                .find(|p| p.starts_with('(') && p.ends_with(')'))
                .map(|p| p[1..p.len() - 1].to_string())
                .or_else(|| {
                    if parts.len() >= 3
                        && (parts[2].contains('.') || parts[2].contains(':'))
                    {
                        Some(parts[2].to_string())
                    } else {
                        None
                    }
                });

            match source {
                Some(src) => Some(format!("{}@{} ({})", user, tty, src)),
                None => Some(format!("{}@{}", user, tty)),
            }
        })
        .collect();
    users.sort();
    users.dedup();
    users
}


// ==================== MikroTik RouterOS ====================

/// One RouterOS CLI line that prints everything the bar shows as
/// `key=value` lines. RouterOS has no /proc, `df` or `who`; its scripting
/// `get` answers plain numbers (bytes, percent), so nothing depends on how
/// `print` lays out or rounds them.
///
/// - CPU: `cpu-load` is already a percentage over the last second.
/// - RAM and disk: free and total bytes from `/system resource`.
/// - Traffic: byte counters of running physical ports (Ethernet, SFP,
///   wireless, LTE). Bridges, VLANs and tunnels carry the same packets again,
///   so counting them would double the rate.
/// - Users: `/user active` (who is signed in, and over what: ssh, winbox…).
/// - Health: RouterOS 7 lists sensors in `/system health`; RouterOS 6 has
///   fixed `temperature` and `voltage` properties. Each part is wrapped in
///   `on-error`, so a device without sensors (CHR) prints nothing for it.
///
/// Tried on a RouterOS 7.16 CHR.
const ROUTEROS_STATS_COMMAND: &str = concat!(
    ":put (\"cpu=\".[/system resource get cpu-load]); ",
    ":put (\"mem=\".[/system resource get free-memory].\"/\".[/system resource get total-memory]); ",
    ":put (\"hdd=\".[/system resource get free-hdd-space].\"/\".[/system resource get total-hdd-space]); ",
    ":put (\"uptime=\".[/system resource get uptime]); ",
    ":do {:foreach i in=[/interface find where running && (type=\"ether\" || type=\"wlan\" || type=\"wifi\" || type=\"wifiwave2\" || type=\"lte\")] do={",
    ":put (\"if=\".[/interface get $i rx-byte].\"/\".[/interface get $i tx-byte])}} on-error={}; ",
    ":do {:foreach u in=[/user active find] do={",
    ":put (\"user=\".[/user active get $u name].\"|\".[/user active get $u via].\"|\".[/user active get $u address])}} on-error={}; ",
    ":do {:foreach h in=[/system health print as-value] do={",
    ":put (\"health=\".($h->\"name\").\"|\".($h->\"value\"))}} on-error={}; ",
    // RouterOS 7 refuses the RouterOS 6 form when it parses the line, which
    // `on-error` cannot catch, so it is parsed when it runs instead.
    ":do {:local f [:parse \":put (\\\"health=temperature|\\\".[/system health get temperature])\"]; $f} on-error={}; ",
    ":do {:local f [:parse \":put (\\\"health=voltage|\\\".[/system health get voltage])\"]; $f} on-error={}"
);

/// The RouterOS CLI's answer to a shell line: `syntax error (line 1
/// column 37)` for the stats command, `bad command name …` for others.
fn looks_like_routeros_error(output: &str) -> bool {
    let lower = output.to_lowercase();
    crate::ipc::ssh_commands::is_routeros_reply(&lower)
        || (lower.contains("(line ") && lower.contains(" column ") && lower.contains("error"))
}

/// Failed RouterOS readings in a row before monitoring gives up for the
/// session.
const ROUTEROS_MAX_FAILURES: u32 = 3;

/// What one run of [`ROUTEROS_STATS_COMMAND`] read.
#[derive(Debug, Default, PartialEq)]
struct RouterOsReading {
    cpu: f64,
    mem_free: u64,
    mem_total: u64,
    hdd_free: u64,
    hdd_total: u64,
    uptime: Option<String>,
    rx_bytes: u64,
    tx_bytes: u64,
    /// Interfaces counted, to tell "no traffic" from "no counters".
    interfaces: usize,
    users: Vec<String>,
    temperature: Option<f64>,
    voltage: Option<f64>,
}

/// The leading number of a value such as `45`, `45C` or `24.1V`.
fn leading_number(text: &str) -> Option<f64> {
    let text = text.trim();
    let end = text
        .char_indices()
        .find(|(i, c)| !(c.is_ascii_digit() || *c == '.' || (*i == 0 && *c == '-')))
        .map(|(i, _)| i)
        .unwrap_or(text.len());
    text[..end].parse().ok()
}

fn parse_pair(value: &str) -> Option<(u64, u64)> {
    let (a, b) = value.split_once('/')?;
    Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
}

fn parse_routeros_stats(output: &str) -> RouterOsReading {
    let mut r = RouterOsReading::default();
    // Sensor names differ between boards: prefer the CPU's own temperature,
    // then a plain "temperature", then any board temperature.
    let mut temp_rank = 0u8;
    let mut volt_rank = 0u8;
    for line in output.lines() {
        let line = line.trim();
        let Some((key, value)) = line.split_once('=') else { continue };
        match key {
            "cpu" => r.cpu = leading_number(value).unwrap_or(0.0).clamp(0.0, 100.0),
            "mem" => {
                if let Some((free, total)) = parse_pair(value) {
                    r.mem_free = free;
                    r.mem_total = total;
                }
            }
            "hdd" => {
                if let Some((free, total)) = parse_pair(value) {
                    r.hdd_free = free;
                    r.hdd_total = total;
                }
            }
            "uptime" if !value.trim().is_empty() => r.uptime = Some(value.trim().to_string()),
            "if" => {
                if let Some((rx, tx)) = parse_pair(value) {
                    r.rx_bytes = r.rx_bytes.saturating_add(rx);
                    r.tx_bytes = r.tx_bytes.saturating_add(tx);
                    r.interfaces += 1;
                }
            }
            "user" => {
                let mut parts = value.split('|');
                let name = parts.next().unwrap_or("").trim();
                if name.is_empty() {
                    continue;
                }
                let via = parts.next().unwrap_or("").trim();
                let address = parts.next().unwrap_or("").trim();
                let mut entry = if via.is_empty() { name.to_string() } else { format!("{}@{}", name, via) };
                if !address.is_empty() {
                    entry.push_str(&format!(" ({})", address));
                }
                r.users.push(entry);
            }
            "health" => {
                let Some((name, value)) = value.split_once('|') else { continue };
                let name = name.trim().to_lowercase();
                let Some(number) = leading_number(value) else { continue };
                if name.contains("temperature") {
                    let rank = match name.as_str() {
                        "cpu-temperature" => 3,
                        "temperature" => 2,
                        _ => 1,
                    };
                    if rank > temp_rank {
                        temp_rank = rank;
                        r.temperature = Some(number);
                    }
                } else if name.contains("voltage") {
                    let rank = if name == "voltage" { 2 } else { 1 };
                    if rank > volt_rank {
                        volt_rank = rank;
                        r.voltage = Some(number);
                    }
                }
            }
            _ => {}
        }
    }
    r.users.sort();
    r.users.dedup();
    r
}

/// Percent of `total` in use, given what is free.
fn used_percent(free: u64, total: u64) -> f64 {
    if total == 0 {
        return 0.0;
    }
    (total.saturating_sub(free) as f64 / total as f64 * 100.0).round()
}

async fn routeros_monitoring_loop(
    connection_id: String,
    handle: SharedHandle,
    app_handle: tauri::AppHandle,
) {
    let event_name = format!("monitoring-{}", connection_id);
    // Traffic is the change in byte counters since the last reading.
    let mut prev: Option<(std::time::Instant, u64, u64)> = None;
    // Readings that failed in a row. After a few the loop gives up for the
    // rest of the session (it does not fall back to the Linux commands):
    // the bar says monitoring is unavailable instead of asking forever.
    let mut failures = 0u32;

    tracing::info!("RouterOS monitoring loop starting for {}", connection_id);

    loop {
        if handle.lock().await.is_closed() {
            tracing::info!("Monitoring for {} stopped: connection closed", connection_id);
            let state = app_handle.state::<AppState>();
            state.monitoring.write().await.remove(&connection_id);
            break;
        }

        match exec_on_connection(&handle, ROUTEROS_STATS_COMMAND).await {
            Ok(output) => {
                let r = parse_routeros_stats(&output);
                if r.mem_total == 0 {
                    failures += 1;
                    tracing::warn!("RouterOS monitoring for {}: unexpected answer ({} bytes)", connection_id, output.len());
                } else {
                    failures = 0;
                    let now = std::time::Instant::now();
                    let (net_down, net_up) = match prev {
                        Some((at, rx, tx)) if r.interfaces > 0 => {
                            let secs = now.duration_since(at).as_secs_f64().max(0.001);
                            (
                                (r.rx_bytes.saturating_sub(rx) as f64 / secs) as u64,
                                (r.tx_bytes.saturating_sub(tx) as f64 / secs) as u64,
                            )
                        }
                        _ => (0, 0),
                    };
                    prev = Some((now, r.rx_bytes, r.tx_bytes));

                    let ram_used = r.mem_total.saturating_sub(r.mem_free);
                    let stats = SystemStats {
                        cpu: r.cpu.round(),
                        ram: used_percent(r.mem_free, r.mem_total),
                        ram_total: r.mem_total,
                        ram_used,
                        disk: used_percent(r.hdd_free, r.hdd_total),
                        users: r.users,
                        net_up,
                        net_down,
                        temperature: r.temperature,
                        voltage: r.voltage,
                        uptime: r.uptime,
                        unavailable: false,
                    };
                    {
                        let state = app_handle.state::<AppState>();
                        let mut monitoring = state.monitoring.write().await;
                        monitoring.insert(connection_id.clone(), stats.clone());
                    }
                    let _ = app_handle.emit(&event_name, &stats);
                }
            }
            Err(e) => {
                failures += 1;
                tracing::warn!("RouterOS monitoring command failed for {}: {}", connection_id, e);
            }
        }

        if failures >= ROUTEROS_MAX_FAILURES {
            tracing::warn!(
                "RouterOS monitoring for {} stopped for this session after {} failed readings",
                connection_id,
                failures
            );
            let stats = SystemStats { unavailable: true, ..Default::default() };
            {
                let state = app_handle.state::<AppState>();
                state.monitoring.write().await.insert(connection_id.clone(), stats.clone());
            }
            let _ = app_handle.emit(&event_name, &stats);
            break;
        }

        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    }
}

// ==================== WSL Monitoring ====================

const WSL_ALL_STATS_COMMAND: &str = concat!(
    "c1=$(head -1 /proc/stat 2>/dev/null); ",
    "n1=$(cat /proc/net/dev 2>/dev/null); ",
    "sleep 0.5; ",
    "c2=$(head -1 /proc/stat 2>/dev/null); ",
    "n2=$(cat /proc/net/dev 2>/dev/null); ",
    "echo \"$c1\"; echo '===REACH_SEP==='; ",
    "echo \"$c2\"; echo '===REACH_SEP==='; ",
    "echo \"$n1\"; echo '===REACH_SEP==='; ",
    "echo \"$n2\"; echo '===REACH_SEP==='; ",
    "cat /proc/meminfo 2>/dev/null; echo '===REACH_SEP==='; ",
    "df -P / 2>/dev/null; echo '===REACH_SEP==='; ",
    "w -hs 2>/dev/null || who 2>/dev/null"
);

async fn exec_wsl(distro: &str, cmd: &str) -> Result<String, String> {
    let mut args = Vec::new();
    if !distro.is_empty() {
        args.extend(["-d", distro]);
    }
    args.extend(["-e", "sh", "-c", cmd]);
    crate::wsl::run(&args, crate::wsl::RUN_WITHIN).await
}

fn parse_cpu_stat(output: &str) -> Option<CpuSnapshot> {
    for line in output.lines() {
        if line.starts_with("cpu ") {
            let values: Vec<u64> = line
                .split_whitespace()
                .skip(1)
                .filter_map(|s| s.parse().ok())
                .collect();

            if values.len() >= 5 {
                let total: u64 = values.iter().sum();
                let idle = values[3] + values.get(4).copied().unwrap_or(0);
                return Some(CpuSnapshot { total, idle });
            }
        }
    }
    None
}

fn parse_net_dev(output: &str) -> Option<NetSnapshot> {
    let mut rx_total: u64 = 0;
    let mut tx_total: u64 = 0;

    for line in output.lines() {
        let line = line.trim();
        if !line.contains(':') || line.starts_with("lo:") || line.starts_with("Inter") || line.starts_with("face") {
            continue;
        }
        if let Some(data) = line.split(':').nth(1) {
            let values: Vec<u64> = data.split_whitespace().filter_map(|s| s.parse().ok()).collect();
            if values.len() >= 10 {
                rx_total += values[0];
                tx_total += values[8];
            }
        }
    }

    Some(NetSnapshot { rx_bytes: rx_total, tx_bytes: tx_total })
}

async fn wsl_monitoring_loop(
    connection_id: String,
    distro: String,
    app_handle: tauri::AppHandle,
) {
    let event_name = format!("monitoring-{}", connection_id);
    let mut prev_cpu = CpuSnapshot::default();

    loop {
        // Run only ONE wsl.exe process per cycle to collect all metrics in a single shot
        if let Ok(output) = exec_wsl(&distro, WSL_ALL_STATS_COMMAND).await {
            let sections: Vec<&str> = output.split("===REACH_SEP===").collect();
            if sections.len() >= 7 {
                let cpu1 = sections.first().and_then(|s| parse_cpu_stat(s)).unwrap_or_default();
                let cpu2 = sections.get(1).and_then(|s| parse_cpu_stat(s)).unwrap_or_default();
                let net1 = sections.get(2).and_then(|s| parse_net_dev(s)).unwrap_or_default();
                let net2 = sections.get(3).and_then(|s| parse_net_dev(s)).unwrap_or_default();

                let net_down = if net2.rx_bytes >= net1.rx_bytes { (net2.rx_bytes - net1.rx_bytes) * 2 } else { 0 };
                let net_up = if net2.tx_bytes >= net1.tx_bytes { (net2.tx_bytes - net1.tx_bytes) * 2 } else { 0 };

                let cpu = if cpu2.total > cpu1.total {
                    let total_delta = cpu2.total - cpu1.total;
                    let idle_delta = cpu2.idle - cpu1.idle;
                    ((total_delta - idle_delta) as f64 / total_delta as f64 * 100.0).round()
                } else if cpu2.total > prev_cpu.total {
                    let total_delta = cpu2.total - prev_cpu.total;
                    let idle_delta = cpu2.idle - prev_cpu.idle;
                    ((total_delta - idle_delta) as f64 / total_delta as f64 * 100.0).round()
                } else {
                    0.0
                };
                prev_cpu = cpu2;

                let (ram_total, ram_used) = sections.get(4).map(|s| parse_memory(s)).unwrap_or((0, 0));
                let ram = if ram_total > 0 { (ram_used as f64 / ram_total as f64) * 100.0 } else { 0.0 };
                let disk = sections.get(5).map(|s| parse_disk(s)).unwrap_or(0.0);
                let users = sections.get(6).map(|s| parse_users(s)).unwrap_or_default();

                let stats = SystemStats {
                    cpu,
                    ram,
                    ram_total,
                    ram_used,
                    disk,
                    users,
                    net_up,
                    net_down,
                    ..Default::default()
                };

                {
                    let state = app_handle.state::<AppState>();
                    let mut monitoring = state.monitoring.write().await;
                    monitoring.insert(connection_id.clone(), stats.clone());
                }
                let _ = app_handle.emit(&event_name, &stats);
            }
        }

        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    }
}

#[cfg(test)]
mod routeros_tests {
    use super::*;

    #[test]
    fn reads_a_routeros_7_answer() {
        let out = "cpu=7\r\nmem=943718400/1073741824\r\nhdd=100663296/134217728\r\nuptime=1w2d03:04:05\r\n\
if=1000/2000\r\nif=500/250\r\n\
user=admin|ssh|10.0.0.5\r\nuser=admin|winbox|10.0.0.6\r\n\
health=fan1-speed|5040\r\nhealth=board-temperature1|41\r\nhealth=cpu-temperature|52\r\nhealth=psu1-voltage|24.1\r\nhealth=voltage|23.9\r\n";
        let r = parse_routeros_stats(out);
        assert_eq!(r.cpu, 7.0);
        assert_eq!((r.mem_free, r.mem_total), (943718400, 1073741824));
        assert_eq!(used_percent(r.hdd_free, r.hdd_total), 25.0);
        assert_eq!(r.uptime.as_deref(), Some("1w2d03:04:05"));
        assert_eq!((r.rx_bytes, r.tx_bytes, r.interfaces), (1500, 2250, 2));
        assert_eq!(r.users, vec!["admin@ssh (10.0.0.5)", "admin@winbox (10.0.0.6)"]);
        assert_eq!(r.temperature, Some(52.0));
        assert_eq!(r.voltage, Some(23.9));
    }

    #[test]
    fn reads_a_routeros_6_answer_and_a_chr_without_sensors() {
        let v6 = "cpu=0\nmem=1/2\nhdd=1/2\nuptime=3d\nhealth=temperature|38\nhealth=voltage|12.2\nhealth=voltage|\n";
        let r = parse_routeros_stats(v6);
        assert_eq!(r.temperature, Some(38.0));
        assert_eq!(r.voltage, Some(12.2));

        let chr = "cpu=1\nmem=200000000/268435456\nhdd=80000000/100000000\nuptime=00:05:12\n";
        let r = parse_routeros_stats(chr);
        assert_eq!(r.temperature, None);
        assert_eq!(r.voltage, None);
        assert_eq!(r.interfaces, 0);
        assert!(r.users.is_empty());
    }

    #[test]
    fn routeros_reply_to_the_linux_command() {
        assert!(looks_like_routeros_error("syntax error (line 1 column 37)\r\n"));
        assert!(looks_like_routeros_error("bad command name cat (line 1 column 1)"));
        assert!(!looks_like_routeros_error("cat: /proc/meminfo: No such file or directory"));
    }

    #[test]
    fn leading_numbers() {
        assert_eq!(leading_number("45C"), Some(45.0));
        assert_eq!(leading_number(" 24.1V"), Some(24.1));
        assert_eq!(leading_number("-3"), Some(-3.0));
        assert_eq!(leading_number(""), None);
    }
}
