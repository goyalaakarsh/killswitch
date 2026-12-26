use crate::config::AppConfig;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::c_void;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::process::Command;
use std::time::{Duration, Instant};
#[cfg(windows)]
use std::os::windows::process::CommandExt;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn silent_cmd(prog: &str) -> Command {
    let mut c = Command::new(prog);
    #[cfg(windows)]
    c.creation_flags(CREATE_NO_WINDOW);
    c
}
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, MIB_TCP6TABLE_OWNER_PID, MIB_TCPTABLE_OWNER_PID,
    TCP_TABLE_OWNER_PID_LISTENER,
};
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortCategory {
    Dev,
    Database,
    WebServer,
    AiMcp,
    Container,
    System,
    Other,
}

impl PortCategory {
    pub fn label(self) -> &'static str {
        match self {
            Self::Dev => "Dev",
            Self::Database => "Database",
            Self::WebServer => "Web",
            Self::AiMcp => "AI/MCP",
            Self::Container => "Container",
            Self::System => "System",
            Self::Other => "Other",
        }
    }
}

#[derive(Debug, Clone)]
pub struct PortEntry {
    pub port: u16,
    pub pid: u32,
    pub ipv4: bool,
    pub ipv6: bool,
    pub process_name: String,
    pub project: String,
    pub category: PortCategory,
    pub cmdline: String,
    pub exe_path: String,
    pub memory_mb: f64,
    pub child_count: usize,
    pub is_system: bool,
    pub is_pinned: bool,
}

impl PortEntry {
    pub fn proto_label(&self) -> &'static str {
        match (self.ipv4, self.ipv6) {
            (true, true) => "v4/v6",
            (true, false) => "v4",
            (false, true) => "v6",
            (false, false) => "?",
        }
    }
}

pub struct PortScanner {
    sys: System,
    children_map: HashMap<u32, Vec<u32>>,
}

impl PortScanner {
    pub fn new() -> Self {
        Self {
            sys: System::new().expect("failed to initialize sysinfo"),
            children_map: HashMap::new(),
        }
    }

