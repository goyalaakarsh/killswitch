#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod scanner;
mod tray;

use config::AppConfig;
use eframe::egui;
use scanner::{PortEntry, PortScanner};
use std::collections::BTreeMap;
use std::process::Command;
use std::time::{Duration, Instant};
use tray::{AppTray, TrayAction};

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Port Killer")
            .with_inner_size([780.0, 560.0])
            .with_min_inner_size([560.0, 360.0]),
        ..Default::default()
    };

    eframe::run_native(
        "Port Killer",
        options,
        Box::new(|_cc| Ok(Box::new(PortKillerApp::new()))),
    )
}

struct PortKillerApp {
    cfg: AppConfig,
    scanner: PortScanner,
    tray: Option<AppTray>,
    entries: Vec<PortEntry>,
    filter: String,
    show_settings: bool,
    pinned_input: String,
    roots_input: String,
    aliases_input: String,
    start_on_boot: bool,
    status: Option<(String, bool, Instant)>,
    last_refresh: Instant,
    quitting: bool,
}

impl PortKillerApp {
    fn new() -> Self {
        let cfg = AppConfig::load();
        let pinned_input = cfg
            .pinned_ports
            .iter()
            .map(|p| p.to_string())
            .collect::<Vec<_>>()
            .join(", ");
        let roots_input = cfg.dev_roots.join("\n");
        let aliases_input = cfg
            .aliases
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join("\n");
        let start_on_boot = is_autostart_enabled();

        let mut scanner = PortScanner::new();
        let entries = scanner.scan(&cfg);
        let tray = AppTray::new().ok();

        Self {
            cfg,
            scanner,
            tray,
            entries,
            filter: String::new(),
            show_settings: false,
            pinned_input,
            roots_input,
            aliases_input,
            start_on_boot,
            status: None,
            last_refresh: Instant::now(),
            quitting: false,
        }
    }

    fn refresh(&mut self) {
        self.entries = self.scanner.scan(&self.cfg);
        self.last_refresh = Instant::now();
    }

    fn set_status(&mut self, msg: String, is_err: bool) {
        self.status = Some((msg, is_err, Instant::now()));
    }

