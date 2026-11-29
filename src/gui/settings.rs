//! Settings tab: hairline-separated Discord, Behavior, and Window & startup controls.

use std::fs;
use std::path::Path;

use egui::{
    Align, Align2, Label, Layout, RichText, ScrollArea, TextEdit, Ui, Vec2,
    scroll_area::ScrollBarVisibility,
};

use crate::config::{
    AppConfig, MAX_INTERVAL_SECS, MIN_RECONNECT_DELAY_SECS, MIN_UPDATE_INTERVAL_SECS,
    PLACEHOLDER_CLIENT_ID, icons_dir_for_config, is_valid_discord_client_id,
};
use crate::gui::dashboard::DISCORD_DEVELOPER_PORTAL_URL;
use crate::gui::{save_config_safely, theme, verify_config_not_corrupt};
use crate::platform;

/// Treats the legacy Python placeholder (`YOUR_CLIENT_ID_HERE`) as an empty Client ID
/// so migrated users can save other Settings without hitting validation errors.
fn normalize_client_id_input(raw: &str) -> &str {
    let trimmed = raw.trim();
    if trimmed == PLACEHOLDER_CLIENT_ID {
        ""
    } else {
        trimmed
    }
}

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
    saved_autostart: bool,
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
            client_id: normalize_client_id_input(&cfg.client_id).to_string(),
            update_interval_text: cfg.update_interval.to_string(),
            reconnect_delay_text: cfg.reconnect_delay.to_string(),
            clear_on_idle: cfg.clear_on_idle,
            show_window_title: cfg.show_window_title,
            minimize_to_tray: cfg.minimize_to_tray,
            start_on_login,
            saved_autostart: start_on_login,
            feedback: None,
        }
    }

    /// Returns the current inline status message, if any.
    pub fn feedback(&self) -> Option<(&str, bool)> {
        self.feedback
            .as_ref()
            .map(|(msg, err)| (msg.as_str(), *err))
    }

    /// Returns `true` when any editable field differs from `current_config` or saved autostart state.
    pub fn has_unsaved_changes(&self, current_config: &AppConfig) -> bool {
        normalize_client_id_input(&self.client_id)
            != normalize_client_id_input(&current_config.client_id)
            || self.update_interval_text.trim() != current_config.update_interval.to_string()
            || self.reconnect_delay_text.trim() != current_config.reconnect_delay.to_string()
            || self.clear_on_idle != current_config.clear_on_idle
            || self.show_window_title != current_config.show_window_title
            || self.minimize_to_tray != current_config.minimize_to_tray
            || self.start_on_login != self.saved_autostart
    }

    /// Validates form fields and builds an updated [`AppConfig`], preserving values > 120s
    /// up to [`MAX_INTERVAL_SECS`].
    pub fn parse_and_validate(&self, base: &AppConfig) -> Result<AppConfig, String> {
        let trimmed_client_id = normalize_client_id_input(&self.client_id);
        if !trimmed_client_id.is_empty() && !is_valid_discord_client_id(trimmed_client_id) {
            return Err(
                "Client ID must be a 17–20 digit Application ID from Discord Developer Portal (or leave blank)."
                    .to_string(),
            );
        }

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
            client_id: trimmed_client_id.to_string(),
            update_interval,
            reconnect_delay,
            show_window_title: self.show_window_title,
            clear_on_idle: self.clear_on_idle,
            minimize_to_tray: self.minimize_to_tray,
            start_on_login: self.start_on_login,
            custom_mappings: base.custom_mappings.clone(),
        })
    }

    /// Renders the Settings tab with a scrollable form body and a sticky bottom action footer.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        current_config: &AppConfig,
        config_path: &Path,
        custom_config_override: Option<&Path>,
    ) -> Option<AppConfig> {
        let mut updated_config = None;
        let mut edited = false;

        // Reserve space at the bottom so Save changes and feedback stay visible at all window sizes.
        let footer_reserve = 74.0;
        let scroll_max_height = (ui.available_height() - footer_reserve).max(140.0);

        ScrollArea::vertical()
            .id_salt("zenrpc_settings_body")
            .max_height(scroll_max_height)
            .auto_shrink([false, false])
            .scroll_bar_visibility(ScrollBarVisibility::VisibleWhenNeeded)
            .show(ui, |ui| {
                // Section 1: Discord
                section_heading(ui, "Discord");
                ui.add_space(theme::SPACE_SM);

                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new("Client ID")
                                .font(theme::regular_font(13.0))
                                .color(theme::TEXT_PRIMARY),
                        );
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = theme::SPACE_XS;
                            ui.label(
                                RichText::new("17–20 digit Application ID from")
                                    .font(theme::regular_font(11.5))
                                    .color(theme::TEXT_MUTED),
                            );
                            if theme::quiet_link_button(
                                ui,
                                "Discord Developer Portal",
                                theme::ACCENT_BLURPLE,
                            )
                            .clicked()
                                && let Err(err) =
                                    platform::open_https_url(DISCORD_DEVELOPER_PORTAL_URL)
                            {
                                self.feedback = Some((err, true));
                            }
                        });
                    });

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(
                                TextEdit::singleline(&mut self.client_id)
                                    .hint_text("e.g. 123456789012345678")
                                    .desired_width(250.0)
                                    .min_size(Vec2::new(250.0, theme::CONTROL_HEIGHT))
                                    .align(Align2::LEFT_CENTER),
                            )
                            .changed()
                        {
                            edited = true;
                        }
                    });
                });
                ui.add_space(theme::SPACE_MD);

                setting_row(
                    ui,
                    "Update interval (seconds)",
                    Some("Minimum 15 seconds (Discord rate limit)"),
                    |ui| {
                        if ui
                            .add(
                                TextEdit::singleline(&mut self.update_interval_text)
                                    .desired_width(112.0)
                                    .min_size(Vec2::new(112.0, theme::CONTROL_HEIGHT))
                                    .align(Align2::LEFT_CENTER),
                            )
                            .changed()
                        {
                            edited = true;
                        }
                    },
                );
                ui.add_space(theme::SPACE_MD);

                setting_row(
                    ui,
                    "Reconnect delay (seconds)",
                    Some("Minimum 5 seconds"),
                    |ui| {
                        if ui
                            .add(
                                TextEdit::singleline(&mut self.reconnect_delay_text)
                                    .desired_width(112.0)
                                    .min_size(Vec2::new(112.0, theme::CONTROL_HEIGHT))
                                    .align(Align2::LEFT_CENTER),
                            )
                            .changed()
                        {
                            edited = true;
                        }
                    },
                );

                ui.add_space(theme::SPACE_MD);
                theme::hairline_divider(ui);
                ui.add_space(theme::SPACE_MD);

                // Section 2: Behavior
                section_heading(ui, "Behavior");
                ui.add_space(theme::SPACE_SM);

                if toggle_row(ui, "Clear presence when idle", &mut self.clear_on_idle) {
                    edited = true;
                }
                ui.add_space(theme::SPACE_SM);
                if toggle_row(ui, "Show active window title", &mut self.show_window_title) {
                    edited = true;
                }

                ui.add_space(theme::SPACE_MD);
                theme::hairline_divider(ui);
                ui.add_space(theme::SPACE_MD);

                // Section 3: Window & startup
                section_heading(ui, "Window & startup");
                ui.add_space(theme::SPACE_SM);

                if toggle_row(ui, "Hide to tray on close", &mut self.minimize_to_tray) {
                    edited = true;
                }
                ui.add_space(theme::SPACE_SM);
                if toggle_row(ui, "Start with Windows", &mut self.start_on_login) {
                    edited = true;
                }
                ui.add_space(theme::SPACE_SM);
            });

        if edited {
            self.feedback = None;
        }

        ui.add_space(theme::SPACE_SM);
        theme::hairline_divider(ui);
        ui.add_space(theme::SPACE_SM);

        // Sticky footer: always-visible Save changes button + unsaved/feedback status + folder links.
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = theme::SPACE_MD;

            if theme::primary_button(ui, "Save changes").clicked() {
                match self.parse_and_validate(current_config) {
                    Ok(mut next_cfg) => {
                        // Fail fast on corrupt config.json BEFORE touching the Windows Registry.
                        if let Err(err) = verify_config_not_corrupt(config_path) {
                            self.feedback = Some((err, true));
                        } else {
                            let prev_registry_cmd = platform::read_autostart_command();
                            let desired_cmd = std::env::current_exe().ok().map(|exe| {
                                platform::format_autostart_command(&exe, custom_config_override)
                            });
                            let needs_registry_update = if next_cfg.start_on_login {
                                prev_registry_cmd.as_deref() != desired_cmd.as_deref()
                            } else {
                                prev_registry_cmd.is_some()
                            };

                            // Sync Registry before saving so Registry failures never persist
                            // `start_on_login: true`, and roll back Registry if saving config fails.
                            let mut registry_modified = false;
                            let autostart_warning = if needs_registry_update {
                                match sync_autostart(
                                    next_cfg.start_on_login,
                                    custom_config_override,
                                ) {
                                    None => {
                                        registry_modified = true;
                                        None
                                    }
                                    Some(warn) => {
                                        let actual = platform::is_autostart_enabled();
                                        next_cfg.start_on_login = actual;
                                        self.start_on_login = actual;
                                        Some(warn)
                                    }
                                }
                            } else {
                                None
                            };

                            match save_config_safely(&next_cfg, config_path) {
                                Ok(()) => {
                                    self.client_id = next_cfg.client_id.clone();
                                    self.update_interval_text =
                                        next_cfg.update_interval.to_string();
                                    self.reconnect_delay_text =
                                        next_cfg.reconnect_delay.to_string();
                                    self.saved_autostart = next_cfg.start_on_login;
                                    self.feedback = match autostart_warning {
                                        Some(warn) => Some((
                                            format!("Settings saved, but autostart failed: {warn}"),
                                            true,
                                        )),
                                        None => Some(("Settings saved.".to_string(), false)),
                                    };
                                    updated_config = Some(next_cfg);
                                }
                                Err(err) => {
                                    let mut msg = err;
                                    if registry_modified {
                                        if let Err(rollback_err) =
                                            platform::restore_autostart_command(
                                                prev_registry_cmd.as_deref(),
                                            )
                                        {
                                            tracing::warn!(
                                                error = %rollback_err,
                                                "failed to roll back Windows autostart Registry value after config save error"
                                            );
                                            msg = format!(
                                                "{msg} Warning: could not revert Start with Windows in Registry ({rollback_err})."
                                            );
                                        }
                                        let actual = platform::is_autostart_enabled();
                                        self.saved_autostart = actual;
                                        self.start_on_login = actual;
                                    }
                                    self.feedback = Some((msg, true));
                                }
                            }
                        }
                    }
                    Err(err) => {
                        self.feedback = Some((err, true));
                    }
                }
            }

            if self.feedback.is_none() && self.has_unsaved_changes(current_config) {
                ui.label(
                    RichText::new("Unsaved changes")
                        .font(theme::regular_font(12.0))
                        .color(theme::STATUS_AMBER),
                );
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
                        self.feedback = Some((format!("Could not open icons folder: {err}"), true));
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
            ui.add_space(theme::SPACE_XS);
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

fn toggle_row(ui: &mut Ui, label: &str, value: &mut bool) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(label)
                .font(theme::regular_font(13.0))
                .color(theme::TEXT_PRIMARY),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if theme::toggle_switch(ui, label, value).changed() {
                changed = true;
            }
        });
    });
    changed
}

fn sync_autostart(enabled: bool, custom_config_override: Option<&Path>) -> Option<String> {
    let exe_path = match std::env::current_exe() {
        Ok(path) => path,
        Err(err) => return Some(format!("could not resolve executable path: {err}")),
    };
    platform::set_autostart(enabled, &exe_path, custom_config_override).err()
}
