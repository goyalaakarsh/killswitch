#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod scanner;
mod tray;

use config::AppConfig;
use eframe::egui;
use scanner::{ping_port, PortCategory, PortEntry, PortScanner};
use std::collections::{BTreeMap, HashSet};
use std::process::Command;
#[cfg(windows)]
use std::os::windows::process::CommandExt;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn silent_cmd(prog: &str) -> Command {
    let mut c = Command::new(prog);
    #[cfg(windows)]
    c.creation_flags(CREATE_NO_WINDOW);
    c
}
use std::time::{Duration, Instant};
use tray::{AppTray, TrayAction};

fn main() -> eframe::Result {
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).ok();
    let mut vp = egui::ViewportBuilder::default()
        .with_title("Killswitch")
        .with_inner_size([920.0, 620.0])
        .with_min_inner_size([640.0, 400.0]);
    if let Some(ic) = icon {
        vp = vp.with_icon(ic);
    }
    let options = eframe::NativeOptions {
        viewport: vp,
        ..Default::default()
    };

    eframe::run_native(
        "Killswitch",
        options,
        Box::new(|cc| {
            let mut fonts = egui::FontDefinitions::default();
            fonts.font_data.insert(
                "instrument_sans".to_owned(),
                std::sync::Arc::new(egui::FontData::from_static(include_bytes!(
                    "../assets/InstrumentSans.ttf"
                ))),
            );
            fonts
                .families
                .entry(egui::FontFamily::Proportional)
                .or_default()
                .insert(0, "instrument_sans".to_owned());
            cc.egui_ctx.set_fonts(fonts);
            let mut visuals = egui::Visuals::dark();
            visuals.panel_fill = egui::Color32::from_rgb(15, 16, 15);
            visuals.window_fill = egui::Color32::from_rgb(22, 24, 22);
            visuals.extreme_bg_color = egui::Color32::from_rgb(11, 12, 11);
            visuals.selection.bg_fill = egui::Color32::from_rgba_unmultiplied(244, 63, 94, 65);
            visuals.selection.stroke = egui::Stroke::new(1.0, egui::Color32::from_rgb(251, 113, 133));
            visuals.widgets.noninteractive.bg_fill = egui::Color32::from_rgb(22, 24, 22);
            visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, egui::Color32::from_rgb(34, 38, 34));
            visuals.widgets.inactive.bg_fill = egui::Color32::from_rgb(26, 29, 26);
            visuals.widgets.hovered.bg_fill = egui::Color32::from_rgb(36, 41, 36);
            visuals.widgets.active.bg_fill = egui::Color32::from_rgb(244, 63, 94);
            visuals.hyperlink_color = egui::Color32::from_rgb(253, 164, 175);
            cc.egui_ctx.set_visuals(visuals);
            Ok(Box::new(PortKillerApp::new()))
        }),
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CatFilter {
    All,
    Pinned,
    Dev,
    AiMcp,
    Database,
    Web,
    Container,
}

struct PortKillerApp {
    cfg: AppConfig,
    scanner: PortScanner,
    tray: Option<AppTray>,
    entries: Vec<PortEntry>,
    prev_pinned_live: HashSet<u16>,
    event_log: Vec<String>,
    show_events: bool,
    filter: String,
    cat_filter: CatFilter,
    show_settings: bool,
    pinned_input: String,
    roots_input: String,
    aliases_input: String,
    start_on_boot: bool,
    confirm_target: Option<(u32, String)>,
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
        let prev_pinned_live: HashSet<u16> = entries
            .iter()
            .filter(|e| e.is_pinned)
            .map(|e| e.port)
            .collect();
        let tray = AppTray::new().ok();