    fn handle_tray(&mut self, ctx: &egui::Context) {
        let action = self.tray.as_ref().and_then(|t| t.poll());
        if let Some(act) = action {
            match act {
                TrayAction::Show => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                TrayAction::Refresh => self.refresh(),
                TrayAction::Quit => {
                    self.quitting = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
    }
}

impl eframe::App for PortKillerApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        // Minimize to tray on window close (when tray initialized)
        if ctx.input(|i| i.viewport().close_requested()) && self.tray.is_some() && !self.quitting {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }

        self.handle_tray(&ctx);

        let interval = Duration::from_secs(self.cfg.auto_refresh_secs.max(1));
        if self.last_refresh.elapsed() >= interval {
            self.refresh();
        }
        ctx.request_repaint_after(Duration::from_millis(500));

        // Clear status toast after 5s
        if let Some((_, _, at)) = &self.status {
            if at.elapsed() > Duration::from_secs(5) {
                self.status = None;
            }
        }

        let mut pending_kill_pid: Option<u32> = None;
        let mut pending_kill_tree: Option<u32> = None;
        let mut pending_kill_project: Option<Vec<u32>> = None;
        let mut pending_status: Option<(String, bool)> = None;

        egui::Panel::top("top_bar").show(ui, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.heading("Port Killer");
                ui.add_space(8.0);
                ui.add(
                    egui::TextEdit::singleline(&mut self.filter)
                        .hint_text("Filter port, process, project, cmd...")
                        .desired_width(260.0),
                );
                if ui.button("Refresh").clicked() {
                    self.refresh();
                }
                if ui
                    .checkbox(&mut self.cfg.show_system, "System")
                    .changed()
                {
                    self.cfg.save();
                }
                if ui
                    .selectable_label(self.show_settings, "Settings")
                    .clicked()
                {
                    self.show_settings = !self.show_settings;
                }
            });
            ui.add_space(4.0);
        });

        if self.show_settings {
            egui::Panel::top("settings_panel").show(ui, |ui| {
                ui.add_space(4.0);
                ui.label(egui::RichText::new("Pinned watch ports (comma-separated):").strong());
                ui.text_edit_singleline(&mut self.pinned_input);
                ui.add_space(4.0);
                ui.label(egui::RichText::new("Dev root folders (one per line):").strong());
                ui.add(
                    egui::TextEdit::multiline(&mut self.roots_input)
                        .desired_rows(2)
                        .desired_width(f32::INFINITY),
                );
                ui.add_space(4.0);
                ui.label(egui::RichText::new("Project aliases (substring=label, one per line):").strong());
                ui.add(
                    egui::TextEdit::multiline(&mut self.aliases_input)
                        .desired_rows(2)
                        .desired_width(f32::INFINITY),
                );
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui.checkbox(&mut self.start_on_boot, "Start with Windows").changed() {
                        set_autostart(self.start_on_boot);
                        self.set_status(
                            if self.start_on_boot {
                                "Enabled Start with Windows".into()
                            } else {
                                "Disabled Start with Windows".into()
                            },
                            false,
                        );
                    }
                    if ui.button("Save Settings").clicked() {
                        self.cfg.pinned_ports = self
                            .pinned_input
                            .split(',')
                            .filter_map(|s| s.trim().parse::<u16>().ok())
                            .collect();
                        self.cfg.dev_roots = self
                            .roots_input
                            .lines()
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                            .collect();
                        self.cfg.aliases = self
                            .aliases_input
                            .lines()
                            .filter_map(|line| {
                                let (k, v) = line.split_once('=')?;
                                let k = k.trim();
                                let v = v.trim();
                                if k.is_empty() || v.is_empty() {
                                    None
                                } else {
                                    Some((k.to_string(), v.to_string()))
                                }
                            })
                            .collect();
                        self.cfg.save();
                        self.refresh();
                        self.set_status("Settings saved.".to_string(), false);
                    }
                    ui.label(format!(
                        "Auto-refresh: {}s",
                        self.cfg.auto_refresh_secs
                    ));
                });
                ui.add_space(4.0);
            });
        }

        egui::Panel::bottom("status_bar").show(ui, |ui| {
            ui.horizontal(|ui| {
                if let Some((msg, is_err, _)) = &self.status {
                    let color = if *is_err {
                        egui::Color32::from_rgb(230, 85, 75)
                    } else {
                        egui::Color32::from_rgb(90, 195, 115)
                    };
                    ui.colored_label(color, msg);
                } else {
                    let shown = self
                        .entries
                        .iter()
                        .filter(|e| self.matches_filter(e))
                        .count();
                    ui.label(format!(
                        "{shown} listening port(s) shown ({} total)",
                        self.entries.len()
                    ));
                }
            });
        });

        egui::CentralPanel::default().show(ui, |ui| {
            // Group visible entries by project name (keeping pinned projects first)
            let mut groups: BTreeMap<(bool, String), Vec<&PortEntry>> = BTreeMap::new();
            for entry in &self.entries {
                if !self.matches_filter(entry) {
                    continue;
                }
                let has_pin = self
                    .entries
                    .iter()
                    .any(|e| e.project == entry.project && e.is_pinned);
                groups
                    .entry((!has_pin, entry.project.clone()))
                    .or_default()
                    .push(entry);
            }

            if groups.is_empty() {
                ui.centered_and_justified(|ui| {
                    ui.label("No matching listening TCP ports found.");
                });
                return;
            }

            egui::ScrollArea::vertical().show(ui, |ui| {
                for ((_, project), rows) in groups {
                    let pids: Vec<u32> = rows.iter().map(|r| r.pid).collect();
                    let total_mem: f64 = rows.iter().map(|r| r.memory_mb).sum();

                    egui::Frame::group(ui.style()).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new(&project).strong().size(15.0));
                            ui.label(
                                egui::RichText::new(format!(
                                    "({} port(s), {:.1} MB)",
                                    rows.len(),
                                    total_mem
                                ))
                                .weak(),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if rows.len() > 1
                                        && ui
                                            .small_button("Kill Project")
                                            .on_hover_text("Kill all PIDs in this group")
                                            .clicked()
                                    {
                                        pending_kill_project = Some(pids.clone());
                                    }
                                },
                            );
                        });

                        ui.separator();

                        for r in rows {
                            ui.horizontal(|ui| {
                                let port_text = if r.is_pinned {
                                    egui::RichText::new(format!("* :{}", r.port))
                                        .strong()
                                        .color(egui::Color32::from_rgb(245, 190, 65))
                                } else {
                                    egui::RichText::new(format!(":{}", r.port)).strong()
                                };
                                ui.add_sized([74.0, 20.0], egui::Label::new(port_text));
                                ui.add_sized(
                                    [46.0, 20.0],
                                    egui::Label::new(egui::RichText::new(r.proto_label()).weak()),
                                );

                                let proc_label = ui.add_sized(
                                    [200.0, 20.0],
                                    egui::Label::new(format!(
                                        "{} (PID {})",
                                        r.process_name, r.pid
                                    ))
                                    .truncate(),
                                );
                                if !r.cmdline.is_empty() || !r.exe_path.is_empty() {
                                    proc_label.on_hover_text(format!(
                                        "EXE: {}\nCMD: {}",
                                        r.exe_path, r.cmdline
                                    ));
                                }

                                ui.add_sized(
                                    [72.0, 20.0],
                                    egui::Label::new(format!("{:.1} MB", r.memory_mb)),
                                );

                                if r.child_count > 0 {
                                    ui.label(
                                        egui::RichText::new(format!("+{} child", r.child_count))
                                            .weak(),
                                    );
                                }

                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui
                                            .small_button("Kill")
                                            .on_hover_text("Terminate this PID")
                                            .clicked()
                                        {
                                            pending_kill_pid = Some(r.pid);
                                        }
                                        if r.child_count > 0
                                            && ui
                                                .small_button("Tree")
                                                .on_hover_text("Kill process + child tree")
                                                .clicked()
                                        {
                                            pending_kill_tree = Some(r.pid);
                                        }
                                        if ui.small_button("Copy").clicked() {
                                            ctx.copy_text(format!("http://localhost:{}", r.port));
                                            pending_status = Some((
                                                format!("Copied http://localhost:{}", r.port),
                                                false,
                                            ));
                                        }
                                        if ui.small_button("Open").clicked() {
                                            let url = format!("http://localhost:{}", r.port);
                                            let _ = Command::new("cmd")
                                                .args(["/C", "start", "", &url])
                                                .spawn();
                                        }
                                    },
                                );
                            });
                        }
                    });
                    ui.add_space(6.0);
                }
            });
        });

        // Execute deferred actions after UI draw
        if let Some((msg, is_err)) = pending_status {
            self.set_status(msg, is_err);
        }
        if let Some(pid) = pending_kill_pid {
            match self.scanner.kill_pid(pid) {
                Ok(msg) => self.set_status(msg, false),
                Err(err) => self.set_status(err, true),
            }
            self.refresh();
        } else if let Some(pid) = pending_kill_tree {
            match self.scanner.kill_tree(pid) {
                Ok(msg) => self.set_status(msg, false),
                Err(err) => self.set_status(err, true),
            }
            self.refresh();
        } else if let Some(pids) = pending_kill_project {
            let mut unique: Vec<u32> = pids;
            unique.sort_unstable();
            unique.dedup();
            let mut ok_count = 0usize;
            let mut fail_count = 0usize;
            for pid in unique {
                match self.scanner.kill_tree(pid) {
                    Ok(_) => ok_count += 1,
                    Err(_) => fail_count += 1,
                }
            }
            if fail_count > 0 {
                self.set_status(
                    format!("Stopped {ok_count} tree(s), {fail_count} failed."),
                    true,
                );
            } else {
                self.set_status(format!("Stopped {ok_count} process tree(s)."), false);
            }
            self.refresh();
        }
    }
}

impl PortKillerApp {
    fn matches_filter(&self, entry: &PortEntry) -> bool {
        if !self.cfg.show_system && entry.is_system {
            return false;
        }
        let q = self.filter.trim().to_lowercase();
        if q.is_empty() {
            return true;
        }
        entry.port.to_string().contains(&q)
            || entry.pid.to_string().contains(&q)
            || entry.process_name.to_lowercase().contains(&q)
            || entry.project.to_lowercase().contains(&q)
            || entry.cmdline.to_lowercase().contains(&q)
    }
}

const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";

fn is_autostart_enabled() -> bool {
    Command::new("reg")
        .args(["query", RUN_KEY, "/v", "PortKiller"])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn set_autostart(enable: bool) {
    if enable {
        if let Ok(exe) = std::env::current_exe() {
            let val = format!("\"{}\"", exe.display());
            let _ = Command::new("reg")
                .args(["add", RUN_KEY, "/v", "PortKiller", "/t", "REG_SZ", "/d", &val, "/f"])
                .output();
        }
    } else {
        let _ = Command::new("reg")
            .args(["delete", RUN_KEY, "/v", "PortKiller", "/f"])
            .output();
    }
}
