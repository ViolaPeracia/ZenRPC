//! 3-tier preview icon pipeline, custom PNG import validation, and `egui` texture caching.
//!
//! Resolution order:
//! 1. User local icons directory (`<config_dir>/icons/<sanitized_key>.png`)
//! 2. All 89 built-in PNGs embedded at compile time from `assets/art_assets/`
//! 3. Clean generated rounded monogram badge (1–2 uppercase initials on muted surface)

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};

use egui::{
    Align2, ColorImage, CornerRadius, Image, Sense, Stroke, StrokeKind, TextureHandle,
    TextureOptions, Ui, Vec2,
};
use image::imageops::FilterType;

use crate::config::write_bytes_atomic;
use crate::gui::theme;
use crate::mappings::sanitize_icon_key;

/// Standard 8-byte PNG file signature.
pub const PNG_MAGIC: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
/// Maximum accepted file size for user-imported PNG icons (4 MiB).
pub const MAX_CUSTOM_ICON_BYTES: u64 = 4 * 1024 * 1024;
/// Maximum decoded pixel dimension accepted when importing or loading a custom PNG icon.
pub const MAX_CUSTOM_ICON_DIMENSION: u32 = 4096;
/// Maximum cached GPU texture side length for preview icons (crisp for 72px & 20px).
const MAX_TEXTURE_SIDE: u32 = 144;

macro_rules! define_embedded_icons {
    ($($key:literal),* $(,)?) => {
        /// Complete list of all 89 built-in art asset keys embedded into `zenrpc.exe`.
        pub const EMBEDDED_ICON_KEYS: &[&str] = &[$($key),*];

        /// Returns the compiled PNG bytes for a built-in icon key (case-insensitive).
        pub fn embedded_icon_bytes(key: &str) -> Option<&'static [u8]> {
            match key.trim().to_ascii_lowercase().as_str() {
                $($key => Some(include_bytes!(concat!("../../assets/art_assets/", $key, ".png"))),)*
                _ => None,
            }
        }

        fn canonical_embedded_key(key: &str) -> Option<&'static str> {
            match key.trim().to_ascii_lowercase().as_str() {
                $($key => Some($key),)*
                _ => None,
            }
        }
    };
}

define_embedded_icons!(
    "aftereffects",
    "alacritty",
    "antigravity",
    "arc",
    "audacity",
    "bilibili",
    "blender",
    "brave",
    "calculator",
    "canva",
    "capcut",
    "chatgpt",
    "chrome",
    "chromium",
    "claude",
    "cursor",
    "davinci",
    "discord",
    "docker",
    "dolphin",
    "edge",
    "emacs",
    "epicgames",
    "epiphany",
    "evince",
    "excel",
    "explorer",
    "facebook",
    "figma",
    "firefox",
    "geany",
    "gimp",
    "github",
    "gmail",
    "googledocs",
    "idea",
    "inkscape",
    "kate",
    "kdenlive",
    "kitty",
    "krita",
    "leetcode",
    "libreoffice",
    "mal",
    "messenger",
    "mpv",
    "neovim",
    "netflix",
    "notepad",
    "notion",
    "obs",
    "obsidian",
    "okular",
    "opera",
    "orca",
    "photoshop",
    "postman",
    "powerpoint",
    "premiere",
    "pycharm",
    "reddit",
    "rider",
    "riot",
    "slack",
    "soundcloud",
    "spotify",
    "stackoverflow",
    "steam",
    "sublime",
    "teams",
    "telegram",
    "terminal",
    "tor",
    "twitch",
    "visualstudio",
    "vivaldi",
    "vlc",
    "vscode",
    "webstorm",
    "wezterm",
    "whatsapp",
    "windsurf",
    "word",
    "x",
    "youtube",
    "zalo",
    "zed",
    "zen",
    "zoom",
);

/// Resolved icon source selected by the 3-tier lookup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IconSource {
    /// Tier 1: User-provided PNG inside `<config_dir>/icons/<key>.png`.
    UserFile(PathBuf),
    /// Tier 2: Built-in PNG embedded from `assets/art_assets/`.
    Embedded(&'static str),
    /// Tier 3: Fallback generated monogram initials (1–2 uppercase characters).
    Monogram(String),
}

