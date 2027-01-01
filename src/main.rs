// No console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use eframe::egui::{self, Color32, RichText};

use windows_tools::actions::{Action, GROUPS};
use windows_tools::hardware::{self, format_bytes};
use windows_tools::runner::{Logger, Msg};
use windows_tools::sysinfo::SystemInfo;

const MAX_LOG_LINES: usize = 5000;
const LIVE_INFO_INTERVAL: Duration = Duration::from_secs(2);
const ORANGE: Color32 = Color32::from_rgb(220, 120, 0);
const RED: Color32 = Color32::from_rgb(220, 60, 60);
const REPO_URL: &str = "https://github.com/diogomcasado/windows_tools_rs";
/// The version in Cargo.toml.
const VERSION: &str = concat!("v", env!("CARGO_PKG_VERSION"));

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Windows Tools")
            .with_inner_size([960.0, 780.0])
            .with_min_inner_size([900.0, 480.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Windows Tools",
        options,
        Box::new(|cc| Ok(Box::new(App::new(&cc.egui_ctx)))),
    )
}

struct LogLine {
    text: String,
    progress: bool,
}

struct App {
    /// Missing until the first read finishes.
    info: Option<SystemInfo>,
    info_tx: Sender<SystemInfo>,
    info_rx: Receiver<SystemInfo>,
    show_key: bool,
    log: Vec<LogLine>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    running: Option<Action>,
    confirming: Option<Action>,
}

impl App {
    fn new(ctx: &egui::Context) -> Self {
        let (tx, rx) = mpsc::channel();
        let (info_tx, info_rx) = mpsc::channel();
        let app = Self {
            info: None,
            info_tx,
            info_rx,
            show_key: false,
            log: Vec::new(),
            tx,
            rx,
            running: None,
            confirming: None,
        };
        app.refresh_info(ctx);
        app
    }

    /// Reads the system information in the background, so the window never freezes.
    fn refresh_info(&self, ctx: &egui::Context) {
        let tx = self.info_tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(SystemInfo::collect());
            ctx.request_repaint();
        });
    }

    fn receive_output(&mut self, ctx: &egui::Context) {
        while let Ok(info) = self.info_rx.try_recv() {
            self.info = Some(info);
        }
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Line(text) => self.log.push(LogLine { text, progress: false }),
                Msg::Progress(text) => match self.log.last_mut() {
                    Some(last) if last.progress => last.text = text,
                    _ => self.log.push(LogLine { text, progress: true }),
                },
                Msg::Finished => {
                    if let Some(action) = self.running.take() {
                        self.log.push(LogLine {
                            text: format!("--- {} finished ---", action.label()),
                            progress: false,
                        });
                    }
                    // The action may have changed what the info panel shows.
                    self.refresh_info(ctx);
                }
            }
        }
        if self.log.len() > MAX_LOG_LINES {
            self.log.drain(..self.log.len() - MAX_LOG_LINES);
        }
    }

    fn start(&mut self, action: Action, ctx: &egui::Context) {
        if self.running.is_some() {
            return;
        }
        self.running = Some(action);
        if !self.log.is_empty() {
            self.log.push(LogLine { text: String::new(), progress: false });
        }
        self.log.push(LogLine {
            text: format!("--- {} ---", action.label()),
            progress: false,
        });

        let log = Logger::new(self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| action.run(&log)));
            if result.is_err() {
                log.line("Internal error: the action stopped unexpectedly.");
            }
            log.finished();
        });
    }

    fn info_panel(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.heading("Windows Tools");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.hyperlink_to("GitHub", REPO_URL);
                ui.label(RichText::new(VERSION).weak());
            });
        });
        ui.add_space(4.0);

        let Some(info) = &self.info else {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Reading system information...");
            });
            ui.add_space(6.0);
            return;
        };

        if !info.is_admin {
            ui.colored_label(
                ORANGE,
                "Not running as administrator: most tools will fail. Restart the app as administrator.",
            );
        }

        ui.horizontal_top(|ui| {
            info_grid(ui, "system_info", |ui| {
                system_rows(ui, info, &mut self.show_key);
            });
            ui.add_space(24.0);
            info_grid(ui, "hardware_info", |ui| {
                hardware_rows(ui, info);
                dns_row(ui, info);
            });
        });
        ui.add_space(6.0);

        // Keeps the memory use current.
        ui.ctx().request_repaint_after(LIVE_INFO_INTERVAL);
    }

    fn tools_panel(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.add_space(6.0);
            for (group, group_actions) in GROUPS {
                ui.label(RichText::new(*group).strong());
                for row in group_actions.chunk_by(|a, b| a.shares_row() && b.shares_row()) {
                    ui.columns(row.len(), |columns| {
                        for (ui, &action) in columns.iter_mut().zip(row) {
                            self.action_button(ui, action, &ctx);
                        }
                    });
                }
                ui.add_space(10.0);
            }
        });
    }

    fn action_button(&mut self, ui: &mut egui::Ui, action: Action, ctx: &egui::Context) {
        // The DNS button for the servers in use stays highlighted.
        let current_dns = self.info.as_ref().and_then(|info| info.dns.as_ref()?.choice);
        let selected = current_dns.is_some_and(|choice| action == Action::SetDns(choice));

        let button = egui::Button::new(action.button_label())
            .selected(selected)
            .min_size(egui::vec2(ui.available_width(), 26.0));
        let response = ui
            .add_enabled(self.running.is_none(), button)
            .on_hover_text(action.description());
        if response.clicked() {
            if action.confirmation().is_some() {
                self.confirming = Some(action);
            } else {
                self.start(action, ctx);
            }
        }
    }

    fn log_panel(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            match self.running {
                Some(action) => {
                    ui.spinner();
                    ui.label(format!("Running: {}", action.label()));
                }
                None => {
                    ui.label("Output");
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Clear").clicked() {
                    self.log.clear();
                }
                if ui.button("Copy").clicked() {
                    let text: Vec<&str> = self.log.iter().map(|l| l.text.as_str()).collect();
                    ui.ctx().copy_text(text.join("\r\n"));
                }
            });
        });
        ui.separator();

        let row_height = ui.text_style_height(&egui::TextStyle::Monospace);
        egui::ScrollArea::both()
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show_rows(ui, row_height, self.log.len(), |ui, rows| {
                for line in &self.log[rows] {
                    ui.add(
                        egui::Label::new(RichText::new(&line.text).monospace())
                            .wrap_mode(egui::TextWrapMode::Extend),
                    );
                }
            });
    }

    fn confirmation_dialog(&mut self, ctx: &egui::Context) {
        let Some(action) = self.confirming else {
            return;
        };
        let mut decision = None;
        let modal = egui::Modal::new(egui::Id::unique("confirm")).show(ctx, |ui| {
            ui.set_max_width(380.0);
            ui.heading(action.label());
            ui.add_space(6.0);
            ui.label(action.confirmation().unwrap_or_default());
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.button("Continue").clicked() {
                    decision = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    decision = Some(false);
                }
            });
        });
        if modal.should_close() && decision.is_none() {
            decision = Some(false);
        }
        if let Some(go) = decision {
            self.confirming = None;
            if go {
                self.start(action, ctx);
            }
        }
    }
}

