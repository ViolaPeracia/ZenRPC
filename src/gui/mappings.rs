//! Mappings tab: debounced search, segmented filter, paginated table, and Add/Edit modal.

use std::collections::HashSet;
use std::path::Path;
use std::time::{Duration, Instant};

use egui::{
    Align, Align2, CornerRadius, Frame, Id, Key, Label, Layout, Margin, Modal, RichText,
    ScrollArea, Stroke, TextEdit, Ui, Vec2, scroll_area::ScrollBarVisibility,
};

use crate::config::{
    AppConfig, AppMapping, DISCORD_MAX_BUTTON_LABEL_BYTES, DISCORD_MAX_BUTTONS,
    PresenceActivityType, PresenceButton, TitleRule, is_valid_https_button_url,
};
use crate::gui::icons::{IconStore, import_custom_icon_png};
use crate::gui::{save_config_safely, theme};
use crate::mappings::{MappingCatalog, normalize_lookup_key, sanitize_icon_key, strip_exe_suffix};
use crate::rpc::DISCORD_MIN_FIELD_CHARS;

/// Debounce window for live search queries in milliseconds.
pub const SEARCH_DEBOUNCE: Duration = Duration::from_millis(150);
/// Default number of rows displayed per table page (fits cleanly in the default 760x540 window).
pub const DEFAULT_PAGE_SIZE: usize = 6;

/// Filter selection for the Mappings table toolbar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MappingFilter {
    #[default]
    All,
    Custom,
    Default,
}

/// Flattened mapping row rendered in the Mappings table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MappingRow {
    pub process_key: String,
    pub mapping: AppMapping,
    pub is_custom: bool,
}

/// Builds a deduplicated, sorted table of effective user overrides plus non-overridden defaults.
///
/// Deduplicates cross-platform duplicate stems (for example `firefox` and `firefox.exe`) so
/// Windows users see `.exe` defaults while non-Windows users see extensionless defaults, and a
/// user override like `notepad` cleanly supersedes the built-in `notepad.exe` row.
pub fn build_mapping_rows(catalog: &MappingCatalog) -> Vec<MappingRow> {
    let overrides = catalog.effective_user_overrides();
    let mut seen_stems = HashSet::with_capacity(overrides.len());
    let mut rows = Vec::with_capacity(catalog.builtin_defaults().len() + overrides.len());

    for (key, mapping) in overrides {
        let stem = strip_exe_suffix(key.trim()).to_ascii_lowercase();
        seen_stems.insert(stem);
        rows.push(MappingRow {
            process_key: key,
            mapping,
            is_custom: true,
        });
    }

    // Group non-overridden built-in defaults by stem so platform pairs (`app` vs `app.exe`)
    // collapse into one clear row matching the host OS.
    let mut builtin_by_stem: std::collections::HashMap<String, (&String, &AppMapping)> =
        std::collections::HashMap::with_capacity(catalog.builtin_defaults().len());
    let prefer_exe = cfg!(windows);

    for (key, mapping) in catalog.builtin_defaults() {
        let trimmed = key.trim();
        let stem = strip_exe_suffix(trimmed).to_ascii_lowercase();
        if seen_stems.contains(&stem) {
            continue;
        }
        let has_exe = trimmed.len() != strip_exe_suffix(trimmed).len();
        match builtin_by_stem.get(&stem) {
            None => {
                builtin_by_stem.insert(stem, (key, mapping));
            }
            Some((existing_key, _)) => {
                let existing_trimmed = existing_key.trim();
                let existing_has_exe =
                    existing_trimmed.len() != strip_exe_suffix(existing_trimmed).len();
                let should_replace = (prefer_exe && has_exe && !existing_has_exe)
                    || (!prefer_exe && !has_exe && existing_has_exe);
                if should_replace {
                    builtin_by_stem.insert(stem, (key, mapping));
                }
            }
        }
    }

    for (key, mapping) in builtin_by_stem.into_values() {
        rows.push(MappingRow {
            process_key: key.clone(),
            mapping: mapping.clone(),
            is_custom: false,
        });
    }

    rows.sort_by(|a, b| {
        a.process_key
            .to_ascii_lowercase()
            .cmp(&b.process_key.to_ascii_lowercase())
            .then_with(|| a.process_key.cmp(&b.process_key))
    });
    rows
}

/// Filters mapping rows by source (`All`/`Custom`/`Default`) and case-insensitive search query.
pub fn filter_mapping_rows(
    rows: &[MappingRow],
    query: &str,
    filter: MappingFilter,
) -> Vec<MappingRow> {
    let needle = query.trim().to_ascii_lowercase();

    rows.iter()
        .filter(|row| match filter {
            MappingFilter::All => true,
            MappingFilter::Custom => row.is_custom,
            MappingFilter::Default => !row.is_custom,
        })
        .filter(|row| {
            if needle.is_empty() {
                return true;
            }
            row.process_key.to_ascii_lowercase().contains(&needle)
                || row.mapping.name.to_ascii_lowercase().contains(&needle)
                || row.mapping.detail.to_ascii_lowercase().contains(&needle)
                || row.mapping.icon.to_ascii_lowercase().contains(&needle)
        })
        .cloned()
        .collect()
}

/// Returns `(page_slice, clamped_page_index, total_pages)` where `total_pages >= 1`.
pub fn paginate_slice<T>(items: &[T], page: usize, page_size: usize) -> (&[T], usize, usize) {
    let effective_page_size = page_size.max(1);
    if items.is_empty() {
        return (&[], 0, 1);
    }

    let total_pages = items.len().div_ceil(effective_page_size);
    let clamped_page = page.min(total_pages - 1);
    let start = clamped_page * effective_page_size;
    let end = (start + effective_page_size).min(items.len());
    (&items[start..end], clamped_page, total_pages)
}

/// Persistent UI state for the Mappings tab.
pub struct MappingsState {
    search_input: String,
    applied_query: String,
    last_search_edit: Option<Instant>,
    filter: MappingFilter,
    page: usize,
    page_size: usize,
    cached_rows: Vec<MappingRow>,
    cached_key: Option<(u64, String, MappingFilter)>,
    pending_remove_key: Option<String>,
    modal: Option<MappingModalState>,
    title_rules_modal: Option<TitleRulesModalState>,
    feedback: Option<(String, bool)>,
}

impl Default for MappingsState {
    fn default() -> Self {
        Self {
            search_input: String::new(),
            applied_query: String::new(),
            last_search_edit: None,
            filter: MappingFilter::All,
            page: 0,
            page_size: DEFAULT_PAGE_SIZE,
            cached_rows: Vec::new(),
            cached_key: None,
            pending_remove_key: None,
            modal: None,
            title_rules_modal: None,
            feedback: None,
        }
    }
}

#[derive(Default)]
struct TitleRulesModalState {
    edit_index: Option<usize>,
    process: String,
    title_contains: String,
    display_name: String,
    icon_key: String,
    detail: String,
    hide_title: bool,
    show_builtin_rules: bool,
    error: Option<String>,
}

impl TitleRulesModalState {
    fn clear_form(&mut self) {
        self.edit_index = None;
        self.process.clear();
        self.title_contains.clear();
        self.display_name.clear();
        self.icon_key.clear();
        self.detail.clear();
        self.hide_title = false;
        self.error = None;
    }