/// Computes 1–2 uppercase Unicode initials for the fallback monogram badge.
pub fn monogram_initials(display_name: &str) -> String {
    let words: Vec<&str> = display_name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|segment| !segment.is_empty())
        .collect();

    if words.len() >= 2 {
        let mut out = String::new();
        if let Some(ch) = words[0].chars().next() {
            out.extend(ch.to_uppercase());
        }
        if let Some(ch) = words[1].chars().next() {
            out.extend(ch.to_uppercase());
        }
        if !out.is_empty() {
            return out;
        }
    }

    if let Some(word) = words.first() {
        let mut out = String::new();
        for ch in word.chars().take(2) {
            out.extend(ch.to_uppercase());
        }
        if !out.is_empty() {
            return out;
        }
    }

    "?".to_string()
}

/// Safely resolves `<icons_dir>/<sanitized_key>.png`, rejecting traversal or unsafe keys.
pub fn safe_user_icon_path(icons_dir: &Path, icon_key: &str) -> Option<PathBuf> {
    let safe_key = sanitize_icon_key(icon_key)?;
    let file_name = format!("{safe_key}.png");
    let candidate = icons_dir.join(&file_name);
    if candidate.file_name().and_then(|n| n.to_str()) != Some(file_name.as_str()) {
        return None;
    }
    if candidate.parent() != Some(icons_dir) {
        return None;
    }
    Some(candidate)
}

/// Resolves an icon through the 3-tier lookup: user PNG -> embedded PNG -> monogram initials.
pub fn resolve_icon_source(
    icons_dir: &Path,
    icon_key: Option<&str>,
    fallback_name: &str,
) -> IconSource {
    if let Some(raw_key) = icon_key
        && let Some(safe_key) = sanitize_icon_key(raw_key)
    {
        if let Some(user_path) = safe_user_icon_path(icons_dir, &safe_key)
            && user_path.is_file()
        {
            return IconSource::UserFile(user_path);
        }

        if let Some(canonical) = canonical_embedded_key(&safe_key) {
            return IconSource::Embedded(canonical);
        }
    }

    IconSource::Monogram(monogram_initials(fallback_name))
}

/// Validates and atomically copies a user-selected PNG into `<icons_dir>/<sanitized_key>.png`.
///
/// Rejects path traversal / invalid keys, files over 4 MiB, non-PNG magic bytes, and corrupt
/// or excessively large PNG images.
pub fn import_custom_icon_png(
    src_path: &Path,
    icons_dir: &Path,
    icon_key: &str,
) -> Result<PathBuf, String> {
    let safe_key = sanitize_icon_key(icon_key).ok_or_else(|| {
        "Icon key must contain only letters, digits, underscores, or hyphens.".to_string()
    })?;

    let metadata = fs::metadata(src_path)
        .map_err(|err| format!("Could not read selected image metadata: {err}"))?;
    if !metadata.is_file() {
        return Err("Selected path is not a regular file.".to_string());
    }
    if metadata.len() == 0 {
        return Err("Selected PNG file is empty.".to_string());
    }
    if metadata.len() > MAX_CUSTOM_ICON_BYTES {
        return Err("PNG file exceeds the 4 MB maximum size limit.".to_string());
    }

    let file =
        File::open(src_path).map_err(|err| format!("Could not open selected PNG file: {err}"))?;
    let mut bytes = Vec::with_capacity(metadata.len().min(MAX_CUSTOM_ICON_BYTES) as usize);
    file.take(MAX_CUSTOM_ICON_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|err| format!("Could not read selected PNG file: {err}"))?;

    if bytes.len() as u64 > MAX_CUSTOM_ICON_BYTES {
        return Err("PNG file exceeds the 4 MB maximum size limit.".to_string());
    }
    if !bytes.starts_with(&PNG_MAGIC) {
        return Err("Selected file is not a valid PNG image (invalid file header).".to_string());
    }

    validate_png_dimensions(&bytes)?;
    let _decoded = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
        .map_err(|err| format!("PNG image could not be decoded: {err}"))?;

    let dest_path = safe_user_icon_path(icons_dir, &safe_key)
        .ok_or_else(|| "Resolved destination icon path is unsafe.".to_string())?;

    write_bytes_atomic(&dest_path, &bytes, ".zenrpc-icon")
        .map_err(|err| format!("Failed to save icon file: {err}"))?;
    Ok(dest_path)
}

