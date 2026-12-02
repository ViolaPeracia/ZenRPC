//! Custom Discord-native matte dark theme, typography tokens, and reusable flat controls.
//!
//! Enforces ZenRPC's anti-AI-slop visual system: 2 flat elevation levels (`#141518` canvas ->
//! `#1E1F22` card), 1px `#2D3036` hairline borders, neutral controls (`#26282D`), restrained
//! Blurple (`#5865F2`) primary actions, zero emojis in chrome, and bundled Vietnamese-capable
//! Be Vietnam Pro typography.

use std::sync::Arc;

use egui::{
    Button, Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Frame,
    IconData, Margin, Response, RichText, Sense, Stroke, StrokeKind, Style, TextStyle, Theme, Ui,
    Vec2, Visuals, epaint::Shadow,
};

/// Level 0 window canvas background (`#141518`).
pub const BG_CANVAS: Color32 = Color32::from_rgb(0x14, 0x15, 0x18);
/// Level 1 card, top bar, and modal surface (`#1E1F22`).
pub const BG_SURFACE: Color32 = Color32::from_rgb(0x1E, 0x1F, 0x22);
/// Interactive neutral control and input fill (`#26282D`).
pub const BG_CONTROL: Color32 = Color32::from_rgb(0x26, 0x28, 0x2D);
/// Hover fill for neutral controls and active segmented tabs (`#32353C`).
pub const BG_CONTROL_HOVER: Color32 = Color32::from_rgb(0x32, 0x35, 0x3C);
/// Pressed fill for neutral controls (`#3A3E46`).
pub const BG_CONTROL_ACTIVE: Color32 = Color32::from_rgb(0x3A, 0x3E, 0x46);
/// 1px hairline divider and card border (`#2D3036`).
pub const BORDER_HAIRLINE: Color32 = Color32::from_rgb(0x2D, 0x30, 0x36);

/// Primary headings, app name, and main body text (`#F2F3F5`).
pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(0xF2, 0xF3, 0xF5);
/// Secondary labels and activity detail (`#B5BAC1`).
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(0xB5, 0xBA, 0xC1);
/// Muted metadata, helper constraints, and default tags (`#8E9297`).
pub const TEXT_MUTED: Color32 = Color32::from_rgb(0x8E, 0x92, 0x97);

/// Discord Blurple reserved for at most one primary button per view and the elapsed timer.
pub const ACCENT_BLURPLE: Color32 = Color32::from_rgb(0x58, 0x65, 0xF2);
/// Darker Blurple hover state (`#4752C4`).
pub const ACCENT_BLURPLE_HOVER: Color32 = Color32::from_rgb(0x47, 0x52, 0xC4);

/// Semantic emerald status dot (`#23A55A`).
pub const STATUS_EMERALD: Color32 = Color32::from_rgb(0x23, 0xA5, 0x5A);
/// Semantic amber status dot (`#F0B232`).
pub const STATUS_AMBER: Color32 = Color32::from_rgb(0xF0, 0xB2, 0x32);
/// Semantic coral red for Locked, Remove, and errors (`#DA373C`).
pub const STATUS_RED: Color32 = Color32::from_rgb(0xDA, 0x37, 0x3C);
/// Darker red hover fill (`#B82D32`).
pub const STATUS_RED_HOVER: Color32 = Color32::from_rgb(0xB8, 0x2D, 0x32);

/// Strict 4px/8px spacing tokens.
pub const SPACE_XS: f32 = 4.0;
pub const SPACE_SM: f32 = 8.0;
pub const SPACE_MD: f32 = 12.0;
pub const SPACE_LG: f32 = 16.0;
pub const SPACE_XL: f32 = 20.0;

/// Uniform control height (`32px`) for inputs, buttons, and segmented tabs.
pub const CONTROL_HEIGHT: f32 = 32.0;
/// Subtle corner radius for buttons and inputs (`6px`).
pub const CONTROL_RADIUS: u8 = 6;
/// Subtle corner radius for cards and modals (`8px`).
pub const CARD_RADIUS: u8 = 8;