    fn load_rule(&mut self, index: usize, rule: &TitleRule) {
        self.edit_index = Some(index);
        self.process = rule.process.clone();
        self.title_contains = rule.title_contains.clone();
        self.display_name = rule.name.clone();
        self.icon_key = rule.icon.clone();
        self.detail = rule.detail.clone();
        self.hide_title = rule.hide_title;
        self.error = None;
    }
}

struct MappingModalState {
    original_key: Option<String>,
    process_key: String,
    display_name: String,
    icon_key: String,
    detail: String,
    hide_title: bool,
    activity_type: PresenceActivityType,
    show_advanced: bool,
    small_image: String,
    small_text: String,
    button_rows: [(String, String); 2],
    error: Option<String>,
    import_notice: Option<String>,
}

impl MappingModalState {
    fn new_empty() -> Self {
        Self {
            original_key: None,
            process_key: String::new(),
            display_name: String::new(),
            icon_key: String::new(),
            detail: String::new(),
            hide_title: false,
            activity_type: PresenceActivityType::Playing,
            show_advanced: false,
            small_image: String::new(),
            small_text: String::new(),
            button_rows: [
                (String::new(), String::new()),
                (String::new(), String::new()),
            ],
            error: None,
            import_notice: None,
        }
    }

    fn from_row(row: &MappingRow) -> Self {
        let mut button_rows = [
            (String::new(), String::new()),
            (String::new(), String::new()),
        ];
        for (idx, btn) in row.mapping.buttons.iter().take(2).enumerate() {
            button_rows[idx] = (btn.label.clone(), btn.url.clone());
        }
        Self {
            original_key: row.is_custom.then(|| row.process_key.clone()),
            process_key: row.process_key.clone(),
            display_name: row.mapping.name.clone(),
            icon_key: row.mapping.icon.clone(),
            detail: row.mapping.detail.clone(),
            hide_title: row.mapping.hide_title,
            activity_type: row.mapping.activity_type,
            show_advanced: false,
            small_image: row.mapping.small_image.clone(),
            small_text: row.mapping.small_text.clone(),
            button_rows,
            error: None,
            import_notice: None,
        }
    }
}

const STARTUP_CORRUPT_SAVE_BLOCKED_MSG: &str = "Configuration failed to load on startup. Click Reload config on the Activity tab first to load your repaired config.json before saving.";

impl MappingsState {
    /// Returns `true` while a search debounce timer is actively waiting to fire.
    pub fn has_pending_debounce(&self) -> bool {
        self.last_search_edit.is_some()
    }

    /// Clears transient feedback banners (for example after a full config reload).
    pub fn clear_feedback(&mut self) {
        self.feedback = None;
        self.pending_remove_key = None;
    }

