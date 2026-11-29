//! Native `eframe`/`egui` desktop dashboard with custom matte dark theme and tray integration.

pub mod dashboard;
pub mod icons;
pub mod mappings;
pub mod settings;
pub mod theme;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crossbeam_channel::{Receiver, Sender};
use egui::{
    Align, CentralPanel, Color32, CornerRadius, Frame, Layout, Margin, Panel, RichText, Stroke,
    ViewportBuilder, ViewportCommand,
};

use crate::config::{
    AppConfig, ConfigError, icons_dir_for_config, load_config, save_config_atomic,
};
use crate::engine::{ConnectionStatus, EngineCommand, EngineHandle, EngineSnapshot};
use crate::gui::dashboard::DashboardAction;
use crate::gui::icons::IconStore;
use crate::gui::mappings::MappingsState;
use crate::gui::settings::SettingsForm;
use crate::mappings::MappingCatalog;
use crate::tray::{SystemTrayController, UiCommand};

const VISIBLE_REPAINT_INTERVAL: Duration = Duration::from_millis(500);
const HIDDEN_POLL_INTERVAL: Duration = Duration::from_millis(250);
const DEBOUNCE_POLL_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveTab {
    Activity,
    Mappings,
    Settings,
}

/// Validates existing on-disk JSON before atomically writing `cfg`.
///
/// Refuses to overwrite a corrupt `config.json` with `{}` or partial state.
pub fn save_config_safely(cfg: &AppConfig, config_path: &Path) -> Result<(), String> {
    if config_path.exists() {
        match load_config(config_path) {
            Ok(_) => {}
            Err(ConfigError::Parse { source, .. }) => {
                return Err(format!(
                    "Cannot save: existing config.json contains invalid JSON ({source}). Repair or back up the file first."
                ));
            }
            Err(err) => {
                return Err(format!("Cannot save config.json: {err}"));
            }
        }
    }

    save_config_atomic(cfg, config_path).map_err(|err| format!("Failed to save config.json: {err}"))
}

/// Launches the native `eframe`/`egui` desktop dashboard.
pub fn run_gui(
    start_minimized: bool,
    initial_config: AppConfig,
    config_path: PathBuf,
    engine: EngineHandle,
    ui_tx: Sender<UiCommand>,
    ui_rx: Receiver<UiCommand>,
) -> Result<(), String> {
    let viewport = ViewportBuilder::default()
        .with_title("ZenRPC")
        .with_inner_size([760.0, 540.0])
        .with_min_inner_size([700.0, 480.0])
        .with_visible(!start_minimized)
        .with_icon(Arc::new(theme::app_window_icon()));

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "ZenRPC",
        options,
        Box::new(move |cc| {
            theme::install_fonts(&cc.egui_ctx);
            theme::apply_theme(&cc.egui_ctx);

            let tray =
                match SystemTrayController::new(true, engine.clone(), ui_tx, config_path.clone()) {
                    Ok(controller) => Some(controller),
                    Err(err) => {
                        tracing::warn!(
                            error = %err,
                            "system tray unavailable; running GUI without tray icon"
                        );
                        None
                    }
                };

            let visible = if start_minimized && tray.is_none() {
                cc.egui_ctx
                    .send_viewport_cmd(ViewportCommand::Visible(true));
                true
            } else {
                !start_minimized
            };

            Ok(Box::new(ZenRpcApp::new(
                visible,
                initial_config,
                config_path,
                engine,
                tray,
                ui_rx,
            )))
        }),
    )
    .map_err(|err| format!("GUI runtime error: {err}"))
}

struct ZenRpcApp {
    active_tab: ActiveTab,
    config: AppConfig,
    config_path: PathBuf,
    catalog: MappingCatalog,
    engine: EngineHandle,
    tray: Option<SystemTrayController>,
    ui_rx: Receiver<UiCommand>,
    icons: IconStore,
    mappings_state: MappingsState,
    settings_form: SettingsForm,
    dashboard_note: Option<(String, bool)>,
    visible: bool,
    quitting: bool,
    shutdown_sent: bool,
    last_config_version: u64,
}