        Self {
            cfg,
            scanner,
            tray,
            entries,
            prev_pinned_live,
            event_log: Vec::new(),
            show_events: false,
            filter: String::new(),
            cat_filter: CatFilter::All,
            show_settings: false,
            pinned_input,
            roots_input,
            aliases_input,
            start_on_boot,
            confirm_target: None,
            status: None,
            last_refresh: Instant::now(),
            quitting: false,
        }
    }

    fn refresh(&mut self) {
        let next = self.scanner.scan(&self.cfg);
        if self.cfg.notify_port_changes {
            let now_live: HashSet<u16> =
                next.iter().filter(|e| e.is_pinned).map(|e| e.port).collect();
            for p in now_live.difference(&self.prev_pinned_live) {
                self.event_log.insert(0, format!("UP   :{p} started listening"));
            }
            for p in self.prev_pinned_live.difference(&now_live) {
                self.event_log.insert(0, format!("DOWN :{p} stopped listening"));
            }
            self.event_log.truncate(40);
            self.prev_pinned_live = now_live;
        }
        self.entries = next;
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
        handle_zoom(&ctx);
        if ctx.input(|i| i.viewport().close_requested()) && self.tray.is_some() && !self.quitting {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }

        self.handle_tray(&ctx);

        if self.cfg.auto_refresh_secs > 0 {
            let interval = Duration::from_secs(self.cfg.auto_refresh_secs);
            if self.last_refresh.elapsed() >= interval {
                self.refresh();
            }
        }
        ctx.request_repaint_after(Duration::from_millis(500));

        if let Some((_, _, at)) = &self.status {
            if at.elapsed() > Duration::from_secs(6) {
                self.status = None;
            }
        }

        let mut pending_kill_pid: Option<(u32, String)> = None;
        let mut pending_kill_graceful: Option<u32> = None;
        let mut pending_kill_tree: Option<u32> = None;
        let mut pending_kill_project: Option<Vec<u32>> = None;
        let mut pending_toggle_pin: Option<u16> = None;
        let mut pending_ping: Option<u16> = None;
        let mut pending_status: Option<(String, bool)> = None;

        egui::Panel::top("top_bar").show(ui, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.heading("Killswitch");
                ui.add_space(6.0);
                ui.add(
                    egui::TextEdit::singleline(&mut self.filter)
                        .hint_text("Filter port, process, project, cmd...")
                        .desired_width(230.0),
                );
                if ui.button("Refresh").clicked() {
                    self.refresh();
                }
                if ui.checkbox(&mut self.cfg.show_system, "System").changed() {
                    self.cfg.save();
                }
                if ui
                    .selectable_label(self.show_events, format!("Events ({})", self.event_log.len()))
                    .clicked()
                {
                    self.show_events = !self.show_events;
                }
                if ui
                    .selectable_label(self.show_settings, "Settings")
                    .clicked()
                {
                    self.show_settings = !self.show_settings;
                }
            });
            ui.add_space(3.0);
            ui.horizontal(|ui| {
                for (c, label) in [
                    (CatFilter::All, "All"),
                    (CatFilter::Pinned, "Pinned"),
                    (CatFilter::Dev, "Dev"),
                    (CatFilter::AiMcp, "AI/MCP"),
                    (CatFilter::Database, "Database"),
                    (CatFilter::Web, "Web"),
                    (CatFilter::Container, "Container"),
                ] {
                    if ui.selectable_label(self.cat_filter == c, label).clicked() {
                        self.cat_filter = c;
                    }
                }
                ui.separator();
                ui.label(egui::RichText::new("Refresh:").weak());
                for (secs, label) in [(1, "1s"), (3, "3s"), (5, "5s"), (10, "10s"), (0, "Off")] {
                    if ui
                        .selectable_label(self.cfg.auto_refresh_secs == secs, label)
                        .clicked()
                    {
                        self.cfg.auto_refresh_secs = secs;
                        self.cfg.save();
                    }
                }
            });
            ui.add_space(4.0);
        });

        if self.show_events {
            egui::Panel::top("events_panel").show(ui, |ui| {
                ui.add_space(3.0);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Watched Port Activity").strong());
                    if ui.small_button("Clear").clicked() {
                        self.event_log.clear();
                    }
                });
                if self.event_log.is_empty() {
                    ui.label(egui::RichText::new("No pinned port transitions yet.").weak());
                } else {
                    for line in self.event_log.iter().take(6) {
                        ui.label(line);
                    }
                }
                ui.add_space(3.0);
            });
        }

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
                ui.label(
                    egui::RichText::new("Project aliases (substring=label, one per line):")
                        .strong(),
                );
                ui.add(
                    egui::TextEdit::multiline(&mut self.aliases_input)
                        .desired_rows(2)
                        .desired_width(f32::INFINITY),
                );
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.cfg.confirm_kill, "Confirm before force kill");
                    ui.checkbox(&mut self.cfg.notify_port_changes, "Log watched port changes");
                    if ui.checkbox(&mut self.start_on_boot, "Start with Windows").changed() {
                        set_autostart(self.start_on_boot);
                        pending_status = Some((
                            if self.start_on_boot {
                                "Enabled Start with Windows".into()
                            } else {
                                "Disabled Start with Windows".into()
                            },
                            false,
                        ));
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
                        pending_status = Some(("Settings saved.".to_string(), false));
                    }
                });
                ui.add_space(6.0);
                ui.separator();
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("Killswitch v0.1.0 · Built by")
                            .size(11.0)
                            .color(egui::Color32::from_rgb(138, 138, 148)),
                    );
                    ui.hyperlink_to(
                        egui::RichText::new("Aakarsh Goyal")
                            .size(11.0)
                            .color(egui::Color32::from_rgb(220, 220, 228)),
                        "https://aakarshgoyal.in",
                    );
                });
                ui.add_space(4.0);
            });
        }

        if let Some((pid, label)) = self.confirm_target.clone() {
            egui::Panel::bottom("confirm_bar").show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.colored_label(
                        egui::Color32::from_rgb(245, 190, 65),
                        format!("Confirm kill {label} (PID {pid})?"),
                    );
                    if ui.button("Yes, Force Kill").clicked() {
                        let _ = self.scanner.kill_pid_force(pid);
                        self.confirm_target = None;
                        self.refresh();
                    }
                    if ui.button("Cancel").clicked() {
                        self.confirm_target = None;
                    }
                });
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
                                if ui
                                    .small_button(if r.is_pinned { "★" } else { "☆" })
                                    .on_hover_text("Pin / watch port")
                                    .clicked()
                                {
                                    pending_toggle_pin = Some(r.port);
                                }
                                let port_text = if r.is_pinned {
                                    egui::RichText::new(format!(":{}", r.port))
                                        .strong()
                                        .color(egui::Color32::from_rgb(245, 190, 65))
                                } else {
                                    egui::RichText::new(format!(":{}", r.port)).strong()
                                };
                                ui.add_sized([58.0, 20.0], egui::Label::new(port_text));
                                ui.add_sized(
                                    [62.0, 20.0],
                                    egui::Label::new(
                                        egui::RichText::new(r.category.label())
                                            .color(category_color(r.category)),
                                    ),
                                );
                                ui.add_sized(
                                    [42.0, 20.0],
                                    egui::Label::new(egui::RichText::new(r.proto_label()).weak()),
                                );

                                let proc_label = ui.add_sized(
                                    [185.0, 20.0],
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
                                    [66.0, 20.0],
                                    egui::Label::new(format!("{:.1} MB", r.memory_mb)),
                                );

                                if r.child_count > 0 {
                                    ui.label(
                                        egui::RichText::new(format!("+{}", r.child_count)).weak(),
                                    );
                                }

                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui
                                            .small_button("Kill")
                                            .on_hover_text("Force kill PID")
                                            .clicked()
                                        {
                                            pending_kill_pid =
                                                Some((r.pid, r.process_name.clone()));
                                        }
                                        if ui
                                            .small_button("Stop")
                                            .on_hover_text("Graceful stop (taskkill)")
                                            .clicked()
                                        {
                                            pending_kill_graceful = Some(r.pid);
                                        }
                                        if r.child_count > 0
                                            && ui
                                                .small_button("Tree")
                                                .on_hover_text("Kill process + child tree")
                                                .clicked()
                                        {
                                            pending_kill_tree = Some(r.pid);
                                        }
                                        if ui
                                            .small_button("Ping")
                                            .on_hover_text("Probe HTTP/TCP latency")
                                            .clicked()
                                        {
                                            pending_ping = Some(r.port);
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

        if let Some((msg, is_err)) = pending_status {
            self.set_status(msg, is_err);
        }
        if let Some(port) = pending_toggle_pin {
            if let Some(pos) = self.cfg.pinned_ports.iter().position(|&p| p == port) {
                self.cfg.pinned_ports.remove(pos);
                self.set_status(format!("Unpinned :{port}"), false);
            } else {
                self.cfg.pinned_ports.push(port);
                self.cfg.pinned_ports.sort_unstable();
                self.set_status(format!("Pinned & watching :{port}"), false);
            }
            self.pinned_input = self
                .cfg
                .pinned_ports
                .iter()
                .map(|p| p.to_string())
                .collect::<Vec<_>>()
                .join(", ");
            self.cfg.save();
            self.refresh();
        } else if let Some(port) = pending_ping {
            let res = ping_port(port);
            self.set_status(res, false);
        } else if let Some(pid) = pending_kill_graceful {
            match self.scanner.kill_pid_graceful(pid) {
                Ok(msg) => self.set_status(msg, false),
                Err(err) => self.set_status(err, true),
            }
            self.refresh();
        } else if let Some((pid, name)) = pending_kill_pid {
            if self.cfg.confirm_kill {
                self.confirm_target = Some((pid, name));
            } else {
                match self.scanner.kill_pid_force(pid) {
                    Ok(msg) => self.set_status(msg, false),
                    Err(err) => self.set_status(err, true),
                }
                self.refresh();
            }
        } else if let Some(pid) = pending_kill_tree {
            match self.scanner.kill_tree(pid) {
                Ok(msg) => self.set_status(msg, false),
                Err(err) => self.set_status(err, true),
            }
            self.refresh();
        } else if let Some(mut unique) = pending_kill_project {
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
            self.set_status(
                format!("Stopped {ok_count} tree(s), {fail_count} failed."),
                fail_count > 0,
            );
            self.refresh();
        }
    }
}