    /// Renders the Mappings tab and returns `Some(updated_config)` whenever mappings change.
    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ui: &mut Ui,
        config: &AppConfig,
        config_path: &Path,
        catalog: &MappingCatalog,
        catalog_revision: u64,
        startup_config_blocked: bool,
        icons: &mut IconStore,
    ) -> Option<AppConfig> {
        let mut updated_config = None;

        // Flush debounced search query once 150ms has elapsed since last keystroke.
        if let Some(edited_at) = self.last_search_edit
            && edited_at.elapsed() >= SEARCH_DEBOUNCE
        {
            self.applied_query = self.search_input.clone();
            self.page = 0;
            self.last_search_edit = None;
        }

        // Single-row toolbar: search input + segmented filter + Title rules + Add mapping button.
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = theme::SPACE_SM;

            let filter_and_cta_width = 480.0;
            let search_width = (ui.available_width() - filter_and_cta_width).max(140.0);

            let search_resp = ui.add(
                TextEdit::singleline(&mut self.search_input)
                    .hint_text("Search process, app name, or detail")
                    .desired_width(search_width)
                    .min_size(Vec2::new(search_width, theme::CONTROL_HEIGHT))
                    .align(Align2::LEFT_CENTER),
            );
            if search_resp.changed() {
                self.last_search_edit = Some(Instant::now());
            }

            Frame::new()
                .fill(theme::BG_SURFACE)
                .stroke(Stroke::new(1.0, theme::BORDER_HAIRLINE))
                .corner_radius(CornerRadius::same(theme::CONTROL_RADIUS))
                .inner_margin(Margin::same(2))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        for (variant, label) in [
                            (MappingFilter::All, "All"),
                            (MappingFilter::Custom, "Custom"),
                            (MappingFilter::Default, "Default"),
                        ] {
                            if theme::segmented_item(ui, label, self.filter == variant).clicked() {
                                self.filter = variant;
                                self.page = 0;
                                self.pending_remove_key = None;
                            }
                        }
                    });
                });

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = theme::SPACE_SM;

                if theme::primary_button(ui, "Add mapping").clicked() {
                    self.pending_remove_key = None;
                    self.title_rules_modal = None;
                    self.modal = Some(MappingModalState::new_empty());
                }

                let rules_label = format!(
                    "Title rules ({})",
                    active_title_rules_count(config, catalog)
                );
                if theme::secondary_button(ui, &rules_label).clicked() {
                    self.pending_remove_key = None;
                    self.modal = None;
                    self.title_rules_modal = Some(TitleRulesModalState::default());
                }
            });
        });

        if let Some((msg, is_error)) = &self.feedback {
            ui.add_space(theme::SPACE_SM);
            let color = if *is_error {
                theme::STATUS_RED
            } else {
                theme::TEXT_MUTED
            };
            ui.label(
                RichText::new(msg)
                    .font(theme::regular_font(12.0))
                    .color(color),
            );
        }

        ui.add_space(theme::SPACE_MD);

        let cache_valid = self.cached_key.as_ref().is_some_and(|(rev, q, f)| {
            *rev == catalog_revision && *q == self.applied_query && *f == self.filter
        });
        if !cache_valid {
            let all_rows = build_mapping_rows(catalog);
            self.cached_rows = filter_mapping_rows(&all_rows, &self.applied_query, self.filter);
            self.cached_key = Some((catalog_revision, self.applied_query.clone(), self.filter));
        }

        let total_filtered = self.cached_rows.len();
        let (page_rows, clamped_page, total_pages) =
            paginate_slice(&self.cached_rows, self.page, self.page_size);
        let page_row_count = page_rows.len();
        self.page = clamped_page;

        let mut row_to_edit: Option<MappingRow> = None;
        let mut key_to_remove: Option<String> = None;
        let mut next_pending_remove: Option<Option<String>> = None;

        // Reserve space for the sticky pagination footer so it stays visible even at min height (480px).
        let footer_reserve = 46.0;
        let table_budget_h = (ui.available_height() - footer_reserve).max(120.0);

        // Flat bordered table surface (Level 1 — no card-in-card nesting).
        Frame::new()
            .fill(theme::BG_SURFACE)
            .stroke(Stroke::new(1.0, theme::BORDER_HAIRLINE))
            .corner_radius(CornerRadius::same(theme::CARD_RADIUS))
            .inner_margin(Margin::symmetric(
                theme::SPACE_MD as i8,
                theme::SPACE_SM as i8,
            ))
            .show(ui, |ui| {
                // Keep header and scrollable row columns aligned even when the solid scrollbar gutter appears.
                let total_w = (ui.available_width() - 16.0).max(520.0);
                let col_proc = (total_w * 0.24).max(130.0);
                let col_name = (total_w * 0.22).max(115.0);
                let col_source = 64.0;
                let col_actions = 114.0;
                let col_detail =
                    (total_w - col_proc - col_name - col_source - col_actions - 32.0).max(96.0);

                // Table header row (sentence case, muted 11.5px).
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = theme::SPACE_SM;
                    fixed_col(ui, col_proc, |ui| {
                        ui.label(
                            RichText::new("Process")
                                .font(theme::regular_font(11.5))
                                .color(theme::TEXT_MUTED),
                        );
                    });
                    fixed_col(ui, col_name, |ui| {
                        ui.label(
                            RichText::new("Display name")
                                .font(theme::regular_font(11.5))
                                .color(theme::TEXT_MUTED),
                        );
                    });
                    fixed_col(ui, col_detail, |ui| {
                        ui.label(
                            RichText::new("Activity detail")
                                .font(theme::regular_font(11.5))
                                .color(theme::TEXT_MUTED),
                        );
                    });
                    fixed_col(ui, col_source, |ui| {
                        ui.label(
                            RichText::new("Source")
                                .font(theme::regular_font(11.5))
                                .color(theme::TEXT_MUTED),
                        );
                    });
                    fixed_col(ui, col_actions, |ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(
                                RichText::new("Actions")
                                    .font(theme::regular_font(11.5))
                                    .color(theme::TEXT_MUTED),
                            );
                        });
                    });
                });

                ui.add_space(theme::SPACE_XS);
                theme::hairline_divider(ui);

                let rows_max_h = (table_budget_h - 52.0).max(80.0);
                ScrollArea::vertical()
                    .id_salt("zenrpc_mappings_rows")
                    .max_height(rows_max_h)
                    .auto_shrink([false, true])
                    .scroll_bar_visibility(ScrollBarVisibility::VisibleWhenNeeded)
                    .show(ui, |ui| {
                        if page_rows.is_empty() {
                            ui.add_space(theme::SPACE_XL);
                            ui.vertical_centered(|ui| {
                                ui.label(
                                    RichText::new("No mappings match the current filter.")
                                        .font(theme::regular_font(13.0))
                                        .color(theme::TEXT_MUTED),
                                );
                            });
                            ui.add_space(theme::SPACE_XL);
                        } else {
                            for (idx, row) in page_rows.iter().enumerate() {
                                if idx > 0 {
                                    theme::hairline_divider(ui);
                                }

                                ui.add_space(theme::SPACE_XS);
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = theme::SPACE_SM;

                                    fixed_col(ui, col_proc, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = theme::SPACE_SM;
                                            let icon_fallback =
                                                if row.mapping.name.trim().is_empty() {
                                                    row.process_key.as_str()
                                                } else {
                                                    row.mapping.name.as_str()
                                                };
                                            icons.paint_icon(
                                                ui,
                                                20.0,
                                                4,
                                                (!row.mapping.icon.trim().is_empty())
                                                    .then_some(row.mapping.icon.as_str()),
                                                icon_fallback,
                                            );
                                            ui.add(
                                                Label::new(
                                                    RichText::new(&row.process_key)
                                                        .font(theme::regular_font(13.0))
                                                        .color(theme::TEXT_PRIMARY),
                                                )
                                                .truncate(),
                                            );
                                        });
                                    });

                                    fixed_col(ui, col_name, |ui| {
                                        let name_text = if row.mapping.name.trim().is_empty() {
                                            "—"
                                        } else {
                                            row.mapping.name.as_str()
                                        };
                                        ui.add(
                                            Label::new(
                                                RichText::new(name_text)
                                                    .font(theme::regular_font(13.0))
                                                    .color(theme::TEXT_PRIMARY),
                                            )
                                            .truncate(),
                                        );
                                    });

                                    fixed_col(ui, col_detail, |ui| {
                                        let detail_text = if row.mapping.detail.trim().is_empty() {
                                            "—"
                                        } else {
                                            row.mapping.detail.as_str()
                                        };
                                        let mut job = egui::text::LayoutJob::default();
                                        job.append(
                                            detail_text,
                                            0.0,
                                            egui::TextFormat {
                                                font_id: theme::regular_font(12.5),
                                                color: theme::TEXT_SECONDARY,
                                                ..Default::default()
                                            },
                                        );
                                        if row.mapping.hide_title {
                                            job.append(
                                                " (Title hidden)",
                                                0.0,
                                                egui::TextFormat {
                                                    font_id: theme::regular_font(11.5),
                                                    color: theme::TEXT_MUTED,
                                                    ..Default::default()
                                                },
                                            );
                                        }
                                        ui.add(Label::new(job).truncate());
                                    });

                                    fixed_col(ui, col_source, |ui| {
                                        let (label, color) = if row.is_custom {
                                            ("Custom", theme::TEXT_PRIMARY)
                                        } else {
                                            ("Default", theme::TEXT_MUTED)
                                        };
                                        ui.label(
                                            RichText::new(label)
                                                .font(theme::regular_font(11.5))
                                                .color(color),
                                        );
                                    });

                                    fixed_col(ui, col_actions, |ui| {
                                        ui.with_layout(
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                ui.spacing_mut().item_spacing.x = theme::SPACE_SM;
                                                let is_confirming = self
                                                    .pending_remove_key
                                                    .as_deref()
                                                    .is_some_and(|k| k == row.process_key);
                                                if row.is_custom {
                                                    if is_confirming {
                                                        if theme::quiet_link_button(
                                                            ui,
                                                            "Cancel",
                                                            theme::TEXT_MUTED,
                                                        )
                                                        .clicked()
                                                        {
                                                            next_pending_remove = Some(None);
                                                        }
                                                        if theme::quiet_link_button(
                                                            ui,
                                                            "Confirm",
                                                            theme::STATUS_RED,
                                                        )
                                                        .clicked()
                                                        {
                                                            key_to_remove =
                                                                Some(row.process_key.clone());
                                                            next_pending_remove = Some(None);
                                                        }
                                                    } else {
                                                        if theme::quiet_link_button(
                                                            ui,
                                                            "Remove",
                                                            theme::STATUS_RED,
                                                        )
                                                        .clicked()
                                                        {
                                                            next_pending_remove =
                                                                Some(Some(row.process_key.clone()));
                                                        }
                                                        if theme::quiet_link_button(
                                                            ui,
                                                            "Edit",
                                                            theme::TEXT_SECONDARY,
                                                        )
                                                        .clicked()
                                                        {
                                                            row_to_edit = Some(row.clone());
                                                        }
                                                    }
                                                } else if theme::quiet_link_button(
                                                    ui,
                                                    "Edit",
                                                    theme::TEXT_SECONDARY,
                                                )
                                                .clicked()
                                                {
                                                    row_to_edit = Some(row.clone());
                                                }
                                            },
                                        );
                                    });
                                });
                                ui.add_space(theme::SPACE_XS);
                            }
                        }
                    });
            });

        ui.add_space(theme::SPACE_MD);

        // Compact pagination footer.
        ui.horizontal(|ui| {
            let summary = if total_filtered == 0 {
                "Showing 0 of 0".to_string()
            } else {
                let first = self.page * self.page_size + 1;
                let last = first + page_row_count - 1;
                format!("Showing {first}–{last} of {total_filtered}")
            };
            ui.label(
                RichText::new(summary)
                    .font(theme::regular_font(11.5))
                    .color(theme::TEXT_MUTED),
            );

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = theme::SPACE_SM;

                let has_next = self.page + 1 < total_pages;
                if ui
                    .add_enabled_ui(has_next, |ui| theme::secondary_button(ui, "Next"))
                    .inner
                    .clicked()
                {
                    self.page += 1;
                    self.pending_remove_key = None;
                }

                ui.label(
                    RichText::new(format!("Page {} / {total_pages}", self.page + 1))
                        .font(theme::regular_font(12.0))
                        .color(theme::TEXT_SECONDARY),
                );

                let has_prev = self.page > 0;
                if ui
                    .add_enabled_ui(has_prev, |ui| theme::secondary_button(ui, "Previous"))
                    .inner
                    .clicked()
                {
                    self.page -= 1;
                    self.pending_remove_key = None;
                }
            });
        });

        if let Some(updated_pending) = next_pending_remove {
            self.pending_remove_key = updated_pending;
        }

        if let Some(row) = row_to_edit {
            self.pending_remove_key = None;
            self.modal = Some(MappingModalState::from_row(&row));
        }

        if let Some(remove_key) = key_to_remove {
            if startup_config_blocked {
                self.feedback = Some((STARTUP_CORRUPT_SAVE_BLOCKED_MSG.to_string(), true));
            } else {
                let mut next_cfg = config.clone();
                next_cfg.custom_mappings.remove(&remove_key);
                let lower = remove_key.to_ascii_lowercase();
                next_cfg
                    .custom_mappings
                    .retain(|k, _| k.trim().to_ascii_lowercase() != lower);

                match save_config_safely(&next_cfg, config_path) {
                    Ok(()) => {
                        self.feedback =
                            Some((format!("Removed custom mapping '{remove_key}'."), false));
                        updated_config = Some(next_cfg);
                    }
                    Err(err) => {
                        self.feedback = Some((err, true));
                    }
                }
            }
        }

        // Focused Add/Edit Mapping modal dialog (Esc closes).
        if let Some(saved_cfg) = self.show_modal(
            ui.ctx(),
            config,
            config_path,
            catalog,
            startup_config_blocked,
            icons,
        ) {
            updated_config = Some(saved_cfg);
        }

        // Focused Title Rules modal dialog (Esc closes).
        if let Some(saved_cfg) = self.show_title_rules_modal(
            ui.ctx(),
            updated_config.as_ref().unwrap_or(config),
            config_path,
            catalog,
            startup_config_blocked,
        ) {
            updated_config = Some(saved_cfg);
        }

        updated_config
    }

    #[allow(clippy::too_many_arguments)]
    fn show_modal(
        &mut self,
        ctx: &egui::Context,
        config: &AppConfig,
        config_path: &Path,
        catalog: &MappingCatalog,
        startup_config_blocked: bool,
        icons: &mut IconStore,
    ) -> Option<AppConfig> {
        let mut close_modal = false;
        let mut updated_config = None;

        self.modal.as_ref()?;

        let esc_pressed = ctx.input(|i| i.key_pressed(Key::Escape));
        if esc_pressed {
            self.modal = None;
            return None;
        }

        let modal_resp = Modal::new(Id::unique("zenrpc_mapping_modal"))
            .frame(theme::card_frame())
            .show(ctx, |ui| {
                ui.set_width(440.0);

                if let Some(form) = self.modal.as_mut() {
                    let is_edit = form.original_key.is_some();
                    let title = if is_edit {
                        "Edit mapping"
                    } else {
                        "Add mapping"
                    };

                    ui.horizontal(|ui| {
                        let fallback = if form.display_name.trim().is_empty() {
                            if form.process_key.trim().is_empty() {
                                "App"
                            } else {
                                form.process_key.as_str()
                            }
                        } else {
                            form.display_name.as_str()
                        };
                        icons.paint_icon(
                            ui,
                            40.0,
                            8,
                            (!form.icon_key.trim().is_empty()).then_some(form.icon_key.as_str()),
                            fallback,
                        );
                        ui.add_space(theme::SPACE_MD);
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new(title)
                                    .font(theme::semibold_font(15.0))
                                    .color(theme::TEXT_PRIMARY),
                            );
                            ui.label(
                                RichText::new("Matches executable name without case sensitivity.")
                                    .font(theme::regular_font(11.5))
                                    .color(theme::TEXT_MUTED),
                            );
                        });
                    });

                    ui.add_space(theme::SPACE_MD);
                    theme::hairline_divider(ui);
                    ui.add_space(theme::SPACE_MD);

                    ScrollArea::vertical()
                        .id_salt("zenrpc_mapping_modal_body")
                        .max_height(310.0)
                        .auto_shrink([false, true])
                        .scroll_bar_visibility(ScrollBarVisibility::VisibleWhenNeeded)
                        .show(ui, |ui| {
                            // Process name
                            field_label(ui, "Process name");
                            ui.add(
                                TextEdit::singleline(&mut form.process_key)
                                    .hint_text("e.g. code.exe or myapp")
                                    .desired_width(f32::INFINITY)
                                    .min_size(Vec2::new(0.0, theme::CONTROL_HEIGHT))
                                    .align(Align2::LEFT_CENTER),
                            );
                            ui.add_space(theme::SPACE_SM);

                            // Display name
                            field_label(ui, "Display name");
                            ui.add(
                                TextEdit::singleline(&mut form.display_name)
                                    .hint_text("e.g. Visual Studio Code")
                                    .desired_width(f32::INFINITY)
                                    .min_size(Vec2::new(0.0, theme::CONTROL_HEIGHT))
                                    .align(Align2::LEFT_CENTER),
                            );
                            ui.add_space(theme::SPACE_SM);

                            // Icon key + Import PNG button
                            field_label(ui, "Icon key");
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = theme::SPACE_SM;
                                let input_w = (ui.available_width() - 108.0).max(180.0);
                                ui.add(
                                    TextEdit::singleline(&mut form.icon_key)
                                        .hint_text("e.g. vscode")
                                        .desired_width(input_w)
                                        .min_size(Vec2::new(input_w, theme::CONTROL_HEIGHT))
                                        .align(Align2::LEFT_CENTER),
                                );

                                if theme::secondary_button(ui, "Import PNG").clicked() {
                                    handle_png_import(form, icons);
                                }
                            });
                            ui.add_space(theme::SPACE_XS);
                            ui.add(
                                Label::new(
                                    RichText::new(
                                        "Letters, digits, _ and - only. Import PNG updates local preview only; upload the same key in Discord Developer Portal for Discord.",
                                    )
                                    .font(theme::regular_font(11.5))
                                    .color(theme::TEXT_MUTED),
                                )
                                .wrap(),
                            );
                            if let Some(notice) = &form.import_notice {
                                ui.add_space(theme::SPACE_XS);
                                ui.label(
                                    RichText::new(notice)
                                        .font(theme::regular_font(11.5))
                                        .color(theme::STATUS_EMERALD),
                                );
                            }
                            ui.add_space(theme::SPACE_SM);

                            // Activity detail
                            field_label(ui, "Activity detail");
                            ui.add(
                                TextEdit::singleline(&mut form.detail)
                                    .hint_text("e.g. Editing code")
                                    .desired_width(f32::INFINITY)
                                    .min_size(Vec2::new(0.0, theme::CONTROL_HEIGHT))
                                    .align(Align2::LEFT_CENTER),
                            );
                            ui.add_space(theme::SPACE_SM);

                            // Activity type selector
                            field_label(ui, "Activity type");
                            activity_type_selector(ui, &mut form.activity_type);
                            ui.add_space(theme::SPACE_SM);

                            // Per-app window title suppression
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    ui.label(
                                        RichText::new("Hide window title")
                                            .font(theme::regular_font(13.0))
                                            .color(theme::TEXT_PRIMARY),
                                    );
                                    ui.label(
                                        RichText::new(
                                            "Omit window title even when global title sharing is on.",
                                        )
                                        .font(theme::regular_font(11.5))
                                        .color(theme::TEXT_MUTED),
                                    );
                                });
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    theme::toggle_switch(ui, "Hide window title", &mut form.hide_title);
                                });
                            });
                            ui.add_space(theme::SPACE_SM);

                            // Collapsible Advanced (small icon & buttons)
                            let adv_label = if form.show_advanced {
                                "Hide advanced (small icon & buttons)"
                            } else {
                                "Advanced (small icon & buttons)"
                            };
                            if theme::quiet_link_button(ui, adv_label, theme::TEXT_SECONDARY)
                                .clicked()
                            {
                                form.show_advanced = !form.show_advanced;
                            }

                            if form.show_advanced {
                                ui.add_space(theme::SPACE_XS);
                                theme::hairline_divider(ui);
                                ui.add_space(theme::SPACE_SM);

                                let half_w =
                                    ((ui.available_width() - theme::SPACE_SM) * 0.5).max(140.0);
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = theme::SPACE_SM;
                                    ui.vertical(|ui| {
                                        ui.set_width(half_w);
                                        field_label(ui, "Small icon key");
                                        ui.add(
                                            TextEdit::singleline(&mut form.small_image)
                                                .hint_text("optional key")
                                                .desired_width(half_w)
                                                .min_size(Vec2::new(half_w, theme::CONTROL_HEIGHT))
                                                .align(Align2::LEFT_CENTER),
                                        );
                                    });
                                    ui.vertical(|ui| {
                                        ui.set_width(half_w);
                                        field_label(ui, "Small icon tooltip");
                                        ui.add(
                                            TextEdit::singleline(&mut form.small_text)
                                                .hint_text("optional hover text")
                                                .desired_width(half_w)
                                                .min_size(Vec2::new(half_w, theme::CONTROL_HEIGHT))
                                                .align(Align2::LEFT_CENTER),
                                        );
                                    });
                                });
                                ui.add_space(theme::SPACE_SM);

                                button_rows_editor(ui, &mut form.button_rows);
                            }
                        });

                    if let Some(err) = &form.error {
                        ui.add_space(theme::SPACE_SM);
                        ui.add(
                            Label::new(
                                RichText::new(err)
                                    .font(theme::regular_font(12.0))
                                    .color(theme::STATUS_RED),
                            )
                            .wrap(),
                        );
                    }

                    ui.add_space(theme::SPACE_MD);
                    theme::hairline_divider(ui);
                    ui.add_space(theme::SPACE_MD);

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = theme::SPACE_SM;

                        if theme::primary_button(ui, "Save mapping").clicked() {
                            if startup_config_blocked {
                                form.error = Some(STARTUP_CORRUPT_SAVE_BLOCKED_MSG.to_string());
                            } else {
                                let buttons: Vec<PresenceButton> = form
                                    .button_rows
                                    .iter()
                                    .map(|(label, url)| PresenceButton {
                                        label: label.clone(),
                                        url: url.clone(),
                                    })
                                    .collect();
                                match apply_mapping_edit(
                                    form.original_key.as_deref(),
                                    &form.process_key,
                                    &form.display_name,
                                    &form.icon_key,
                                    &form.detail,
                                    form.hide_title,
                                    form.activity_type,
                                    &form.small_image,
                                    &form.small_text,
                                    &buttons,
                                    config,
                                    catalog,
                                ) {
                                    Ok((next_cfg, saved_key, reverted_to_default)) => {
                                        match save_config_safely(&next_cfg, config_path) {
                                            Ok(()) => {
                                                let msg = if reverted_to_default {
                                                    format!(
                                                        "Using built-in default for '{saved_key}'."
                                                    )
                                                } else {
                                                    format!("Saved mapping for '{saved_key}'.")
                                                };
                                                self.feedback = Some((msg, false));
                                                updated_config = Some(next_cfg);
                                                close_modal = true;
                                            }
                                            Err(err) => {
                                                form.error = Some(err);
                                            }
                                        }
                                    }
                                    Err(err) => {
                                        form.error = Some(err);
                                    }
                                }
                            }
                        }

                        if theme::secondary_button(ui, "Cancel").clicked() {
                            close_modal = true;
                        }
                    });
                }
            });

        if modal_resp.should_close() || close_modal {
            self.modal = None;
        }

        updated_config
    }

    fn show_title_rules_modal(
        &mut self,
        ctx: &egui::Context,
        config: &AppConfig,
        config_path: &Path,
        catalog: &MappingCatalog,
        startup_config_blocked: bool,
    ) -> Option<AppConfig> {
        let mut close_modal = false;
        let mut updated_config = None;

        self.title_rules_modal.as_ref()?;

        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.title_rules_modal = None;
            return None;
        }

        let modal_resp = Modal::new(Id::unique("zenrpc_title_rules_modal"))
            .frame(theme::card_frame())
            .show(ctx, |ui| {
                ui.set_width(520.0);

                if let Some(form) = self.title_rules_modal.as_mut() {
                    ui.label(
                        RichText::new("Title rules")
                            .font(theme::semibold_font(15.0))
                            .color(theme::TEXT_PRIMARY),
                    );
                    ui.label(
                        RichText::new(
                            "Match a process and window title substring before app mappings (use *, browser, or a process name).",
                        )
                        .font(theme::regular_font(11.5))
                        .color(theme::TEXT_MUTED),
                    );

                    ui.add_space(theme::SPACE_SM);
                    theme::hairline_divider(ui);
                    ui.add_space(theme::SPACE_SM);

                    ScrollArea::vertical()
                        .id_salt("zenrpc_title_rules_modal_body")
                        .max_height(310.0)
                        .auto_shrink([false, true])
                        .scroll_bar_visibility(ScrollBarVisibility::VisibleWhenNeeded)
                        .show(ui, |ui| {
                            // Top built-in web rules toggle (saved immediately, honoring startup block).
                            let mut builtin_enabled = config.use_builtin_title_rules;
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    ui.label(
                                        RichText::new("Enable built-in web rules")
                                            .font(theme::regular_font(13.0))
                                            .color(theme::TEXT_PRIMARY),
                                    );
                                    ui.label(
                                        RichText::new(
                                            "Applies privacy-safe defaults for common browser tabs.",
                                        )
                                        .font(theme::regular_font(11.5))
                                        .color(theme::TEXT_MUTED),
                                    );
                                });
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if theme::toggle_switch(
                                        ui,
                                        "Enable built-in web rules",
                                        &mut builtin_enabled,
                                    )
                                    .changed()
                                    {
                                        if startup_config_blocked {
                                            form.error =
                                                Some(STARTUP_CORRUPT_SAVE_BLOCKED_MSG.to_string());
                                        } else {
                                            let next_cfg =
                                                toggle_builtin_title_rules(builtin_enabled, config);
                                            match save_config_safely(&next_cfg, config_path) {
                                                Ok(()) => {
                                                    form.error = None;
                                                    let msg = if builtin_enabled {
                                                        "Enabled built-in web rules."
                                                    } else {
                                                        "Disabled built-in web rules."
                                                    };
                                                    self.feedback = Some((msg.to_string(), false));
                                                    updated_config = Some(next_cfg);
                                                }
                                                Err(err) => {
                                                    form.error = Some(err);
                                                }
                                            }
                                        }
                                    }
                                });
                            });

                            ui.add_space(theme::SPACE_SM);
                            theme::hairline_divider(ui);
                            ui.add_space(theme::SPACE_SM);

                            let active_cfg = updated_config.as_ref().unwrap_or(config);
                            if active_cfg.title_rules.is_empty() {
                                ui.label(
                                    RichText::new("No custom title rules configured yet.")
                                        .font(theme::regular_font(12.0))
                                        .color(theme::TEXT_MUTED),
                                );
                            } else {
                                let mut edit_target: Option<usize> = None;
                                let mut remove_target: Option<usize> = None;

                                ScrollArea::vertical()
                                    .id_salt("zenrpc_title_rules_list")
                                    .max_height(96.0)
                                    .auto_shrink([false, true])
                                    .scroll_bar_visibility(ScrollBarVisibility::VisibleWhenNeeded)
                                    .show(ui, |ui| {
                                        for (idx, rule) in active_cfg.title_rules.iter().enumerate() {
                                            if idx > 0 {
                                                theme::hairline_divider(ui);
                                            }
                                            ui.horizontal(|ui| {
                                                let summary = if rule.detail.trim().is_empty() {
                                                    format!(
                                                        "{}  ·  \"{}\"",
                                                        rule.process, rule.title_contains
                                                    )
                                                } else {
                                                    format!(
                                                        "{}  ·  \"{}\" -> {}",
                                                        rule.process,
                                                        rule.title_contains,
                                                        rule.detail
                                                    )
                                                };
                                                ui.add(
                                                    Label::new(
                                                        RichText::new(summary)
                                                            .font(theme::regular_font(12.0))
                                                            .color(theme::TEXT_SECONDARY),
                                                    )
                                                    .truncate(),
                                                );
                                                ui.with_layout(
                                                    Layout::right_to_left(Align::Center),
                                                    |ui| {
                                                        ui.spacing_mut().item_spacing.x =
                                                            theme::SPACE_SM;
                                                        if theme::quiet_link_button(
                                                            ui,
                                                            "Remove",
                                                            theme::STATUS_RED,
                                                        )
                                                        .clicked()
                                                        {
                                                            remove_target = Some(idx);
                                                        }
                                                        if theme::quiet_link_button(
                                                            ui,
                                                            "Edit",
                                                            theme::TEXT_SECONDARY,
                                                        )
                                                        .clicked()
                                                        {
                                                            edit_target = Some(idx);
                                                        }
                                                    },
                                                );
                                            });
                                        }
                                    });

                                if let Some(idx) = edit_target
                                    && let Some(rule) = active_cfg.title_rules.get(idx)
                                {
                                    form.load_rule(idx, rule);
                                }

                                if let Some(idx) = remove_target {
                                    if startup_config_blocked {
                                        form.error =
                                            Some(STARTUP_CORRUPT_SAVE_BLOCKED_MSG.to_string());
                                    } else {
                                        let next_cfg = remove_title_rule(idx, active_cfg);
                                        match save_config_safely(&next_cfg, config_path) {
                                            Ok(()) => {
                                                if form.edit_index == Some(idx) {
                                                    form.clear_form();
                                                } else if let Some(cur) = form.edit_index
                                                    && cur > idx
                                                {
                                                    form.edit_index = Some(cur - 1);
                                                }
                                                self.feedback =
                                                    Some(("Removed title rule.".to_string(), false));
                                                updated_config = Some(next_cfg);
                                            }
                                            Err(err) => {
                                                form.error = Some(err);
                                            }
                                        }
                                    }
                                }
                            }

                            ui.add_space(theme::SPACE_SM);
                            theme::hairline_divider(ui);
                            ui.add_space(theme::SPACE_SM);

                            // Flat collapsible read-only built-in web rules section.
                            let builtin_rules = catalog.builtin_title_rules();
                            let builtin_label = if form.show_builtin_rules {
                                format!("Hide built-in web rules ({})", builtin_rules.len())
                            } else {
                                format!("Built-in web rules ({})", builtin_rules.len())
                            };
                            let effective_cfg = updated_config.as_ref().unwrap_or(config);
                            ui.horizontal(|ui| {
                                if theme::quiet_link_button(
                                    ui,
                                    &builtin_label,
                                    theme::TEXT_SECONDARY,
                                )
                                .clicked()
                                {
                                    form.show_builtin_rules = !form.show_builtin_rules;
                                }
                                if !effective_cfg.use_builtin_title_rules {
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        ui.label(
                                            RichText::new("Disabled")
                                                .font(theme::regular_font(11.5))
                                                .color(theme::TEXT_MUTED),
                                        );
                                    });
                                }
                            });

                            if form.show_builtin_rules {
                                ui.add_space(theme::SPACE_XS);
                                if builtin_rules.is_empty() {
                                    ui.label(
                                        RichText::new("No built-in web rules loaded.")
                                            .font(theme::regular_font(12.0))
                                            .color(theme::TEXT_MUTED),
                                    );
                                } else {
                                    ScrollArea::vertical()
                                        .id_salt("zenrpc_builtin_title_rules_list")
                                        .max_height(116.0)
                                        .auto_shrink([false, true])
                                        .scroll_bar_visibility(
                                            ScrollBarVisibility::VisibleWhenNeeded,
                                        )
                                        .show(ui, |ui| {
                                            for (idx, rule) in builtin_rules.iter().enumerate() {
                                                if idx > 0 {
                                                    theme::hairline_divider(ui);
                                                }
                                                let name_text = if rule.name.trim().is_empty() {
                                                    "—"
                                                } else {
                                                    rule.name.trim()
                                                };
                                                let summary = if rule.detail.trim().is_empty() {
                                                    format!(
                                                        "\"{}\"  ·  {}",
                                                        rule.title_contains, name_text
                                                    )
                                                } else {
                                                    format!(
                                                        "\"{}\"  ·  {} — {}",
                                                        rule.title_contains,
                                                        name_text,
                                                        rule.detail.trim()
                                                    )
                                                };
                                                let mut job = egui::text::LayoutJob::default();
                                                job.append(
                                                    &summary,
                                                    0.0,
                                                    egui::TextFormat {
                                                        font_id: theme::regular_font(12.0),
                                                        color: theme::TEXT_SECONDARY,
                                                        ..Default::default()
                                                    },
                                                );
                                                if rule.hide_title {
                                                    job.append(
                                                        "  (Title hidden)",
                                                        0.0,
                                                        egui::TextFormat {
                                                            font_id: theme::regular_font(11.5),
                                                            color: theme::TEXT_MUTED,
                                                            ..Default::default()
                                                        },
                                                    );
                                                }
                                                ui.add(Label::new(job).truncate());
                                            }
                                        });
                                }
                            }

                            ui.add_space(theme::SPACE_SM);
                            theme::hairline_divider(ui);
                            ui.add_space(theme::SPACE_SM);

                            let half_w =
                                ((ui.available_width() - theme::SPACE_SM) * 0.5).max(160.0);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = theme::SPACE_SM;
                                ui.vertical(|ui| {
                                    ui.set_width(half_w);
                                    field_label(ui, "Process (or *, browser)");
                                    ui.add(
                                        TextEdit::singleline(&mut form.process)
                                            .hint_text("e.g. chrome.exe, browser, or *")
                                            .desired_width(half_w)
                                            .min_size(Vec2::new(half_w, theme::CONTROL_HEIGHT))
                                            .align(Align2::LEFT_CENTER),
                                    );
                                });
                                ui.vertical(|ui| {
                                    ui.set_width(half_w);
                                    field_label(ui, "Title contains");
                                    ui.add(
                                        TextEdit::singleline(&mut form.title_contains)
                                            .hint_text("e.g. YouTube")
                                            .desired_width(half_w)
                                            .min_size(Vec2::new(half_w, theme::CONTROL_HEIGHT))
                                            .align(Align2::LEFT_CENTER),
                                    );
                                });
                            });
                            ui.add_space(theme::SPACE_SM);

                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = theme::SPACE_SM;
                                ui.vertical(|ui| {
                                    ui.set_width(half_w);
                                    field_label(ui, "Display name");
                                    ui.add(
                                        TextEdit::singleline(&mut form.display_name)
                                            .hint_text("e.g. YouTube")
                                            .desired_width(half_w)
                                            .min_size(Vec2::new(half_w, theme::CONTROL_HEIGHT))
                                            .align(Align2::LEFT_CENTER),
                                    );
                                });
                                ui.vertical(|ui| {
                                    ui.set_width(half_w);
                                    field_label(ui, "Icon key");
                                    ui.add(
                                        TextEdit::singleline(&mut form.icon_key)
                                            .hint_text("e.g. youtube")
                                            .desired_width(half_w)
                                            .min_size(Vec2::new(half_w, theme::CONTROL_HEIGHT))
                                            .align(Align2::LEFT_CENTER),
                                    );
                                });
                            });
                            ui.add_space(theme::SPACE_SM);

                            field_label(ui, "Activity detail");
                            ui.add(
                                TextEdit::singleline(&mut form.detail)
                                    .hint_text("e.g. Watching video")
                                    .desired_width(f32::INFINITY)
                                    .min_size(Vec2::new(0.0, theme::CONTROL_HEIGHT))
                                    .align(Align2::LEFT_CENTER),
                            );
                            ui.add_space(theme::SPACE_SM);

                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new("Hide window title")
                                        .font(theme::regular_font(12.5))
                                        .color(theme::TEXT_PRIMARY),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    theme::toggle_switch(
                                        ui,
                                        "Hide title rule window title",
                                        &mut form.hide_title,
                                    );
                                });
                            });
                        });

                    if let Some(err) = &form.error {
                        ui.add_space(theme::SPACE_SM);
                        ui.add(
                            Label::new(
                                RichText::new(err)
                                    .font(theme::regular_font(12.0))
                                    .color(theme::STATUS_RED),
                            )
                            .wrap(),
                        );
                    }

                    ui.add_space(theme::SPACE_MD);
                    theme::hairline_divider(ui);
                    ui.add_space(theme::SPACE_SM);

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = theme::SPACE_SM;

                        let save_label = if form.edit_index.is_some() {
                            "Update rule"
                        } else {
                            "Add rule"
                        };
                        if theme::primary_button(ui, save_label).clicked() {
                            if startup_config_blocked {
                                form.error = Some(STARTUP_CORRUPT_SAVE_BLOCKED_MSG.to_string());
                            } else {
                                let base_cfg = updated_config.as_ref().unwrap_or(config);
                                match apply_title_rule_edit(
                                    form.edit_index,
                                    &form.process,
                                    &form.title_contains,
                                    &form.display_name,
                                    &form.icon_key,
                                    &form.detail,
                                    form.hide_title,
                                    base_cfg,
                                ) {
                                    Ok(next_cfg) => match save_config_safely(&next_cfg, config_path) {
                                        Ok(()) => {
                                            let was_edit = form.edit_index.is_some();
                                            form.clear_form();
                                            let msg = if was_edit {
                                                "Updated title rule."
                                            } else {
                                                "Added title rule."
                                            };
                                            self.feedback = Some((msg.to_string(), false));
                                            updated_config = Some(next_cfg);
                                        }
                                        Err(err) => {
                                            form.error = Some(err);
                                        }
                                    },
                                    Err(err) => {
                                        form.error = Some(err);
                                    }
                                }
                            }
                        }

                        if form.edit_index.is_some()
                            && theme::secondary_button(ui, "Cancel edit").clicked()
                        {
                            form.clear_form();
                        }

                        if theme::secondary_button(ui, "Close").clicked() {
                            close_modal = true;
                        }
                    });
                }
            });

        if modal_resp.should_close() || close_modal {
            self.title_rules_modal = None;
        }

        updated_config
    }
}