impl ZenRpcApp {
    fn new(
        visible: bool,
        initial_config: AppConfig,
        config_path: PathBuf,
        engine: EngineHandle,
        tray: Option<SystemTrayController>,
        ui_rx: Receiver<UiCommand>,
    ) -> Self {
        let icons_dir = icons_dir_for_config(&config_path);
        let catalog = MappingCatalog::new(&initial_config.custom_mappings);
        let settings_form = SettingsForm::from_config(&initial_config);
        let last_config_version = engine.snapshot().config_version;

        Self {
            active_tab: ActiveTab::Activity,
            config: initial_config,
            config_path,
            catalog,
            engine,
            tray,
            ui_rx,
            icons: IconStore::new(icons_dir),
            mappings_state: MappingsState::default(),
            settings_form,
            dashboard_note: None,
            visible,
            quitting: false,
            shutdown_sent: false,
            last_config_version,
        }
    }

    fn send_shutdown_once(&mut self) {
        if !self.shutdown_sent {
            self.shutdown_sent = true;
            let _ = self.engine.send(EngineCommand::Shutdown);
        }
    }

    fn apply_updated_config(&mut self, next_cfg: AppConfig) {
        self.catalog = MappingCatalog::new(&next_cfg.custom_mappings);
        self.settings_form = SettingsForm::from_config(&next_cfg);
        self.config = next_cfg.clone();
        let _ = self.engine.send(EngineCommand::ApplyConfig(next_cfg));
    }

    fn reload_local_config(&mut self) {
        match load_config(&self.config_path) {
            Ok(fresh) => {
                self.catalog = MappingCatalog::new(&fresh.custom_mappings);
                self.settings_form = SettingsForm::from_config(&fresh);
                self.config = fresh;
                self.icons.invalidate_all();
                self.mappings_state.clear_feedback();
                self.dashboard_note = Some(("Configuration reloaded.".to_string(), false));
            }
            Err(err) => {
                self.dashboard_note = Some((format!("Reload failed: {err}"), true));
            }
        }
    }

    fn render_top_bar(&mut self, ui: &mut egui::Ui, snapshot: &EngineSnapshot) {
        Panel::top("zenrpc_top_bar")
            .frame(
                Frame::new()
                    .fill(theme::BG_SURFACE)
                    .inner_margin(Margin::symmetric(theme::SPACE_XL as i8, 10)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    // Compact segmented navigation tabs on the left.
                    Frame::new()
                        .fill(theme::BG_CANVAS)
                        .stroke(Stroke::new(1.0, theme::BORDER_HAIRLINE))
                        .corner_radius(CornerRadius::same(theme::CONTROL_RADIUS))
                        .inner_margin(Margin::same(2))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 2.0;
                                for (tab, label) in [
                                    (ActiveTab::Activity, "Activity"),
                                    (ActiveTab::Mappings, "Mappings"),
                                    (ActiveTab::Settings, "Settings"),
                                ] {
                                    if theme::segmented_item(ui, label, self.active_tab == tab)
                                        .clicked()
                                    {
                                        self.active_tab = tab;
                                    }
                                }
                            });
                        });

                    // Quiet status dot + text and optional lock indicator on the right.
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = theme::SPACE_SM;

                        if snapshot.locked {
                            ui.label(
                                RichText::new("Locked")
                                    .font(theme::semibold_font(12.0))
                                    .color(theme::STATUS_RED),
                            );
                            ui.add_space(theme::SPACE_XS);
                        }

                        let (status_color, status_text) = status_indicator(snapshot.status);
                        ui.label(
                            RichText::new(status_text)
                                .font(theme::regular_font(12.5))
                                .color(theme::TEXT_SECONDARY),
                        );
                        theme::status_dot(ui, status_color);
                    });
                });
            });

        // 1px bottom hairline separating top bar from canvas.
        let rect = ui.max_rect();
        let y = ui.cursor().top();
        ui.painter()
            .hline(rect.x_range(), y, Stroke::new(1.0, theme::BORDER_HAIRLINE));
    }
}