/// Exports every embedded built-in PNG art asset into `dest_dir` atomically.
///
/// Skips rewriting files whose on-disk bytes already match the embedded asset and returns
/// the total number of embedded assets present in `dest_dir`.
pub fn export_embedded_art_assets(dest_dir: &Path) -> Result<usize, String> {
    if dest_dir.as_os_str().is_empty() {
        return Err("Export directory path cannot be empty.".to_string());
    }
    fs::create_dir_all(dest_dir).map_err(|err| {
        format!(
            "Could not create art assets directory '{}': {err}",
            dest_dir.display()
        )
    })?;

    let mut total = 0usize;
    for key in EMBEDDED_ICON_KEYS {
        let bytes = embedded_icon_bytes(key)
            .ok_or_else(|| format!("Missing embedded art asset for key '{key}'."))?;
        let dest_path = dest_dir.join(format!("{key}.png"));
        let already_matches = fs::read(&dest_path).ok().as_deref() == Some(bytes);
        if !already_matches {
            write_bytes_atomic(&dest_path, bytes, ".zenrpc-art-asset")
                .map_err(|err| format!("Failed to export '{key}.png': {err}"))?;
        }
        total += 1;
    }

    Ok(total)
}

/// Reads only the PNG IHDR header (without allocating pixel buffers) and verifies
/// dimensions lie within `1..=MAX_CUSTOM_ICON_DIMENSION`.
pub fn validate_png_dimensions(bytes: &[u8]) -> Result<(u32, u32), String> {
    let reader = image::ImageReader::with_format(Cursor::new(bytes), image::ImageFormat::Png);
    let (width, height) = reader
        .into_dimensions()
        .map_err(|err| format!("PNG header could not be read: {err}"))?;

    if width == 0
        || height == 0
        || width > MAX_CUSTOM_ICON_DIMENSION
        || height > MAX_CUSTOM_ICON_DIMENSION
    {
        return Err(format!(
            "PNG dimensions must be between 1x1 and {MAX_CUSTOM_ICON_DIMENSION}x{MAX_CUSTOM_ICON_DIMENSION} pixels."
        ));
    }

    Ok((width, height))
}

/// Cached `egui` preview icon store supporting user overrides, embedded PNGs, and monograms.
pub struct IconStore {
    icons_dir: PathBuf,
    textures: HashMap<String, Option<TextureHandle>>,
    revision: u64,
}

impl IconStore {
    /// Creates an empty icon store backed by `icons_dir`.
    pub fn new(icons_dir: PathBuf) -> Self {
        Self {
            icons_dir,
            textures: HashMap::new(),
            revision: 0,
        }
    }

    /// Returns the configured local user icons directory.
    pub fn icons_dir(&self) -> &Path {
        &self.icons_dir
    }

    /// Invalidates a cached icon texture (for example after importing a custom PNG).
    pub fn invalidate(&mut self, icon_key: &str) {
        if let Some(safe) = sanitize_icon_key(icon_key) {
            let lower = safe.to_ascii_lowercase();
            self.textures.remove(&safe);
            self.textures.remove(&lower);
            self.revision = self.revision.wrapping_add(1);
        }
    }

    /// Clears all cached icon textures so user overrides on disk are re-read cleanly.
    pub fn invalidate_all(&mut self) {
        self.textures.clear();
        self.revision = self.revision.wrapping_add(1);
    }

    /// Paints the bundled ZenRPC brand logo (cached as a GPU texture once).
    pub fn paint_app_logo(&mut self, ui: &mut Ui, size: f32, corner_radius: u8) {
        const LOGO_CACHE_KEY: &str = "__zenrpc_app_logo__";
        let texture = if let Some(cached) = self.textures.get(LOGO_CACHE_KEY) {
            cached.clone()
        } else {
            let loaded = load_texture_from_png_bytes(ui.ctx(), theme::APP_LOGO_PNG, LOGO_CACHE_KEY);
            self.textures
                .insert(LOGO_CACHE_KEY.to_string(), loaded.clone());
            loaded
        };

        if let Some(tex) = texture {
            ui.add(
                Image::from_texture(&tex)
                    .fit_to_exact_size(Vec2::splat(size))
                    .corner_radius(CornerRadius::same(corner_radius)),
            );
        } else {
            paint_monogram_tile(ui, size, corner_radius, "ZR");
        }
    }