fn field_label(ui: &mut Ui, label: &str) {
    ui.label(
        RichText::new(label)
            .font(theme::regular_font(12.0))
            .color(theme::TEXT_SECONDARY),
    );
    ui.add_space(theme::SPACE_XS);
}

fn fixed_col(ui: &mut Ui, width: f32, add_contents: impl FnOnce(&mut Ui)) {
    ui.allocate_ui_with_layout(
        Vec2::new(width, 26.0),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.set_min_size(Vec2::new(width, 26.0));
            ui.set_max_width(width);
            add_contents(ui);
        },
    );
}

fn handle_png_import(form: &mut MappingModalState, icons: &mut IconStore) {
    form.error = None;
    form.import_notice = None;

    let target_key = if !form.icon_key.trim().is_empty() {
        match sanitize_icon_key(&form.icon_key) {
            Some(valid) => valid,
            None => {
                form.error = Some(
                    "Icon key must contain only letters, digits, underscores, or hyphens."
                        .to_string(),
                );
                return;
            }
        }
    } else if let Some(derived) = derive_icon_key_from_process(&form.process_key) {
        form.icon_key = derived.clone();
        derived
    } else {
        form.error = Some("Enter an icon key or process name before importing a PNG.".to_string());
        return;
    };

    let Some(selected) = rfd::FileDialog::new()
        .set_title("Select PNG preview icon")
        .add_filter("PNG image", &["png"])
        .pick_file()
    else {
        return;
    };

    match import_custom_icon_png(&selected, icons.icons_dir(), &target_key) {
        Ok(_) => {
            icons.invalidate(&target_key);
            form.icon_key = target_key.clone();
            form.import_notice = Some(format!("Imported preview icon for '{target_key}'."));
        }
        Err(err) => {
            form.error = Some(err);
        }
    }
}

