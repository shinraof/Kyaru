use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SystemThemePalette {
    pub source: String,
    pub mode: String,
    pub primary: String,
    pub secondary: Option<String>,
    pub surface: Option<String>,
    pub on_surface: Option<String>,
    pub error: Option<String>,
}

impl Default for SystemThemePalette {
    fn default() -> Self {
        Self {
            source: "fallback".to_string(),
            mode: "dark".to_string(),
            primary: "#7aa2f7".to_string(),
            secondary: Some("#bb9af7".to_string()),
            surface: Some("#0d0f14".to_string()),
            on_surface: Some("#eef1f7".to_string()),
            error: Some("#f7768e".to_string()),
        }
    }
}

fn normalize_hex(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_matches(|c| c == '"' || c == '\'' || c == ';');
    if let Some(rest) = trimmed.strip_prefix('#') {
        if rest.len() == 6 && rest.chars().all(|c| c.is_ascii_hexdigit()) {
            return Some(format!("#{}", rest.to_ascii_lowercase()));
        }
    }
    let lower = trimmed.to_ascii_lowercase();
    if let Some(inner) = lower.strip_prefix("rgb(").and_then(|s| s.strip_suffix(')')) {
        let compact = inner.trim();
        if compact.len() == 6 && compact.chars().all(|c| c.is_ascii_hexdigit()) {
            return Some(format!("#{compact}"));
        }
        let parts: Vec<&str> = compact.split(',').map(str::trim).collect();
        if parts.len() == 3 {
            if let (Ok(r), Ok(g), Ok(b)) = (
                parts[0].parse::<u8>(),
                parts[1].parse::<u8>(),
                parts[2].parse::<u8>(),
            ) {
                return Some(format!("#{r:02x}{g:02x}{b:02x}"));
            }
        }
    }
    None
}

fn extract_css_var(css: &str, name: &str) -> Option<String> {
    for line in css.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix(name) {
            if let Some(val) = rest.trim_start().strip_prefix(':') {
                if let Some(hex) = normalize_hex(val.split(';').next().unwrap_or("")) {
                    return Some(hex);
                }
            }
        }
        if let Some(rest) = trimmed.strip_prefix("@define-color ") {
            let mut parts = rest.split_whitespace();
            if parts.next() == Some(name.trim_start_matches("--")) {
                if let Some(val) = parts.next() {
                    if let Some(hex) = normalize_hex(val) {
                        return Some(hex);
                    }
                }
            }
        }
    }
    None
}

fn extract_lua_local(lua: &str, name: &str) -> Option<String> {
    let prefix = format!("local {name}");
    for line in lua.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix(&prefix) {
            if let Some(val) = rest.trim_start().strip_prefix('=') {
                if let Some(hex) = normalize_hex(val) {
                    return Some(hex);
                }
            }
        }
    }
    None
}

fn extract_toml_mode(toml: &str) -> Option<String> {
    for line in toml.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('#') {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("mode") {
            if let Some(val) = rest.trim_start().strip_prefix('=') {
                let cleaned = val.trim().trim_matches(|c| c == '"' || c == '\'').to_ascii_lowercase();
                if cleaned == "dark" || cleaned == "light" {
                    return Some(cleaned);
                }
            }
        }
    }
    None
}