    pub fn scan(&mut self, cfg: &AppConfig) -> Vec<PortEntry> {
        let refresh = ProcessRefreshKind::nothing()
            .with_memory()
            .with_cmd(UpdateKind::OnlyIfNotSet)
            .with_exe(UpdateKind::OnlyIfNotSet);
        self.sys
            .refresh_processes_specifics(ProcessesToUpdate::All, true, refresh);

        self.children_map.clear();
        for (pid, proc_) in self.sys.processes() {
            if let Some(ppid) = proc_.parent() {
                self.children_map
                    .entry(ppid.as_u32())
                    .or_default()
                    .push(pid.as_u32());
            }
        }

        let pinned_set: HashSet<u16> = cfg.pinned_ports.iter().copied().collect();
        let mut merged: BTreeMap<(u16, u32), (bool, bool)> = BTreeMap::new();

        for (port, pid) in get_listening_tcp_v4() {
            merged.entry((port, pid)).or_insert((false, false)).0 = true;
        }
        for (port, pid) in get_listening_tcp_v6() {
            merged.entry((port, pid)).or_insert((false, false)).1 = true;
        }

        let mut entries = Vec::with_capacity(merged.len());
        for ((port, pid), (ipv4, ipv6)) in merged {
            let (process_name, cmdline, exe_path, memory_mb) =
                if let Some(p) = self.sys.process(Pid::from_u32(pid)) {
                    let name = p.name().to_string_lossy().into_owned();
                    let cmd = p
                        .cmd()
                        .iter()
                        .map(|s| s.to_string_lossy())
                        .collect::<Vec<_>>()
                        .join(" ");
                    let exe = p
                        .exe()
                        .map(|path| path.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let mem = p.memory() as f64 / (1024.0 * 1024.0);
                    (name, cmd, exe, mem)
                } else {
                    ("Unknown / Admin".to_string(), String::new(), String::new(), 0.0)
                };

            let is_system = is_system_process(pid, &process_name, &exe_path);
            let category = classify_port(port, &process_name, &cmdline, is_system);
            let project = infer_project(&process_name, &cmdline, &exe_path, cfg, is_system);
            let child_count = self.count_descendants(pid);

            entries.push(PortEntry {
                port,
                pid,
                ipv4,
                ipv6,
                process_name,
                project,
                category,
                cmdline,
                exe_path,
                memory_mb,
                child_count,
                is_system,
                is_pinned: pinned_set.contains(&port),
            });
        }

        entries.sort_by(|a, b| {
            b.is_pinned
                .cmp(&a.is_pinned)
                .then_with(|| a.project.to_lowercase().cmp(&b.project.to_lowercase()))
                .then_with(|| a.port.cmp(&b.port))
        });

        entries
    }

    pub fn kill_pid_graceful(&mut self, pid: u32) -> Result<String, String> {
        let out = silent_cmd("taskkill")
            .args(["/PID", &pid.to_string()])
            .output()
            .map_err(|e| format!("taskkill: {e}"))?;
        if out.status.success() {
            Ok(format!("Sent graceful stop to PID {pid}"))
        } else {
            self.kill_pid_force(pid)
        }
    }

    pub fn kill_pid_force(&mut self, pid: u32) -> Result<String, String> {
        let refresh = ProcessRefreshKind::nothing();
        self.sys
            .refresh_processes_specifics(ProcessesToUpdate::All, true, refresh);
        if let Some(proc_) = self.sys.process(Pid::from_u32(pid)) {
            let name = proc_.name().to_string_lossy().into_owned();
            if proc_.kill() {
                Ok(format!("Force killed {name} (PID {pid})"))
            } else {
                Err(format!("Failed to kill {name} (PID {pid}) — access denied?"))
            }
        } else {
            Err(format!("PID {pid} no longer running"))
        }
    }

    pub fn kill_tree(&mut self, root_pid: u32) -> Result<String, String> {
        let mut order = Vec::new();
        self.collect_descendants_postorder(root_pid, &mut order, &mut HashSet::new());

        let mut killed = 0usize;
        let mut failed = 0usize;
        for pid in order {
            if let Some(proc_) = self.sys.process(Pid::from_u32(pid)) {
                if proc_.kill() {
                    killed += 1;
                } else {
                    failed += 1;
                }
            }
        }

        if killed == 0 && failed > 0 {
            Err(format!("Failed to kill tree for PID {root_pid} ({failed} denied)"))
        } else if failed > 0 {
            Ok(format!(
                "Killed {killed} process(es) under PID {root_pid} ({failed} failed)"
            ))
        } else {
            Ok(format!("Killed {killed} process(es) in tree (root PID {root_pid})"))
        }
    }

    fn count_descendants(&self, root_pid: u32) -> usize {
        let mut seen = HashSet::new();
        let mut stack = Vec::new();
        if let Some(kids) = self.children_map.get(&root_pid) {
            stack.extend(kids.iter().copied());
        }
        while let Some(pid) = stack.pop() {
            if seen.insert(pid) {
                if let Some(kids) = self.children_map.get(&pid) {
                    stack.extend(kids.iter().copied());
                }
            }
        }
        seen.len()
    }

    fn collect_descendants_postorder(
        &self,
        pid: u32,
        out: &mut Vec<u32>,
        visited: &mut HashSet<u32>,
    ) {
        if !visited.insert(pid) {
            return;
        }
        if let Some(kids) = self.children_map.get(&pid) {
            for &kid in kids {
                self.collect_descendants_postorder(kid, out, visited);
            }
        }
        out.push(pid);
    }
}

/// Fast local health probe (TCP connect + HTTP GET status line if responsive).
pub fn ping_port(port: u16) -> String {
    let start = Instant::now();
    let addr: SocketAddr = format!("127.0.0.1:{port}").parse().unwrap();
    match TcpStream::connect_timeout(&addr, Duration::from_millis(600)) {
        Ok(mut stream) => {
            let tcp_ms = start.elapsed().as_millis();
            let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
            let req = format!("GET / HTTP/1.0\r\nHost: localhost:{port}\r\n\r\n");
            if stream.write_all(req.as_bytes()).is_ok() {
                let mut buf = [0u8; 96];
                if let Ok(n) = stream.read(&mut buf) {
                    let first = String::from_utf8_lossy(&buf[..n])
                        .lines()
                        .next()
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    if first.starts_with("HTTP/") {
                        return format!(":{port} → {first} ({} ms)", start.elapsed().as_millis());
                    }
                }
            }
            format!(":{port} → TCP open ({tcp_ms} ms)")
        }
        Err(_) => format!(":{port} → unreachable on 127.0.0.1"),
    }
}

fn classify_port(port: u16, name: &str, cmdline: &str, is_system: bool) -> PortCategory {
    if is_system {
        return PortCategory::System;
    }
    let n = name.to_lowercase();
    let c = cmdline.to_lowercase();
    if matches!(port, 5432 | 5433 | 3306 | 6379 | 27017 | 1433 | 9200 | 9042)
        || n.contains("postgres")
        || n.contains("mysqld")
        || n.contains("redis")
        || n.contains("mongod")
    {
        return PortCategory::Database;
    }
    if n.contains("docker") || n.contains("com.docker") || n.contains("wsl") || n.contains("cloudflared") {
        return PortCategory::Container;
    }
    if port == 4717
        || n.contains("context-hub")
        || n.contains("ollama")
        || n.contains("lmstudio")
        || c.contains("mcp")
        || c.contains("antigravity")
        || c.contains("opencode")
        || c.contains("claude")
    {
        return PortCategory::AiMcp;
    }
    if matches!(port, 80 | 443 | 8000 | 8080 | 8443 | 8888)
        || n.contains("nginx")
        || n.contains("caddy")
        || n.contains("httpd")
    {
        return PortCategory::WebServer;
    }
    if matches!(port, 3000 | 3001 | 4200 | 5000 | 5173 | 5174 | 1420 | 1421 | 8787)
        || n.contains("node")
        || n.contains("bun")
        || n.contains("deno")
        || n.contains("python")
        || n.contains("vite")
        || n.contains("cargo")
        || n.contains("java")
    {
        return PortCategory::Dev;
    }
    PortCategory::Other
}

fn is_system_process(pid: u32, name: &str, exe_path: &str) -> bool {
    if pid <= 4 {
        return true;
    }
    let name_l = name.to_lowercase();
    if matches!(
        name_l.as_str(),
        "system"
            | "idle"
            | "svchost.exe"
            | "lsass.exe"
            | "wininit.exe"
            | "services.exe"
            | "smss.exe"
            | "csrss.exe"
            | "spoolsv.exe"
            | "searchindexer.exe"
            | "fontdrvhost.exe"
            | "dwm.exe"
            | "dashost.exe"
            | "msdtc.exe"
    ) {
        return true;
    }
    let exe_l = exe_path.to_lowercase();
    exe_l.starts_with(r"c:\windows\system32\") || exe_l.starts_with(r"c:\windows\syswow64\")
}

fn infer_project(
    process_name: &str,
    cmdline: &str,
    exe_path: &str,
    cfg: &AppConfig,
    is_system: bool,
) -> String {
    if is_system {
        return "System".to_string();
    }

    let combined_l = format!("{} {}", cmdline, exe_path).to_lowercase();
    for (pattern, alias) in &cfg.aliases {
        if !pattern.trim().is_empty() && combined_l.contains(&pattern.to_lowercase()) {
            return alias.clone();
        }
    }

    for root in &cfg.dev_roots {
        let root_norm = root.trim_end_matches(['\\', '/']).replace('/', "\\");
        let root_l = format!("{}\\", root_norm.to_lowercase());
        for source in [cmdline, exe_path] {
            let src_norm = source.replace('/', "\\");
            let src_l = src_norm.to_lowercase();
            if let Some(idx) = src_l.find(&root_l) {
                let after = &src_norm[idx + root_l.len()..];
                let seg = after
                    .split(['\\', '"', '\'', ' '])
                    .find(|s| !s.is_empty());
                if let Some(folder) = seg {
                    return folder.to_string();
                }
            }
        }
    }

    process_name
        .strip_suffix(".exe")
        .or_else(|| process_name.strip_suffix(".EXE"))
        .unwrap_or(process_name)
        .to_string()
}

fn get_listening_tcp_v4() -> Vec<(u16, u32)> {
    let mut results = Vec::new();
    unsafe {
        let mut size: u32 = 0;
        let _ = GetExtendedTcpTable(
            None,
            &mut size,
            false,
            AF_INET.0 as u32,
            TCP_TABLE_OWNER_PID_LISTENER,
            0,
        );
        if size == 0 {
            return results;
        }
        let mut buffer = vec![0u8; size as usize];
        let table_ptr = buffer.as_mut_ptr() as *mut MIB_TCPTABLE_OWNER_PID;
        let ret = GetExtendedTcpTable(
            Some(table_ptr as *mut c_void),
            &mut size,
            false,
            AF_INET.0 as u32,
            TCP_TABLE_OWNER_PID_LISTENER,
            0,
        );
        if ret == 0 {
            let count = (*table_ptr).dwNumEntries as usize;
            let rows = std::slice::from_raw_parts((*table_ptr).table.as_ptr(), count);
            for row in rows {
                let port = u16::from_be(row.dwLocalPort as u16);
                results.push((port, row.dwOwningPid));
            }
        }
    }
    results
}

fn get_listening_tcp_v6() -> Vec<(u16, u32)> {
    let mut results = Vec::new();
    unsafe {
        let mut size: u32 = 0;
        let _ = GetExtendedTcpTable(
            None,
            &mut size,
            false,
            AF_INET6.0 as u32,
            TCP_TABLE_OWNER_PID_LISTENER,
            0,
        );
        if size == 0 {
            return results;
        }
        let mut buffer = vec![0u8; size as usize];
        let table_ptr = buffer.as_mut_ptr() as *mut MIB_TCP6TABLE_OWNER_PID;
        let ret = GetExtendedTcpTable(
            Some(table_ptr as *mut c_void),
            &mut size,
            false,
            AF_INET6.0 as u32,
            TCP_TABLE_OWNER_PID_LISTENER,
            0,
        );
        if ret == 0 {
            let count = (*table_ptr).dwNumEntries as usize;
            let rows = std::slice::from_raw_parts((*table_ptr).table.as_ptr(), count);
            for row in rows {
                let port = u16::from_be(row.dwLocalPort as u16);
                results.push((port, row.dwOwningPid));
            }
        }
    }
    results
}