/// Derives a sanitized icon key from an executable/process name (stripping `.exe` case-insensitively).
pub fn derive_icon_key_from_process(process_key: &str) -> Option<String> {
    let trimmed = process_key.trim();
    let stripped = strip_exe_suffix(trimmed);
    let cleaned: String = stripped
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    sanitize_icon_key(cleaned.trim_matches('_'))
}

/// Renders a compact flat segmented selector for [`PresenceActivityType`].
pub fn activity_type_selector(ui: &mut Ui, selected: &mut PresenceActivityType) {
    Frame::new()
        .fill(theme::BG_CANVAS)
        .stroke(Stroke::new(1.0, theme::BORDER_HAIRLINE))
        .corner_radius(CornerRadius::same(theme::CONTROL_RADIUS))
        .inner_margin(Margin::same(2))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for (variant, label) in [
                    (PresenceActivityType::Playing, "Playing"),
                    (PresenceActivityType::Listening, "Listening"),
                    (PresenceActivityType::Watching, "Watching"),
                    (PresenceActivityType::Competing, "Competing"),
                ] {
                    if theme::segmented_item(ui, label, *selected == variant).clicked() {
                        *selected = variant;
                    }
                }
            });
        });
}

/// Renders up to 2 compact `(label, https:// URL)` button input rows.
pub fn button_rows_editor(ui: &mut Ui, rows: &mut [(String, String); 2]) {
    field_label(ui, "Buttons (optional, max 2, https:// only)");
    let label_w = 126.0;
    let url_w = (ui.available_width() - label_w - theme::SPACE_SM).max(160.0);
    for (idx, (label, url)) in rows.iter_mut().enumerate() {
        if idx > 0 {
            ui.add_space(theme::SPACE_XS);
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = theme::SPACE_SM;
            ui.add(
                TextEdit::singleline(label)
                    .hint_text(format!("Button {} label", idx + 1))
                    .desired_width(label_w)
                    .min_size(Vec2::new(label_w, theme::CONTROL_HEIGHT))
                    .align(Align2::LEFT_CENTER),
            );
            ui.add(
                TextEdit::singleline(url)
                    .hint_text("https://...")
                    .desired_width(url_w)
                    .min_size(Vec2::new(url_w, theme::CONTROL_HEIGHT))
                    .align(Align2::LEFT_CENTER),
            );
        });
    }
}