/// Named font family for bundled Be Vietnam Pro SemiBold.
pub const FONT_SEMIBOLD: &str = "SemiBold";

const BE_VIETNAM_PRO_REGULAR: &[u8] = include_bytes!("../../assets/fonts/BeVietnamPro-Regular.ttf");
const BE_VIETNAM_PRO_SEMIBOLD: &[u8] =
    include_bytes!("../../assets/fonts/BeVietnamPro-SemiBold.ttf");

/// Builds a `FontId` using the bundled Be Vietnam Pro Regular family.
pub fn regular_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

/// Builds a `FontId` using the bundled Be Vietnam Pro SemiBold family.
pub fn semibold_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(Arc::from(FONT_SEMIBOLD)))
}

/// Builds a fixed-width `FontId` for jitter-free tabular numerals on the elapsed timer.
pub fn tabular_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Monospace)
}

/// Registers bundled Vietnamese-capable Be Vietnam Pro Regular and SemiBold fonts.
pub fn install_fonts(ctx: &Context) {
    let mut fonts = FontDefinitions::default();

    fonts.font_data.insert(
        "be_vietnam_pro_regular".to_owned(),
        Arc::new(FontData::from_static(BE_VIETNAM_PRO_REGULAR)),
    );
    fonts.font_data.insert(
        "be_vietnam_pro_semibold".to_owned(),
        Arc::new(FontData::from_static(BE_VIETNAM_PRO_SEMIBOLD)),
    );

    if let Some(proportional) = fonts.families.get_mut(&FontFamily::Proportional) {
        proportional.insert(0, "be_vietnam_pro_regular".to_owned());
    }

    let mut semibold_chain = vec![
        "be_vietnam_pro_semibold".to_owned(),
        "be_vietnam_pro_regular".to_owned(),
    ];
    if let Some(defaults) = fonts.families.get(&FontFamily::Proportional) {
        for fallback in defaults {
            if !semibold_chain.contains(fallback) {
                semibold_chain.push(fallback.clone());
            }
        }
    }
    fonts
        .families
        .insert(FontFamily::Name(Arc::from(FONT_SEMIBOLD)), semibold_chain);

    #[cfg(windows)]
    load_windows_fallback_fonts(&mut fonts);

    ctx.set_fonts(fonts);
}

#[cfg(windows)]
fn windows_fonts_dir() -> std::path::PathBuf {
    match std::env::var_os("WINDIR") {
        Some(dir) if !dir.is_empty() => std::path::PathBuf::from(dir).join("Fonts"),
        _ => std::path::PathBuf::from(r"C:\Windows\Fonts"),
    }
}

#[cfg(windows)]
fn has_valid_sfnt_header(bytes: &[u8]) -> bool {
    if bytes.len() < 12 {
        return false;
    }
    match &bytes[..4] {
        [0x00, 0x01, 0x00, 0x00] | b"OTTO" | b"true" | b"typ1" => true,
        b"ttcf" => u32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) > 0,
        _ => false,
    }
}

#[cfg(windows)]
fn load_windows_fallback_fonts(fonts: &mut FontDefinitions) {
    const FALLBACK_GROUPS: &[(&str, &[&str])] = &[
        ("win_cjk", &["YuGothR.ttc", "msyh.ttc", "simsun.ttc"]),
        ("win_korean", &["malgun.ttf"]),
        ("win_symbols", &["seguisym.ttf"]),
        ("win_emoji", &["seguiemj.ttf"]),
    ];

    let fonts_dir = windows_fonts_dir();
    let semibold_family = FontFamily::Name(Arc::from(FONT_SEMIBOLD));

    for &(font_key, candidates) in FALLBACK_GROUPS {
        for &filename in candidates {
            let path = fonts_dir.join(filename);
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            if !has_valid_sfnt_header(&bytes) {
                continue;
            }

            let mut data = FontData::from_owned(bytes);
            data.index = 0;

            fonts.font_data.insert(font_key.to_owned(), Arc::new(data));
            if let Some(proportional) = fonts.families.get_mut(&FontFamily::Proportional) {
                proportional.push(font_key.to_owned());
            }
            if let Some(semibold) = fonts.families.get_mut(&semibold_family) {
                semibold.push(font_key.to_owned());
            }
            break;
        }
    }
}