pub fn parse_noctalia_files(
    gtk_css: Option<&str>,
    hypr_lua: Option<&str>,
    config_toml: Option<&str>,
) -> SystemThemePalette {
    let mut palette = SystemThemePalette::default();
    let mut found_noctalia = false;

    if let Some(toml) = config_toml {
        if let Some(mode) = extract_toml_mode(toml) {
            palette.mode = mode;
            found_noctalia = true;
        }
    }

    if let Some(css) = gtk_css {
        if let Some(primary) =
            extract_css_var(css, "--accent-color").or_else(|| extract_css_var(css, "accent_color"))
        {
            palette.primary = primary;
            found_noctalia = true;
        }
        if let Some(surface) = extract_css_var(css, "--window-bg-color")
            .or_else(|| extract_css_var(css, "window_bg_color"))
        {
            palette.surface = Some(surface);
            found_noctalia = true;
        }
        if let Some(on_surface) = extract_css_var(css, "--window-fg-color")
            .or_else(|| extract_css_var(css, "window_fg_color"))
        {
            palette.on_surface = Some(on_surface);
            found_noctalia = true;
        }
        if let Some(secondary) = extract_css_var(css, "--success-color")
            .or_else(|| extract_css_var(css, "success_color"))
        {
            palette.secondary = Some(secondary);
            found_noctalia = true;
        }
        if let Some(error) =
            extract_css_var(css, "--error-color").or_else(|| extract_css_var(css, "error_color"))
        {
            palette.error = Some(error);
            found_noctalia = true;
        }
    }

    if let Some(lua) = hypr_lua {
        if let Some(primary) = extract_lua_local(lua, "primary") {
            palette.primary = primary;
            found_noctalia = true;
        }
        if let Some(secondary) = extract_lua_local(lua, "secondary") {
            palette.secondary = Some(secondary);
            found_noctalia = true;
        }
        if let Some(surface) = extract_lua_local(lua, "surface") {
            palette.surface = Some(surface);
            found_noctalia = true;
        }
        if let Some(on_surface) = extract_lua_local(lua, "on_surface") {
            palette.on_surface = Some(on_surface);
            found_noctalia = true;
        }
        if let Some(error) = extract_lua_local(lua, "error") {
            palette.error = Some(error);
            found_noctalia = true;
        }
    }

    if found_noctalia {
        palette.source = "noctalia".to_string();
    }
    palette
}

fn read_optional_file(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok()
}

pub fn load_system_theme_palette() -> SystemThemePalette {
    let config_dir = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")));

    let Some(base) = config_dir else {
        return SystemThemePalette::default();
    };

    let gtk_css = read_optional_file(&base.join("gtk-4.0/noctalia.css"));
    let hypr_lua = read_optional_file(&base.join("hypr/noctalia.lua"));
    let config_toml = read_optional_file(&base.join("noctalia/config.toml"));

    parse_noctalia_files(
        gtk_css.as_deref(),
        hypr_lua.as_deref(),
        config_toml.as_deref(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_noctalia_css_lua_and_toml() {
        let css = r#"
            :root {
                --accent-color: #7aa2f7;
                --window-bg-color: #000000;
                --window-fg-color: #c0caf5;
                --error-color: #f7768e;
                --success-color: #bb9af7;
            }
        "#;
        let lua = r#"
            local primary = "rgb(89b4fa)"
            local secondary = "rgb(cba6f7)"
            local surface = "rgb(11111b)"
            local on_surface = "rgb(cdd6f4)"
            local error = "rgb(f38ba8)"
        "#;
        let toml = r#"
            [theme]
            mode = "light"
        "#;

        let parsed = parse_noctalia_files(Some(css), Some(lua), Some(toml));
        assert_eq!(parsed.source, "noctalia");
        assert_eq!(parsed.mode, "light");
        assert_eq!(parsed.primary, "#89b4fa");
        assert_eq!(parsed.secondary.as_deref(), Some("#cba6f7"));
        assert_eq!(parsed.surface.as_deref(), Some("#11111b"));
        assert_eq!(parsed.on_surface.as_deref(), Some("#cdd6f4"));
        assert_eq!(parsed.error.as_deref(), Some("#f38ba8"));
    }

    #[test]
    fn falls_back_when_no_files_present() {
        let parsed = parse_noctalia_files(None, None, None);
        assert_eq!(parsed, SystemThemePalette::default());
        assert_eq!(parsed.source, "fallback");
    }

    #[test]
    fn parses_rgb_decimal_triplets_and_define_color() {
        let css = "@define-color accent_color #f5c2e7;\n";
        let lua = "local surface = \"rgb(16, 20, 24)\"\n";
        let parsed = parse_noctalia_files(Some(css), Some(lua), None);
        assert_eq!(parsed.source, "noctalia");
        assert_eq!(parsed.primary, "#f5c2e7");
        assert_eq!(parsed.surface.as_deref(), Some("#101418"));
    }
}