impl eframe::App for ZenRpcApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if let Some(tray) = self.tray.as_mut() {
            tray.poll_events();
            let snap = self.engine.snapshot();
            tray.sync_from_snapshot(&snap);
        }

        while let Ok(cmd) = self.ui_rx.try_recv() {
            match cmd {
                UiCommand::ShowWindow => {
                    self.visible = true;
                    ctx.send_viewport_cmd(ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(ViewportCommand::Focus);
                    ctx.request_repaint();
                }
                UiCommand::Quit => {
                    self.quitting = true;
                    self.send_shutdown_once();
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            }
        }

        if ctx.input(|i| i.viewport().close_requested()) && !self.quitting {
            if self.config.minimize_to_tray && self.tray.is_some() {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                ctx.send_viewport_cmd(ViewportCommand::Visible(false));
                self.visible = false;
            } else {
                self.quitting = true;
                self.send_shutdown_once();
            }
        }

        let delay = if !self.visible {
            HIDDEN_POLL_INTERVAL
        } else if self.active_tab == ActiveTab::Mappings
            && self.mappings_state.has_pending_debounce()
        {
            DEBOUNCE_POLL_INTERVAL
        } else {
            VISIBLE_REPAINT_INTERVAL
        };
        ctx.request_repaint_after(delay);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let snapshot = self.engine.snapshot();
        if snapshot.config_version != self.last_config_version {
            self.last_config_version = snapshot.config_version;
            if let Ok(fresh) = load_config(&self.config_path) {
                self.catalog = MappingCatalog::new(&fresh.custom_mappings);
                self.settings_form = SettingsForm::from_config(&fresh);
                self.config = fresh;
                self.icons.invalidate_all();
            }
        }

        self.render_top_bar(ui, &snapshot);

        CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(theme::BG_CANVAS)
                    .inner_margin(Margin::same(theme::SPACE_XL as i8)),
            )
            .show(ui, |ui| match self.active_tab {
                ActiveTab::Activity => {
                    let now_unix = current_unix_timestamp();
                    if let Some(action) = dashboard::show(
                        ui,
                        &snapshot,
                        &mut self.icons,
                        now_unix,
                        self.dashboard_note.as_ref(),
                    ) {
                        match action {
                            DashboardAction::ToggleRpc => {
                                self.dashboard_note = None;
                                let _ = self.engine.send(EngineCommand::ToggleRpc);
                            }
                            DashboardAction::ToggleLock => {
                                self.dashboard_note = None;
                                let _ = self.engine.send(EngineCommand::ToggleLock);
                            }
                            DashboardAction::ReloadConfig => {
                                let _ = self.engine.send(EngineCommand::ReloadConfig);
                                self.reload_local_config();
                            }
                            DashboardAction::HideToTray => {
                                if self.tray.is_some() {
                                    self.visible = false;
                                    ui.ctx().send_viewport_cmd(ViewportCommand::Visible(false));
                                } else {
                                    self.quitting = true;
                                    self.send_shutdown_once();
                                    ui.ctx().send_viewport_cmd(ViewportCommand::Close);
                                }
                            }
                        }
                    }
                }
                ActiveTab::Mappings => {
                    if let Some(next_cfg) = self.mappings_state.show(
                        ui,
                        &self.config,
                        &self.config_path,
                        &self.catalog,
                        &mut self.icons,
                    ) {
                        self.apply_updated_config(next_cfg);
                    }
                }
                ActiveTab::Settings => {
                    if let Some(next_cfg) =
                        self.settings_form.show(ui, &self.config, &self.config_path)
                    {
                        self.apply_updated_config(next_cfg);
                    }
                }
            });
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        theme::BG_CANVAS.to_normalized_gamma_f32()
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.tray = None;
        self.send_shutdown_once();
    }
}

fn status_indicator(status: ConnectionStatus) -> (Color32, &'static str) {
    match status {
        ConnectionStatus::Connected => (theme::STATUS_EMERALD, "Connected"),
        ConnectionStatus::Connecting => (theme::STATUS_AMBER, "Connecting"),
        ConnectionStatus::Reconnecting => (theme::STATUS_AMBER, "Reconnecting"),
        ConnectionStatus::Paused => (theme::STATUS_AMBER, "Paused"),
        ConnectionStatus::Unconfigured => (theme::STATUS_AMBER, "Client ID needed"),
        ConnectionStatus::Disconnected => (theme::TEXT_MUTED, "Disconnected"),
    }
}

fn current_unix_timestamp() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