/// Validates up to 2 Rich Presence buttons (`2..=32` byte labels and valid `https://` URLs).
///
/// Completely empty `(label, url)` pairs are skipped cleanly.
pub fn validate_presence_buttons(
    buttons: &[PresenceButton],
) -> Result<Vec<PresenceButton>, String> {
    let mut out = Vec::with_capacity(DISCORD_MAX_BUTTONS);
    for (idx, btn) in buttons.iter().enumerate() {
        let label = btn.label.trim();
        let url = btn.url.trim();
        if label.is_empty() && url.is_empty() {
            continue;
        }
        if out.len() >= DISCORD_MAX_BUTTONS {
            return Err(format!(
                "At most {DISCORD_MAX_BUTTONS} Rich Presence buttons are supported."
            ));
        }
        if label.chars().count() < DISCORD_MIN_FIELD_CHARS
            || label.len() > DISCORD_MAX_BUTTON_LABEL_BYTES
        {
            return Err(format!(
                "Button {} label must be {DISCORD_MIN_FIELD_CHARS}–{DISCORD_MAX_BUTTON_LABEL_BYTES} bytes.",
                idx + 1
            ));
        }
        if !is_valid_https_button_url(url) {
            return Err(format!(
                "Button {} URL must start with https:// and contain a valid host without spaces.",
                idx + 1
            ));
        }
        out.push(PresenceButton {
            label: label.to_string(),
            url: url.to_string(),
        });
    }
    Ok(out)
}