/// Configures `egui` dark theme visuals, typography scale, and spacing tokens.
pub fn apply_theme(ctx: &Context) {
    ctx.set_theme(Theme::Dark);

    let mut style = Style {
        text_styles: [
            (TextStyle::Heading, semibold_font(15.0)),
            (TextStyle::Body, regular_font(13.0)),
            (TextStyle::Button, regular_font(13.0)),
            (TextStyle::Small, regular_font(11.5)),
            (TextStyle::Monospace, tabular_font(12.5)),
        ]
        .into(),
        ..Default::default()
    };

    style.spacing.item_spacing = Vec2::new(SPACE_SM, SPACE_SM);
    style.spacing.button_padding = Vec2::new(12.0, 6.0);
    style.spacing.interact_size = Vec2::new(40.0, CONTROL_HEIGHT);
    style.spacing.text_edit_width = 240.0;
    style.spacing.window_margin = Margin::same(SPACE_XL as i8);
    style.spacing.indent = SPACE_LG;

    // Solid (non-floating) slim scrollbar: reserves its own right gutter so it never
    // overlaps toggle switches, inputs, or row action links when the window is resized.
    let mut scroll = egui::style::ScrollStyle::solid();
    scroll.bar_width = 6.0;
    scroll.bar_inner_margin = 8.0;
    scroll.bar_outer_margin = 2.0;
    scroll.handle_min_length = 24.0;
    scroll.dormant_handle_opacity = 0.35;
    scroll.active_handle_opacity = 0.65;
    scroll.interact_handle_opacity = 0.85;
    scroll.dormant_background_opacity = 0.0;
    scroll.active_background_opacity = 0.12;
    scroll.interact_background_opacity = 0.22;
    style.spacing.scroll = scroll;

    let mut visuals = Visuals::dark();
    visuals.panel_fill = BG_CANVAS;
    visuals.window_fill = BG_SURFACE;
    visuals.faint_bg_color = BG_SURFACE;
    visuals.extreme_bg_color = BG_CONTROL;
    visuals.code_bg_color = BG_CONTROL;
    visuals.override_text_color = Some(TEXT_PRIMARY);
    visuals.hyperlink_color = TEXT_SECONDARY;
    visuals.warn_fg_color = STATUS_AMBER;
    visuals.error_fg_color = STATUS_RED;

    visuals.window_corner_radius = CornerRadius::same(CARD_RADIUS);
    visuals.window_stroke = Stroke::new(1.0, BORDER_HAIRLINE);
    visuals.window_shadow = Shadow::NONE;
    visuals.popup_shadow = Shadow::NONE;

    visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(0x58, 0x65, 0xF2, 0x48);
    visuals.selection.stroke = Stroke::new(1.0, ACCENT_BLURPLE);

    let control_radius = CornerRadius::same(CONTROL_RADIUS);

    visuals.widgets.noninteractive.bg_fill = BG_SURFACE;
    visuals.widgets.noninteractive.weak_bg_fill = BG_SURFACE;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER_HAIRLINE);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.noninteractive.corner_radius = control_radius;

    visuals.widgets.inactive.bg_fill = BG_CONTROL;
    visuals.widgets.inactive.weak_bg_fill = BG_CONTROL;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER_HAIRLINE);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.inactive.corner_radius = control_radius;
    visuals.widgets.inactive.expansion = 0.0;

    visuals.widgets.hovered.bg_fill = BG_CONTROL_HOVER;
    visuals.widgets.hovered.weak_bg_fill = BG_CONTROL_HOVER;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, Color32::from_rgb(0x3D, 0x41, 0x4A));
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.hovered.corner_radius = control_radius;
    visuals.widgets.hovered.expansion = 0.0;

    visuals.widgets.active.bg_fill = BG_CONTROL_ACTIVE;
    visuals.widgets.active.weak_bg_fill = BG_CONTROL_ACTIVE;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, ACCENT_BLURPLE);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.active.corner_radius = control_radius;
    visuals.widgets.active.expansion = 0.0;

    visuals.widgets.open.bg_fill = BG_CONTROL_HOVER;
    visuals.widgets.open.weak_bg_fill = BG_CONTROL_HOVER;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0, ACCENT_BLURPLE);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.open.corner_radius = control_radius;

    style.visuals = visuals;
    ctx.set_style_of(Theme::Dark, style);
}