fn info_grid(ui: &mut egui::Ui, id: &str, rows: impl FnOnce(&mut egui::Ui)) {
    egui::Grid::new(id)
        .num_columns(2)
        .spacing([16.0, 4.0])
        .show(ui, rows);
}

fn info_row(ui: &mut egui::Ui, name: &str, value: impl Into<egui::WidgetText>) {
    ui.label(name);
    ui.label(value);
    ui.end_row();
}

fn system_rows(ui: &mut egui::Ui, info: &SystemInfo, show_key: &mut bool) {
    info_row(ui, "Windows", format!("{} {}", info.windows, info.bitness));
    info_row(
        ui,
        "Computer / user",
        format!("{} / {}", info.computer_name, info.user_name),
    );

    ui.label("Product key");
    ui.horizontal(|ui| match &info.product_key {
        Some(key) => {
            let shown = if *show_key {
                key.clone()
            } else {
                format!("*****-*****-*****-*****-{}", &key[key.len() - 5..])
            };
            ui.monospace(shown);
            let label = if *show_key { "Hide" } else { "Show" };
            if ui.small_button(label).clicked() {
                *show_key = !*show_key;
            }
        }
        None => {
            ui.label("Not detected");
        }
    });
    ui.end_row();

    let firewall = match &info.firewall {
        Some(profiles) => {
            let on: Vec<&str> = profiles
                .iter()
                .filter(|(_, enabled)| *enabled)
                .map(|(name, _)| *name)
                .collect();
            if on.is_empty() {
                RichText::new("Inactive").color(RED)
            } else {
                RichText::new(format!("Active ({})", on.join(", ")))
            }
        }
        None => RichText::new("Not detected"),
    };
    info_row(ui, "Firewall", firewall);
    info_row(ui, "TPM", info.tpm.label());
}

fn hardware_rows(ui: &mut egui::Ui, info: &SystemInfo) {
    info_row(
        ui,
        "Processor",
        format!("{} ({} threads)", info.processor, info.cores),
    );

    let memory = hardware::memory().map_or_else(
        || "Not detected".to_owned(),
        |memory| {
            format!(
                "{} in use of {}",
                format_bytes(memory.total - memory.available),
                format_bytes(memory.total)
            )
        },
    );
    info_row(ui, "Memory", memory);

    if info.gpus.is_empty() {
        info_row(ui, "Graphics", "Not detected");
    }
    for gpu in &info.gpus {
        info_row(
            ui,
            "Graphics",
            format!("{} ({})", gpu.name, format_bytes(gpu.dedicated_memory)),
        );
    }
}

fn dns_row(ui: &mut egui::Ui, info: &SystemInfo) {
    let dns = info
        .dns
        .as_ref()
        .map_or_else(|| "No active connection".to_owned(), |dns| dns.describe());
    info_row(ui, "DNS", dns);
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.receive_output(&ctx);

        egui::Panel::top("info").show(ui, |ui| self.info_panel(ui));
        egui::Panel::left("tools")
            .resizable(false)
            .exact_size(270.0)
            .show(ui, |ui| self.tools_panel(ui));
        egui::CentralPanel::default().show(ui, |ui| self.log_panel(ui));

        self.confirmation_dialog(&ctx);
    }
}