/// Validates mapping modal fields and builds the updated `AppConfig`.
///
/// Returns `(next_config, saved_process_key, reverted_to_builtin_default)`.
/// If the resulting mapping is identical to a built-in default rule, no redundant copy is written
/// into `custom_mappings`.
#[allow(clippy::too_many_arguments)]
pub fn apply_mapping_edit(
    original_key: Option<&str>,
    process_key: &str,
    display_name: &str,
    icon_key: &str,
    detail: &str,
    hide_title: bool,
    activity_type: PresenceActivityType,
    small_image: &str,
    small_text: &str,
    buttons: &[PresenceButton],
    config: &AppConfig,
    catalog: &MappingCatalog,
) -> Result<(AppConfig, String, bool), String> {
    let proc_key = process_key.trim();
    if proc_key.is_empty() {
        return Err("Process name is required.".to_string());
    }

    let raw_icon = icon_key.trim();
    let icon = if raw_icon.is_empty() {
        String::new()
    } else {
        sanitize_icon_key(raw_icon).ok_or_else(|| {
            "Icon key must contain only letters, digits, underscores, or hyphens.".to_string()
        })?
    };

    let raw_small = small_image.trim();
    let small_image = if raw_small.is_empty() {
        String::new()
    } else {
        sanitize_icon_key(raw_small).ok_or_else(|| {
            "Small icon key must contain only letters, digits, underscores, or hyphens.".to_string()
        })?
    };

    let validated_buttons = validate_presence_buttons(buttons)?;

    let mapping = AppMapping {
        name: display_name.trim().to_string(),
        icon,
        detail: detail.trim().to_string(),
        hide_title,
        activity_type,
        small_image,
        small_text: small_text.trim().to_string(),
        buttons: validated_buttons,
    };

    let mut next_cfg = config.clone();
    if let Some(orig) = original_key {
        let orig_lower = orig.trim().to_ascii_lowercase();
        next_cfg
            .custom_mappings
            .retain(|k, _| k.trim().to_ascii_lowercase() != orig_lower);
    }

    let new_lower = proc_key.to_ascii_lowercase();
    next_cfg
        .custom_mappings
        .retain(|k, _| k.trim().to_ascii_lowercase() != new_lower);

    let reverted_to_default = catalog.matches_builtin_default(proc_key, &mapping);
    if !reverted_to_default {
        next_cfg
            .custom_mappings
            .insert(proc_key.to_string(), mapping);
    }

    Ok((next_cfg, proc_key.to_string(), reverted_to_default))
}