    /// Paints a square rounded preview icon using 3-tier resolution.
    ///
    /// Checks the in-memory texture cache first so repainting never hits the filesystem on
    /// every frame; callers invoke [`Self::invalidate`] or [`Self::invalidate_all`] after
    /// importing icons or reloading config.
    pub fn paint_icon(
        &mut self,
        ui: &mut Ui,
        size: f32,
        corner_radius: u8,
        icon_key: Option<&str>,
        fallback_name: &str,
    ) {
        let texture = if let Some(safe_key) = icon_key.and_then(sanitize_icon_key) {
            let cache_key = safe_key.to_ascii_lowercase();
            if let Some(cached) = self.textures.get(&cache_key) {
                cached.clone()
            } else {
                let source = resolve_icon_source(&self.icons_dir, Some(&safe_key), fallback_name);
                let rev = self.revision;
                let loaded = match source {
                    IconSource::UserFile(ref path) => {
                        load_texture_from_file(ui.ctx(), path, &format!("user:{cache_key}:{rev}"))
                            .or_else(|| {
                                embedded_icon_bytes(&cache_key).and_then(|bytes| {
                                    load_texture_from_png_bytes(
                                        ui.ctx(),
                                        bytes,
                                        &format!("embedded:{cache_key}:{rev}"),
                                    )
                                })
                            })
                    }
                    IconSource::Embedded(canonical) => {
                        embedded_icon_bytes(canonical).and_then(|bytes| {
                            load_texture_from_png_bytes(
                                ui.ctx(),
                                bytes,
                                &format!("embedded:{canonical}:{rev}"),
                            )
                        })
                    }
                    IconSource::Monogram(_) => None,
                };
                self.textures.insert(cache_key, loaded.clone());
                loaded
            }
        } else {
            None
        };

        if let Some(handle) = texture {
            ui.add(
                Image::from_texture(&handle)
                    .fit_to_exact_size(Vec2::splat(size))
                    .corner_radius(CornerRadius::same(corner_radius)),
            );
        } else {
            let initials = monogram_initials(fallback_name);
            paint_monogram_tile(ui, size, corner_radius, &initials);
        }
    }
}

fn load_texture_from_file(ctx: &egui::Context, path: &Path, name: &str) -> Option<TextureHandle> {
    let metadata = fs::metadata(path).ok()?;
    if !metadata.is_file() || metadata.len() == 0 || metadata.len() > MAX_CUSTOM_ICON_BYTES {
        return None;
    }

    let file = File::open(path).ok()?;
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.take(MAX_CUSTOM_ICON_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_CUSTOM_ICON_BYTES || !bytes.starts_with(&PNG_MAGIC) {
        return None;
    }

    load_texture_from_png_bytes(ctx, &bytes, name)
}

fn load_texture_from_png_bytes(
    ctx: &egui::Context,
    bytes: &[u8],
    name: &str,
) -> Option<TextureHandle> {
    validate_png_dimensions(bytes).ok()?;
    let decoded = image::load_from_memory_with_format(bytes, image::ImageFormat::Png).ok()?;
    let resized = if decoded.width() > MAX_TEXTURE_SIDE || decoded.height() > MAX_TEXTURE_SIDE {
        decoded.resize(MAX_TEXTURE_SIDE, MAX_TEXTURE_SIDE, FilterType::Triangle)
    } else {
        decoded
    };
    let rgba = resized.to_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    let color_image = ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
    Some(ctx.load_texture(name.to_owned(), color_image, TextureOptions::LINEAR))
}

fn paint_monogram_tile(ui: &mut Ui, size: f32, corner_radius: u8, initials: &str) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }

    let painter = ui.painter();
    painter.rect(
        rect,
        CornerRadius::same(corner_radius),
        theme::BG_CONTROL,
        Stroke::new(1.0, theme::BORDER_HAIRLINE),
        StrokeKind::Inside,
    );

    let font_size = (size * 0.40).clamp(9.0, 28.0);
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        initials,
        theme::semibold_font(font_size),
        theme::TEXT_SECONDARY,
    );
}