/// Returns the standard Level 1 flat card/modal frame (`#1E1F22`, 1px `#2D3036` hairline, 8px radius).
pub fn card_frame() -> Frame {
    Frame::new()
        .fill(BG_SURFACE)
        .stroke(Stroke::new(1.0, BORDER_HAIRLINE))
        .corner_radius(CornerRadius::same(CARD_RADIUS))
        .inner_margin(Margin::same(SPACE_XL as i8))
}

/// Draws a full-width 1px `#2D3036` hairline divider.
pub fn hairline_divider(ui: &mut Ui) {
    let available = ui.available_width().max(1.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(available, 1.0), Sense::hover());
    ui.painter().hline(
        rect.x_range(),
        rect.center().y,
        Stroke::new(1.0, BORDER_HAIRLINE),
    );
}

/// Paints an 8px semantic status circle (never uses emoji glyphs).
pub fn status_dot(ui: &mut Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
    ui.painter().circle_filled(rect.center(), 4.0, color);
}

fn accent_button(ui: &mut Ui, label: &str, fill: Color32, hover: Color32) -> Response {
    ui.scope(|ui| {
        let visuals = ui.visuals_mut();
        visuals.widgets.inactive.weak_bg_fill = fill;
        visuals.widgets.inactive.bg_fill = fill;
        visuals.widgets.inactive.bg_stroke = Stroke::NONE;
        visuals.widgets.hovered.weak_bg_fill = hover;
        visuals.widgets.hovered.bg_fill = hover;
        visuals.widgets.hovered.bg_stroke = Stroke::NONE;
        visuals.widgets.active.weak_bg_fill = hover;
        visuals.widgets.active.bg_fill = hover;
        visuals.widgets.active.bg_stroke = Stroke::NONE;

        ui.add(
            Button::new(
                RichText::new(label)
                    .font(semibold_font(13.0))
                    .color(Color32::WHITE),
            )
            .min_size(Vec2::new(0.0, CONTROL_HEIGHT))
            .corner_radius(CornerRadius::same(CONTROL_RADIUS)),
        )
    })
    .inner
}

/// Primary Blurple action button (reserve for at most one primary action per view).
pub fn primary_button(ui: &mut Ui, label: &str) -> Response {
    accent_button(ui, label, ACCENT_BLURPLE, ACCENT_BLURPLE_HOVER)
}

/// Quiet neutral secondary button (`#26282D`, hover `#32353C`, 1px hairline border).
pub fn secondary_button(ui: &mut Ui, label: &str) -> Response {
    ui.add(
        Button::new(
            RichText::new(label)
                .font(regular_font(13.0))
                .color(TEXT_PRIMARY),
        )
        .fill(BG_CONTROL)
        .stroke(Stroke::new(1.0, BORDER_HAIRLINE))
        .min_size(Vec2::new(0.0, CONTROL_HEIGHT))
        .corner_radius(CornerRadius::same(CONTROL_RADIUS)),
    )
}

/// Coral Red button reserved for Locked (`Unlock`) or destructive actions.
pub fn danger_button(ui: &mut Ui, label: &str) -> Response {
    accent_button(ui, label, STATUS_RED, STATUS_RED_HOVER)
}