/// Validates title-rule fields and inserts or updates an entry in `config.title_rules`.
#[allow(clippy::too_many_arguments)]
pub fn apply_title_rule_edit(
    edit_index: Option<usize>,
    process: &str,
    title_contains: &str,
    display_name: &str,
    icon_key: &str,
    detail: &str,
    hide_title: bool,
    config: &AppConfig,
) -> Result<AppConfig, String> {
    let proc_trimmed = process.trim();
    let normalized_proc = if proc_trimmed == "*" {
        "*".to_string()
    } else {
        normalize_lookup_key(proc_trimmed)
    };
    if normalized_proc.is_empty() {
        return Err("Process name (or '*' for any app) is required.".to_string());
    }

    let trimmed_contains = title_contains.trim();
    if trimmed_contains.is_empty() {
        return Err("Title substring is required.".to_string());
    }

    let raw_icon = icon_key.trim();
    let icon = if raw_icon.is_empty() {
        String::new()
    } else {
        sanitize_icon_key(raw_icon).ok_or_else(|| {
            "Icon key must contain only letters, digits, underscores, or hyphens.".to_string()
        })?
    };

    let preserved = edit_index
        .and_then(|idx| config.title_rules.get(idx))
        .cloned()
        .unwrap_or_default();

    let rule = TitleRule {
        process: normalized_proc,
        title_contains: trimmed_contains.to_string(),
        name: display_name.trim().to_string(),
        icon,
        detail: detail.trim().to_string(),
        hide_title,
        ..preserved
    };

    let mut next_cfg = config.clone();
    if let Some(idx) = edit_index
        && idx < next_cfg.title_rules.len()
    {
        next_cfg.title_rules[idx] = rule;
    } else {
        next_cfg.title_rules.push(rule);
    }
    Ok(next_cfg)
}

/// Removes the title rule at `index` from `config.title_rules` when in bounds.
pub fn remove_title_rule(index: usize, config: &AppConfig) -> AppConfig {
    let mut next_cfg = config.clone();
    if index < next_cfg.title_rules.len() {
        next_cfg.title_rules.remove(index);
    }
    next_cfg
}

/// Returns a copy of `config` with `use_builtin_title_rules` updated.
pub fn toggle_builtin_title_rules(enabled: bool, config: &AppConfig) -> AppConfig {
    let mut next_cfg = config.clone();
    next_cfg.use_builtin_title_rules = enabled;
    next_cfg
}

/// Returns the total number of active title rules (custom rules plus enabled built-in web rules).
pub fn active_title_rules_count(config: &AppConfig, catalog: &MappingCatalog) -> usize {
    config.title_rules.len()
        + if config.use_builtin_title_rules {
            catalog.builtin_title_rules().len()
        } else {
            0
        }
}
