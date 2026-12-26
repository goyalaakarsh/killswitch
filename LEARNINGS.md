# Port Killer — Learnings Log

Living log of verified facts, gotchas, mistakes, and fixes encountered while building `port-killer` in `E:\Projects\port-killer`.

## 2026-12-26 — Environment & Pre-Flight
- **Active workspace vs target folder:** Conversation workspace is `e:\Projects\AakarshGoyal`; user wants all new projects inside `E:\Projects\<name>`.
- **Rust missing:** `rustc`, `cargo`, and `rustup` are not installed (neither on `PATH` nor in `%USERPROFILE%\.cargo\bin`).
- **VS C++ Build Tools missing:** `vswhere.exe` exists at `C:\Program Files (x86)\Microsoft Visual Studio\Installer\vswhere.exe`, but `-all -products *` returned `[]` (no VS or Build Tools installed). Required for `x86_64-pc-windows-msvc` linking (`link.exe`, Windows SDK).
- **`winget` inside sandbox:** Fails with `ResourceUnavailable: The file cannot be accessed by the system` inside standard sandbox (WindowsApps alias). Must run outside sandbox.
- **Node/pnpm ready:** Node `v22.22.2`, pnpm `11.21.0`.

## 2026-12-26 — Architecture Decisions (Pre-Verified)
- **Stack:** Pure Rust `eframe` / `egui` + `windows` crate (`GetExtendedTcpTable`) + `sysinfo` + `tray-icon` (single `.exe`, ~10–25 MB RAM, zero WebView2).
- **Windows `cwd` gotcha:** `sysinfo` cannot reliably fetch another process's `cwd` on Windows without undocumented NT APIs (`NtQueryInformationProcess`). Solution: infer project/repo label from `process.cmd()` + `process.exe()` path + user-editable aliases.
- **Network byte order:** `MIB_TCPROW_OWNER_PID::dwLocalPort` is big-endian; convert with `u16::from_be(row.dwLocalPort as u16)`.
- **IPv4 + IPv6:** Query both `AF_INET` (`MIB_TCPTABLE_OWNER_PID`) and `AF_INET6` (`MIB_TCP6TABLE_OWNER_PID`) so `localhost` listeners bound to `[::1]` or `[::]` (common in Node/Vite/Next.js) are never missed.