impl PortKillerApp {
    fn matches_filter(&self, entry: &PortEntry) -> bool {
        if !self.cfg.show_system && entry.is_system {
            return false;
        }
        let cat_ok = match self.cat_filter {
            CatFilter::All => true,
            CatFilter::Pinned => entry.is_pinned,
            CatFilter::Dev => entry.category == PortCategory::Dev,
            CatFilter::AiMcp => entry.category == PortCategory::AiMcp,
            CatFilter::Database => entry.category == PortCategory::Database,
            CatFilter::Web => entry.category == PortCategory::WebServer,
            CatFilter::Container => entry.category == PortCategory::Container,
        };
        if !cat_ok {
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

fn category_color(c: PortCategory) -> egui::Color32 {
    match c {
        PortCategory::Dev => egui::Color32::from_rgb(100, 190, 250),
        PortCategory::Database => egui::Color32::from_rgb(245, 175, 70),
        PortCategory::WebServer => egui::Color32::from_rgb(110, 215, 140),
        PortCategory::AiMcp => egui::Color32::from_rgb(185, 130, 250),
        PortCategory::Container => egui::Color32::from_rgb(90, 210, 215),
        PortCategory::System => egui::Color32::from_rgb(145, 145, 155),
        PortCategory::Other => egui::Color32::from_rgb(175, 175, 185),
    }
}

const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";

fn is_autostart_enabled() -> bool {
    silent_cmd("reg")
        .args(["query", RUN_KEY, "/v", "PortKiller"])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn set_autostart(enable: bool) {
    if enable {
        if let Ok(exe) = std::env::current_exe() {
            let val = format!("\"{}\"", exe.display());
            let _ = silent_cmd("reg")
                .args(["add", RUN_KEY, "/v", "PortKiller", "/t", "REG_SZ", "/d", &val, "/f"])
                .output();
        }
    } else {
        let _ = silent_cmd("reg")
            .args(["delete", RUN_KEY, "/v", "PortKiller", "/f"])
            .output();
    }
}

fn handle_zoom(ctx: &egui::Context) {
    let mut z = ctx.zoom_factor();
    let mut changed = false;
    ctx.input(|i| {
        if i.modifiers.ctrl || i.modifiers.command {
            if i.key_pressed(egui::Key::Plus) || i.key_pressed(egui::Key::Equals) {
                z += 0.1;
                changed = true;
            }
            if i.key_pressed(egui::Key::Minus) {
                z -= 0.1;
                changed = true;
            }
            if i.key_pressed(egui::Key::Num0) {
                z = 1.0;
                changed = true;
            }
            if i.smooth_scroll_delta.y.abs() > 0.5 {
                z += if i.smooth_scroll_delta.y > 0.0 { 0.06 } else { -0.06 };
                changed = true;
            }
        }
    });
    if changed {
        ctx.set_zoom_factor(z.clamp(0.6, 2.0));
    }
}
