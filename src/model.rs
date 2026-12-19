use crate::manifest::Row;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Colours from a theme's Omarchy `colors.toml`, kept in `themes.json`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Theme {
    pub title: String,
    pub mode: String,
    pub background: String,
    pub foreground: String,
    pub accent: String,
    /// True when this repository bundles the theme in `custom-themes/<name>/`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub custom: bool,
}

impl Theme {
    pub fn light(&self) -> bool {
        self.mode == "light"
    }
}

/// An Aether blueprint. Aether reads `name` and `palette`; it ignores
/// `wallpaperSha256`, which records the image the palette came from.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Blueprint {
    pub name: String,
    pub palette: Palette,
    pub timestamp: i64,
    pub wallpaper_sha256: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Palette {
    pub colors: Vec<String>,
    pub wallpaper_url: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub light_mode: bool,
    pub mode: String,
}

/// The Aether blueprint of a whole bundled theme: its 16 ANSI colours and the
/// extra colours Aether applies, with the theme's first wallpaper.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThemeBlueprint {
    pub name: String,
    pub palette: ThemePalette,
    pub timestamp: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThemePalette {
    pub colors: Vec<String>,
    pub extended_colors: BTreeMap<String, String>,
    pub wallpaper_url: String,
    pub light_mode: bool,
    pub mode: String,
}

pub fn theme_blueprint_path(theme: &str) -> PathBuf {
    PathBuf::from(format!("custom-themes/{theme}/blueprint.json"))
}

/// The desktop screenshot of a bundled theme.
pub fn theme_preview_path(theme: &str) -> PathBuf {
    PathBuf::from(format!("docs/themes/{theme}.jpg"))
}

pub fn blueprint_path(row: &Row) -> PathBuf {
    PathBuf::from(format!("blueprints/{}/{}.json", row.theme, row.slug()))
}

pub fn preview_id(sha256: &str) -> &str {
    sha256.get(..12).unwrap_or(sha256)
}

pub fn preview_path(row: &Row) -> PathBuf {
    PathBuf::from(format!("docs/p/{}.jpg", preview_id(&row.sha256)))
}

pub fn cover_path(theme: &str) -> PathBuf {
    PathBuf::from(format!("docs/covers/{theme}.jpg"))
}

pub fn theme_page_path(theme: &str) -> PathBuf {
    PathBuf::from(format!("docs/t/{theme}/index.html"))
}

/// Fail if two different wallpapers ever share the same 12-hex preview prefix.
pub fn check_preview_collisions(rows: &[Row]) -> Result<()> {
    let mut seen: BTreeMap<&str, &str> = BTreeMap::new();
    for row in rows {
        let id = preview_id(&row.sha256);
        if let Some(&prev) = seen.get(id) {
            ensure!(prev == row.sha256, "preview id collision for {id}: {prev} and {}", row.sha256);
        } else {
            seen.insert(id, &row.sha256);
        }
    }
    Ok(())
}

pub fn read_theme_blueprint(root: &Path, theme: &str) -> Result<ThemeBlueprint> {
    let path = root.join(theme_blueprint_path(theme));
    let text = std::fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
    serde_json::from_str(&text).with_context(|| format!("parse {}", path.display()))
}

pub fn read_blueprint(root: &Path, row: &Row) -> Result<Blueprint> {
    let path = root.join(blueprint_path(row));
    let text = std::fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
    serde_json::from_str(&text).with_context(|| format!("parse {}", path.display()))
}

pub fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    std::fs::create_dir_all(path.parent().unwrap())?;
    let mut text = serde_json::to_string_pretty(value)?;
    text.push('\n');
    std::fs::write(path, text).with_context(|| format!("write {}", path.display()))
}