/// Borderless quiet action link for secondary folder shortcuts or table row actions.
pub fn quiet_link_button(ui: &mut Ui, label: &str, color: Color32) -> Response {
    ui.add(
        Button::new(RichText::new(label).font(regular_font(12.5)).color(color))
            .frame(false)
            .min_size(Vec2::new(0.0, 24.0)),
    )
}

/// Renders a single item inside a compact segmented control (tabs or All/Custom/Default filter).
pub fn segmented_item(ui: &mut Ui, label: &str, selected: bool) -> Response {
    let fill = if selected {
        BG_CONTROL_HOVER
    } else {
        Color32::TRANSPARENT
    };
    let text_color = if selected { TEXT_PRIMARY } else { TEXT_MUTED };
    let font = if selected {
        semibold_font(13.0)
    } else {
        regular_font(13.0)
    };
    let stroke = if selected {
        Stroke::new(1.0, Color32::from_rgb(0x3A, 0x3E, 0x47))
    } else {
        Stroke::NONE
    };

    ui.add(
        Button::new(RichText::new(label).font(font).color(text_color))
            .fill(fill)
            .stroke(stroke)
            .min_size(Vec2::new(0.0, 28.0))
            .corner_radius(CornerRadius::same(5)),
    )
}

/// Clean flat 36x20 toggle switch matching the dark Discord-native aesthetic,
/// with accessible Checkbox metadata for Windows UI Automation / screen readers.
pub fn toggle_switch(ui: &mut Ui, label: &str, on: &mut bool) -> Response {
    let desired_size = Vec2::new(36.0, 20.0);
    let (rect, mut response) = ui.allocate_exact_size(desired_size, Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::CheckBox, ui.is_enabled(), *on, label)
    });

    if ui.is_rect_visible(rect) {
        let track_fill = if *on {
            ACCENT_BLURPLE
        } else if response.hovered() {
            BG_CONTROL_HOVER
        } else {
            BG_CONTROL
        };
        let track_stroke = if *on {
            Stroke::NONE
        } else {
            Stroke::new(1.0, BORDER_HAIRLINE)
        };

        let radius = rect.height() * 0.5;
        ui.painter().rect(
            rect,
            CornerRadius::same(radius as u8),
            track_fill,
            track_stroke,
            StrokeKind::Inside,
        );

        let knob_radius = radius - 3.0;
        let knob_x = if *on {
            rect.right() - radius
        } else {
            rect.left() + radius
        };
        let knob_color = if *on { Color32::WHITE } else { TEXT_SECONDARY };
        ui.painter()
            .circle_filled(egui::pos2(knob_x, rect.center().y), knob_radius, knob_color);
    }

    response
}

/// Embedded 512x512 ZenRPC brand mark PNG used for the window icon and First Run setup card.
pub const APP_LOGO_PNG: &[u8] = include_bytes!("../../assets/logo/zenrpc-icon.png");

/// Decodes the bundled ZenRPC logo PNG into a crisp 32x32 RGBA window/taskbar icon.
pub fn app_window_icon() -> IconData {
    const SIZE: u32 = 32;

    if let Ok(img) = image::load_from_memory_with_format(APP_LOGO_PNG, image::ImageFormat::Png) {
        let resized = img.resize_exact(SIZE, SIZE, image::imageops::FilterType::Lanczos3);
        let rgba = resized.to_rgba8().into_raw();
        return IconData {
            rgba,
            width: SIZE,
            height: SIZE,
        };
    }

    // Defensive fallback if the embedded PNG somehow failed to decode.
    let mut rgba = vec![0u8; (SIZE * SIZE * 4) as usize];
    for pixel in rgba.as_chunks_mut::<4>().0 {
        *pixel = [
            ACCENT_BLURPLE.r(),
            ACCENT_BLURPLE.g(),
            ACCENT_BLURPLE.b(),
            0xFF,
        ];
    }
    IconData {
        rgba,
        width: SIZE,
        height: SIZE,
    }
}
