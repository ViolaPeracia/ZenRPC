//! Settings tab: hairline-separated Discord, Behavior, and Window & startup controls.

use std::fs;
use std::path::Path;

use egui::{Align, Align2, Label, Layout, RichText, ScrollArea, TextEdit, Ui, Vec2};

use crate::config::{
    AppConfig, MAX_INTERVAL_SECS, MIN_RECONNECT_DELAY_SECS, MIN_UPDATE_INTERVAL_SECS,
    icons_dir_for_config,
};
use crate::gui::{save_config_safely, theme};
use crate::platform;

/// Editable form backing the Settings tab.
#[derive(Debug, Clone)]
pub struct SettingsForm {
    pub client_id: String,
    pub update_interval_text: String,
    pub reconnect_delay_text: String,
    pub clear_on_idle: bool,
    pub show_window_title: bool,
    pub minimize_to_tray: bool,
    pub start_on_login: bool,
    feedback: Option<(String, bool)>,
}

impl SettingsForm {
    /// Initializes form fields from an active [`AppConfig`], optionally syncing
    /// `start_on_login` with the actual OS autostart registry state.
    pub fn from_config(cfg: &AppConfig) -> Self {
        Self::from_config_with_autostart(cfg, cfg.start_on_login)
    }

    /// Initializes form fields from an active [`AppConfig`] with an explicit OS autostart state.
    pub fn from_config_with_autostart(cfg: &AppConfig, start_on_login: bool) -> Self {
        Self {
            client_id: cfg.client_id.clone(),
            update_interval_text: cfg.update_interval.to_string(),
            reconnect_delay_text: cfg.reconnect_delay.to_string(),
            clear_on_idle: cfg.clear_on_idle,
            show_window_title: cfg.show_window_title,
            minimize_to_tray: cfg.minimize_to_tray,
            start_on_login,
            feedback: None,
        }
    }

    /// Returns the current inline status message, if any.
    pub fn feedback(&self) -> Option<(&str, bool)> {
        self.feedback
            .as_ref()
            .map(|(msg, err)| (msg.as_str(), *err))
    }

    /// Validates form fields and builds an updated [`AppConfig`], preserving values > 120s
    /// up to [`MAX_INTERVAL_SECS`].
    pub fn parse_and_validate(&self, base: &AppConfig) -> Result<AppConfig, String> {
        let update_interval = self
            .update_interval_text
            .trim()
            .parse::<u64>()
            .map_err(|_| "Update interval must be a whole number of seconds.".to_string())?;
        if update_interval < MIN_UPDATE_INTERVAL_SECS {
            return Err(format!(
                "Update interval must be at least {MIN_UPDATE_INTERVAL_SECS} seconds (Discord rate limit)."
            ));
        }
        if update_interval > MAX_INTERVAL_SECS {
            return Err(format!(
                "Update interval must be at most {MAX_INTERVAL_SECS} seconds (24 hours)."
            ));
        }

        let reconnect_delay = self
            .reconnect_delay_text
            .trim()
            .parse::<u64>()
            .map_err(|_| "Reconnect delay must be a whole number of seconds.".to_string())?;
        if reconnect_delay < MIN_RECONNECT_DELAY_SECS {
            return Err(format!(
                "Reconnect delay must be at least {MIN_RECONNECT_DELAY_SECS} seconds."
            ));
        }
        if reconnect_delay > MAX_INTERVAL_SECS {
            return Err(format!(
                "Reconnect delay must be at most {MAX_INTERVAL_SECS} seconds (24 hours)."
            ));
        }

        Ok(AppConfig {
            client_id: self.client_id.trim().to_string(),
            update_interval,
            reconnect_delay,
            show_window_title: self.show_window_title,
            clear_on_idle: self.clear_on_idle,
            minimize_to_tray: self.minimize_to_tray,
            start_on_login: self.start_on_login,
            custom_mappings: base.custom_mappings.clone(),
        })
    }

