# Killswitch

Lightweight Windows tray utility to inspect active listening TCP ports and kill dev servers cleanly. Built with pure Rust (`egui` + `glow`, zero WebView2).

## Highlights

- **IPv4 and IPv6 listener scan**: Queries both `AF_INET` and `AF_INET6` via Win32 `GetExtendedTcpTable` so `localhost` / `[::1]` dev servers are never missed.
- **Smart categorization**: Groups ports into Dev, Database, Web, AI/MCP, Container, and System.
- **Safe process controls**: Graceful `taskkill` or force kill with optional confirmation, plus HTTP/TCP latency ping.
- **Tray-ready workflow**: Pin favorite ports, watch UP/DOWN activity, edit `substring=label` aliases, configure refresh interval (`1s / 3s / 5s / 10s / Off`), and toggle Start with Windows.
- **Silent Windows calls**: All background commands use `CREATE_NO_WINDOW` with zero console flashes.

## Tech Stack

- Rust, `eframe` / `egui` (`glow` backend), `windows`, `sysinfo`, `tray-icon`

## Build from Source

```powershell
cargo build --release
```

The release binary is output to `target/release/port-killer.exe` (around 4.8 MB).