    /// Renders the Settings tab and returns `Some(updated_config)` when saved successfully.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        current_config: &AppConfig,
        config_path: &Path,
        custom_config_override: Option<&Path>,
    ) -> Option<AppConfig> {
        let mut updated_config = None;

        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // Section 1: Discord
                section_heading(ui, "Discord");
                ui.add_space(theme::SPACE_MD);

                setting_row(ui, "Client ID", None, |ui| {
                    ui.add(
                        TextEdit::singleline(&mut self.client_id)
                            .hint_text("Discord Application Client ID")
                            .desired_width(280.0)
                            .min_size(Vec2::new(280.0, theme::CONTROL_HEIGHT))
                            .align(Align2::LEFT_CENTER),
                    );
                });
                ui.add_space(theme::SPACE_MD);

                setting_row(
                    ui,
                    "Update interval (seconds)",
                    Some("Minimum 15 seconds (Discord rate limit)"),
                    |ui| {
                        ui.add(
                            TextEdit::singleline(&mut self.update_interval_text)
                                .desired_width(112.0)
                                .min_size(Vec2::new(112.0, theme::CONTROL_HEIGHT))
                                .align(Align2::LEFT_CENTER),
                        );
                    },
                );
                ui.add_space(theme::SPACE_MD);

                setting_row(
                    ui,
                    "Reconnect delay (seconds)",
                    Some("Minimum 5 seconds"),
                    |ui| {
                        ui.add(
                            TextEdit::singleline(&mut self.reconnect_delay_text)
                                .desired_width(112.0)
                                .min_size(Vec2::new(112.0, theme::CONTROL_HEIGHT))
                                .align(Align2::LEFT_CENTER),
                        );
                    },
                );

                ui.add_space(theme::SPACE_LG);
                theme::hairline_divider(ui);
                ui.add_space(theme::SPACE_LG);

                // Section 2: Behavior
                section_heading(ui, "Behavior");
                ui.add_space(theme::SPACE_MD);

                toggle_row(ui, "Clear presence when idle", &mut self.clear_on_idle);
                ui.add_space(theme::SPACE_MD);
                toggle_row(ui, "Show active window title", &mut self.show_window_title);

                ui.add_space(theme::SPACE_LG);
                theme::hairline_divider(ui);
                ui.add_space(theme::SPACE_LG);

                // Section 3: Window & startup
                section_heading(ui, "Window & startup");
                ui.add_space(theme::SPACE_MD);

                toggle_row(ui, "Hide to tray on close", &mut self.minimize_to_tray);
                ui.add_space(theme::SPACE_MD);
                toggle_row(ui, "Start with Windows", &mut self.start_on_login);

                ui.add_space(theme::SPACE_XL);
                theme::hairline_divider(ui);
                ui.add_space(theme::SPACE_LG);

                // Footer: primary Save changes button + inline feedback + quiet folder links.
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = theme::SPACE_MD;

                    if theme::primary_button(ui, "Save changes").clicked() {
                        match self.parse_and_validate(current_config) {
                            Ok(mut next_cfg) => {
                                // Sync Windows Registry autostart BEFORE persisting config.json so
                                // a registry failure never leaves start_on_login saved as enabled.
                                let autostart_warning =
                                    sync_autostart(next_cfg.start_on_login, custom_config_override);
                                if autostart_warning.is_some() {
                                    let actual = platform::is_autostart_enabled();
                                    next_cfg.start_on_login = actual;
                                    self.start_on_login = actual;
                                }

                                match save_config_safely(&next_cfg, config_path) {
                                    Ok(()) => {
                                        self.client_id = next_cfg.client_id.clone();
                                        self.update_interval_text =
                                            next_cfg.update_interval.to_string();
                                        self.reconnect_delay_text =
                                            next_cfg.reconnect_delay.to_string();
                                        self.feedback = match autostart_warning {
                                            Some(warn) => Some((
                                                format!(
                                                    "Settings saved, but autostart failed: {warn}"
                                                ),
                                                true,
                                            )),
                                            None => Some(("Settings saved.".to_string(), false)),
                                        };
                                        updated_config = Some(next_cfg);
                                    }
                                    Err(err) => {
                                        self.feedback = Some((err, true));
                                    }
                                }
                            }
                            Err(err) => {
                                self.feedback = Some((err, true));
                            }
                        }
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = theme::SPACE_LG;

                        if theme::quiet_link_button(ui, "Open icons folder", theme::TEXT_SECONDARY)
                            .clicked()
                        {
                            let icons_dir = icons_dir_for_config(config_path);
                            if let Err(err) = fs::create_dir_all(&icons_dir) {
                                self.feedback =
                                    Some((format!("Could not create icons folder: {err}"), true));
                            } else if let Err(err) = platform::open_path_externally(&icons_dir) {
                                self.feedback =
                                    Some((format!("Could not open icons folder: {err}"), true));
                            }
                        }

                        if theme::quiet_link_button(ui, "Open config folder", theme::TEXT_SECONDARY)
                            .clicked()
                        {
                            let config_dir = config_path
                                .parent()
                                .filter(|p| !p.as_os_str().is_empty())
                                .unwrap_or_else(|| Path::new("."));
                            if let Err(err) = fs::create_dir_all(config_dir) {
                                self.feedback =
                                    Some((format!("Could not create config folder: {err}"), true));
                            } else if let Err(err) = platform::open_path_externally(config_dir) {
                                self.feedback =
                                    Some((format!("Could not open config folder: {err}"), true));
                            }
                        }
                    });
                });

                if let Some((msg, is_error)) = &self.feedback {
                    ui.add_space(theme::SPACE_SM);
                    let color = if *is_error {
                        theme::STATUS_RED
                    } else {
                        theme::STATUS_EMERALD
                    };
                    ui.add(
                        Label::new(
                            RichText::new(msg)
                                .font(theme::regular_font(12.0))
                                .color(color),
                        )
                        .wrap(),
                    );
                }
            });

        updated_config
    }
}

fn section_heading(ui: &mut Ui, title: &str) {
    ui.label(
        RichText::new(title)
            .font(theme::semibold_font(15.0))
            .color(theme::TEXT_PRIMARY),
    );
}

fn setting_row(ui: &mut Ui, label: &str, helper: Option<&str>, control: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(
                RichText::new(label)
                    .font(theme::regular_font(13.0))
                    .color(theme::TEXT_PRIMARY),
            );
            if let Some(hint) = helper {
                ui.label(
                    RichText::new(hint)
                        .font(theme::regular_font(11.5))
                        .color(theme::TEXT_MUTED),
                );
            }
        });

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            control(ui);
        });
    });
}

fn toggle_row(ui: &mut Ui, label: &str, value: &mut bool) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(label)
                .font(theme::regular_font(13.0))
                .color(theme::TEXT_PRIMARY),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            theme::toggle_switch(ui, value);
        });
    });
}

fn sync_autostart(enabled: bool, custom_config_override: Option<&Path>) -> Option<String> {
    let exe_path = match std::env::current_exe() {
        Ok(path) => path,
        Err(err) => return Some(format!("could not resolve executable path: {err}")),
    };
    platform::set_autostart(enabled, &exe_path, custom_config_override).err()
}
