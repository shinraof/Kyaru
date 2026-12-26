//! Managed `libmpv` plugin / Lua & JS script registry, curated installers
//! (`Ajatt-Tools/videoclip`, `po5/mpv_sponsorblock`), and `script-opts/*.conf` editor.
//!
//! Security & confinement invariants:
//! * Configuration is stored in local-only SQLite `settings` key `mpv_plugins_config_v1`
//!   (explicitly excluded from `WHITELISTED_SYNC_SETTINGS`).
//! * One-click installs only fetch from a hardcoded allowlist of HTTPS GitHub archive URLs
//!   via `remote_fetch::fetch_public_bytes`.
//! * ZIP archive extraction rejects path traversal, symlinks, `__MACOSX`, and oversized payloads,
//!   and verifies every written path remains strictly inside `<app_data_dir>/mpv/`.
//! * Script-opt names and plugin IDs are strictly validated before touching the filesystem.

use std::collections::HashSet;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::process::Command;

use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::db::error::DbError;
use crate::db::{DbHandle, DbPriority};
use crate::remote_fetch::{fetch_public_bytes, FetchMethod};

/// Local-only SQLite `settings` key for MPV plugin configuration.
/// Intentionally excluded from `WHITELISTED_SYNC_SETTINGS` so host script toggles stay per-device.
pub const MPV_PLUGINS_CONFIG_SETTING_KEY: &str = "mpv_plugins_config_v1";

const MAX_PLUGIN_ARCHIVE_BYTES: usize = 25 * 1024 * 1024;
const MAX_PLUGIN_ARCHIVE_ENTRIES: usize = 512;
const MAX_PLUGIN_FILE_BYTES: usize = 10 * 1024 * 1024;
const MAX_PLUGIN_TOTAL_EXTRACTED_BYTES: usize = 25 * 1024 * 1024;
const MAX_SCRIPT_OPT_BYTES: usize = 64 * 1024;

// =========================================================================
// Curated Plugin Catalog (Hardcoded HTTPS Allowlist)
// =========================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CuratedInstallLayout {
    /// Extract entire repository contents into `scripts/<plugin_id>/` (must contain `main.lua`).
    ScriptDirectory,
    /// Extract top-level `sponsorblock.lua` and `sponsorblock_shared/` directly into `scripts/`.
    SponsorBlockFlat,
}

#[derive(Debug, Clone, Copy)]
struct CuratedPluginSpec {
    id: &'static str,
    name: &'static str,
    repo: &'static str,
    homepage_url: &'static str,
    description: &'static str,
    script_opt_name: &'static str,
    required_tool: Option<&'static str>,
    default_keybinding: &'static str,
    archive_urls: &'static [&'static str],
    layout: CuratedInstallLayout,
    default_script_opt: &'static str,
}

const DEFAULT_VIDEOCLIP_CONF: &str = r#"# Kyaru default videoclip.conf (Ajatt-Tools/videoclip)
# Note: mpv does not allow spaces around '=' in script-opts files.
video_folder_path=~/Videos
audio_folder_path=~/Music
font_size=24
osd_align=7
osd_outline=1.5
clean_filename=yes
video_width=-2
video_height=480
video_bitrate=1M
video_format=mp4
video_quality=23
preset=faster
video_fps=auto
use_ffmpeg=yes
"#;

const DEFAULT_SPONSORBLOCK_CONF: &str = r#"# Kyaru default sponsorblock.conf (po5/mpv_sponsorblock)
# Note: mpv does not allow spaces around '=' in script-opts files.
server_address=https://sponsor.ajay.app
categories=sponsor,intro,outro,interaction,selfpromo,filler
skip_categories=sponsor
skip_once=yes
make_chapters=yes
min_duration=1
report_views=yes
"#;

const CURATED_PLUGINS: &[CuratedPluginSpec] = &[
    CuratedPluginSpec {
        id: "videoclip",
        name: "Videoclip",
        repo: "Ajatt-Tools/videoclip",
        homepage_url: "https://github.com/Ajatt-Tools/videoclip",
        description: "Export video and audio clips from the player.",
        script_opt_name: "videoclip",
        required_tool: Some("ffmpeg"),
        default_keybinding: "c",
        archive_urls: &[
            "https://codeload.github.com/Ajatt-Tools/videoclip/zip/HEAD",
            "https://codeload.github.com/Ajatt-Tools/videoclip/zip/refs/heads/master",
            "https://codeload.github.com/Ajatt-Tools/videoclip/zip/refs/heads/main",
        ],
        layout: CuratedInstallLayout::ScriptDirectory,
        default_script_opt: DEFAULT_VIDEOCLIP_CONF,
    },
    CuratedPluginSpec {
        id: "sponsorblock",
        name: "SponsorBlock",
        repo: "po5/mpv_sponsorblock",
        homepage_url: "https://github.com/po5/mpv_sponsorblock",
        description: "Skips sponsors, intros, and outros on YouTube with chapter markers.",
        script_opt_name: "sponsorblock",
        required_tool: Some("python3"),
        default_keybinding: "g / G / h / H",
        archive_urls: &[
            "https://codeload.github.com/po5/mpv_sponsorblock/zip/HEAD",
            "https://codeload.github.com/po5/mpv_sponsorblock/zip/refs/heads/master",
            "https://codeload.github.com/po5/mpv_sponsorblock/zip/refs/heads/main",
        ],
        layout: CuratedInstallLayout::SponsorBlockFlat,
        default_script_opt: DEFAULT_SPONSORBLOCK_CONF,
    },
];

fn find_curated(id: &str) -> Option<&'static CuratedPluginSpec> {
    CURATED_PLUGINS.iter().find(|spec| spec.id == id)
}

// =========================================================================
// Public DTOs
// =========================================================================

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MpvPluginsConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub allow_mpv_osd: bool,
    #[serde(default = "default_true")]
    pub forward_unbound_keys: bool,
    #[serde(default)]
    pub disabled_plugins: Vec<String>,
}

fn default_true() -> bool {
    true
}

impl Default for MpvPluginsConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            allow_mpv_osd: true,
            forward_unbound_keys: true,
            disabled_plugins: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateMpvPluginsConfigInput {
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub allow_mpv_osd: Option<bool>,
    #[serde(default)]
    pub forward_unbound_keys: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MpvHostToolStatus {
    pub name: String,
    pub available: bool,
    pub version: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MpvPluginInfo {
    pub id: String,
    pub name: String,
    pub curated: bool,
    pub installed: bool,
    pub enabled: bool,
    pub description: String,
    pub repo: Option<String>,
    pub homepage_url: Option<String>,
    pub entry_path: Option<String>,
    pub script_opt_name: String,
    pub has_script_opt: bool,
    pub required_tool: Option<String>,
    pub required_tool_available: Option<bool>,
    pub default_keybinding: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MpvPluginsOverview {
    pub config: MpvPluginsConfig,
    pub mpv_config_dir: String,
    pub scripts_dir: String,
    pub script_opts_dir: String,
    pub host_tools: Vec<MpvHostToolStatus>,
    pub plugins: Vec<MpvPluginInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MpvScriptOptFile {
    pub name: String,
    pub path: String,
    pub exists: bool,
    pub content: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveMpvScriptOptInput {
    pub name: String,
    pub content: String,
}

#[derive(Debug, Clone)]
pub struct MpvRuntimePluginPlan {
    pub config_dir: PathBuf,
    pub enabled: bool,
    pub allow_mpv_osd: bool,
    pub script_paths: Vec<PathBuf>,
}

// =========================================================================
// Directory & Validation Helpers
// =========================================================================

pub fn mpv_config_dir(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join("mpv")
}

pub fn mpv_scripts_dir(app_data_dir: &Path) -> PathBuf {
    mpv_config_dir(app_data_dir).join("scripts")
}

pub fn mpv_script_opts_dir(app_data_dir: &Path) -> PathBuf {
    mpv_config_dir(app_data_dir).join("script-opts")
}

fn ensure_mpv_dirs(app_data_dir: &Path) -> Result<(PathBuf, PathBuf, PathBuf), DbError> {
    let base = mpv_config_dir(app_data_dir);
    let scripts = base.join("scripts");
    let opts = base.join("script-opts");
    std::fs::create_dir_all(&scripts)
        .map_err(|e| DbError::Validation(format!("Failed to create mpv scripts dir: {e}")))?;
    std::fs::create_dir_all(&opts)
        .map_err(|e| DbError::Validation(format!("Failed to create mpv script-opts dir: {e}")))?;
    Ok((base, scripts, opts))
}

pub fn validate_plugin_id(id: &str) -> Result<String, DbError> {
    let trimmed = id.trim();
    if trimmed.is_empty()
        || trimmed.len() > 80
        || trimmed == "."
        || trimmed == ".."
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
    {
        return Err(DbError::Validation(format!(
            "Invalid MPV plugin identifier: '{trimmed}'"
        )));
    }
    Ok(trimmed.to_string())
}

pub fn validate_script_opt_name(name: &str) -> Result<String, DbError> {
    let trimmed = name.trim().strip_suffix(".conf").unwrap_or(name.trim());
    if trimmed.is_empty()
        || trimmed.len() > 64
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
    {
        return Err(DbError::Validation(format!(
            "Invalid script-opt name: '{name}'"
        )));
    }
    Ok(trimmed.to_string())
}

fn sanitize_zip_rel_path(raw: &str) -> Option<String> {
    let normalized = raw.replace('\\', "/");
    if normalized.is_empty()
        || normalized.starts_with('/')
        || normalized.ends_with('/')
        || normalized.contains('\0')
    {
        return None;
    }
    for seg in normalized.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return None;
        }
    }
    if normalized.starts_with("__MACOSX/") || normalized.contains("/__MACOSX/") {
        return None;
    }
    Some(normalized)
}

fn strip_top_level_dir(rel: &str) -> Option<&str> {
    let (_, rest) = rel.split_once('/')?;
    if rest.is_empty() {
        None
    } else {
        Some(rest)
    }
}

fn write_confined_file(base_dir: &Path, rel_path: &str, bytes: &[u8]) -> Result<PathBuf, DbError> {
    let canonical_base = std::fs::canonicalize(base_dir)
        .map_err(|e| DbError::Validation(format!("Failed to resolve plugin directory: {e}")))?;
    let mut target = canonical_base.clone();
    for seg in rel_path.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return Err(DbError::Validation(format!(
                "Unsafe archive path segment: '{rel_path}'"
            )));
        }
        target.push(seg);
    }
    if !target.starts_with(&canonical_base) {
        return Err(DbError::Validation(
            "Archive entry escaped target directory".into(),
        ));
    }
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| DbError::Validation(format!("Failed to create plugin subdir: {e}")))?;
        let canonical_parent = std::fs::canonicalize(parent).map_err(|e| {
            DbError::Validation(format!("Failed to verify plugin parent dir: {e}"))
        })?;
        if !canonical_parent.starts_with(&canonical_base) {
            return Err(DbError::Validation(
                "Plugin parent path escaped target directory".into(),
            ));
        }
    }
    std::fs::write(&target, bytes)
        .map_err(|e| DbError::Validation(format!("Failed to write plugin file: {e}")))?;
    Ok(target)
}

// =========================================================================
// SQLite Local-Only Config Persistence
// =========================================================================

pub fn load_config_sync(conn: &Connection) -> Result<MpvPluginsConfig, DbError> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM settings WHERE key = ?1",
            params![MPV_PLUGINS_CONFIG_SETTING_KEY],
            |row| row.get(0),
        )
        .optional()?;
    let Some(raw) = raw else {
        return Ok(MpvPluginsConfig::default());
    };
    serde_json::from_str::<MpvPluginsConfig>(&raw)
        .map_err(|e| DbError::Validation(format!("Invalid stored MPV plugins config: {e}")))
}

fn save_config_sync(
    conn: &Connection,
    device_id: &str,
    cfg: &MpvPluginsConfig,
) -> Result<(), DbError> {
    let payload = serde_json::to_string(cfg)
        .map_err(|e| DbError::Validation(format!("Failed to serialize MPV plugins config: {e}")))?;
    let now = Utc::now().timestamp_millis();
    conn.execute(
        "INSERT INTO settings (key, value, updated_at, updated_by_device_id)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(key) DO UPDATE SET
           value = excluded.value,
           updated_at = excluded.updated_at,
           updated_by_device_id = excluded.updated_by_device_id",
        params![MPV_PLUGINS_CONFIG_SETTING_KEY, payload, now, device_id],
    )?;
    Ok(())
}

pub async fn get_config(db: &DbHandle) -> Result<MpvPluginsConfig, DbError> {
    db.read(load_config_sync).await
}

pub async fn update_config(
    db: &DbHandle,
    input: UpdateMpvPluginsConfigInput,
) -> Result<MpvPluginsConfig, DbError> {
    let dev = db.device_id().to_string();
    db.write_internal(DbPriority::High, move |conn| {
        let mut cfg = load_config_sync(conn)?;
        if let Some(enabled) = input.enabled {
            cfg.enabled = enabled;
        }
        if let Some(allow_osd) = input.allow_mpv_osd {
            cfg.allow_mpv_osd = allow_osd;
        }
        if let Some(fwd) = input.forward_unbound_keys {
            cfg.forward_unbound_keys = fwd;
        }
        save_config_sync(conn, &dev, &cfg)?;
        Ok(cfg)
    })
    .await
}

pub async fn set_plugin_enabled(
    db: &DbHandle,
    plugin_id: &str,
    enabled: bool,
) -> Result<MpvPluginsConfig, DbError> {
    let id = validate_plugin_id(plugin_id)?;
    let dev = db.device_id().to_string();
    db.write_internal(DbPriority::High, move |conn| {
        let mut cfg = load_config_sync(conn)?;
        if enabled {
            cfg.disabled_plugins.retain(|d| d != &id);
            cfg.enabled = true;
        } else if !cfg.disabled_plugins.iter().any(|d| d == &id) {
            cfg.disabled_plugins.push(id);
        }
        save_config_sync(conn, &dev, &cfg)?;
        Ok(cfg)
    })
    .await
}

// =========================================================================
// Host Dependency Probing (No Shell Execution)
// =========================================================================

fn probe_tool(candidates: &[&str], display_name: &str) -> MpvHostToolStatus {
    for bin in candidates {
        let output = Command::new(bin).arg("--version").output();
        if let Ok(out) = output {
            if out.status.success() {
                let first_line = String::from_utf8_lossy(&out.stdout)
                    .lines()
                    .next()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|s| s.chars().take(80).collect::<String>());
                return MpvHostToolStatus {
                    name: display_name.to_string(),
                    available: true,
                    version: first_line,
                };
            }
        }
    }
    MpvHostToolStatus {
        name: display_name.to_string(),
        available: false,
        version: None,
    }
}

pub fn probe_host_tools() -> Vec<MpvHostToolStatus> {
    vec![
        probe_tool(&["ffmpeg"], "ffmpeg"),
        probe_tool(&["python3", "python"], "python3"),
    ]
}

// =========================================================================
// Discovery & Runtime Plan Resolution
// =========================================================================

fn detect_curated_entry(scripts_dir: &Path, spec: &CuratedPluginSpec) -> Option<PathBuf> {
    match spec.layout {
        CuratedInstallLayout::ScriptDirectory => {
            let dir = scripts_dir.join(spec.id);
            let main_lua = dir.join("main.lua");
            if main_lua.is_file() {
                return Some(dir);
            }
            let main_js = dir.join("main.js");
            if main_js.is_file() {
                return Some(dir);
            }
            None
        }
        CuratedInstallLayout::SponsorBlockFlat => {
            let entry = scripts_dir.join("sponsorblock.lua");
            let shared_py = scripts_dir
                .join("sponsorblock_shared")
                .join("sponsorblock.py");
            if entry.is_file() && shared_py.is_file() {
                Some(entry)
            } else {
                None
            }
        }
    }
}

fn is_script_file(path: &Path) -> bool {
    path.is_file()
        && path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| matches!(ext.to_ascii_lowercase().as_str(), "lua" | "js" | "mjs"))
}

fn is_script_dir(path: &Path) -> bool {
    path.is_dir() && (path.join("main.lua").is_file() || path.join("main.js").is_file())
}

pub fn build_runtime_plan_from_config(
    app_data_dir: &Path,
    cfg: &MpvPluginsConfig,
) -> MpvRuntimePluginPlan {
    let config_dir = mpv_config_dir(app_data_dir);
    let scripts_dir = mpv_scripts_dir(app_data_dir);
    let disabled: HashSet<&str> = cfg.disabled_plugins.iter().map(String::as_str).collect();
    let mut script_paths = Vec::new();
    let mut claimed_names: HashSet<String> = HashSet::new();
    claimed_names.insert("sponsorblock_shared".to_string());

    if cfg.enabled && scripts_dir.is_dir() {
        for spec in CURATED_PLUGINS {
            if let Some(entry) = detect_curated_entry(&scripts_dir, spec) {
                if let Some(fname) = entry.file_name().and_then(|n| n.to_str()) {
                    claimed_names.insert(fname.to_string());
                }
                if !disabled.contains(spec.id) {
                    script_paths.push(entry);
                }
            }
        }
        if let Ok(rd) = std::fs::read_dir(&scripts_dir) {
            let mut custom: Vec<(String, PathBuf)> = Vec::new();
            for entry in rd.flatten() {
                let path = entry.path();
                let Some(fname) = path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if fname.starts_with('.') || claimed_names.contains(fname) {
                    continue;
                }
                if is_script_file(&path) || is_script_dir(&path) {
                    let id = path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or(fname)
                        .to_string();
                    if !disabled.contains(id.as_str()) && !disabled.contains(fname) {
                        custom.push((id, path));
                    }
                }
            }
            custom.sort_by(|a, b| a.0.cmp(&b.0));
            for (_, p) in custom {
                script_paths.push(p);
            }
        }
    }

    MpvRuntimePluginPlan {
        config_dir,
        enabled: cfg.enabled,
        allow_mpv_osd: cfg.enabled && cfg.allow_mpv_osd,
        script_paths,
    }
}

pub async fn get_overview(
    db: &DbHandle,
    app_data_dir: &Path,
) -> Result<MpvPluginsOverview, DbError> {
    let cfg = get_config(db).await?;
    let (config_dir, scripts_dir, script_opts_dir) = ensure_mpv_dirs(app_data_dir)?;
    let host_tools = probe_host_tools();
    let tool_available = |tool: &str| -> bool {
        host_tools
            .iter()
            .find(|t| t.name == tool)
            .map(|t| t.available)
            .unwrap_or(false)
    };
    let disabled: HashSet<&str> = cfg.disabled_plugins.iter().map(String::as_str).collect();
    let mut plugins = Vec::new();
    let mut claimed_names: HashSet<String> = HashSet::new();
    claimed_names.insert("sponsorblock_shared".to_string());

    for spec in CURATED_PLUGINS {
        let entry = detect_curated_entry(&scripts_dir, spec);
        if let Some(ref p) = entry {
            if let Some(fname) = p.file_name().and_then(|n| n.to_str()) {
                claimed_names.insert(fname.to_string());
            }
        }
        let installed = entry.is_some();
        let opt_path = script_opts_dir.join(format!("{}.conf", spec.script_opt_name));
        plugins.push(MpvPluginInfo {
            id: spec.id.to_string(),
            name: spec.name.to_string(),
            curated: true,
            installed,
            enabled: installed && !disabled.contains(spec.id),
            description: spec.description.to_string(),
            repo: Some(spec.repo.to_string()),
            homepage_url: Some(spec.homepage_url.to_string()),
            entry_path: entry.map(|p| p.to_string_lossy().to_string()),
            script_opt_name: spec.script_opt_name.to_string(),
            has_script_opt: opt_path.is_file(),
            required_tool: spec.required_tool.map(String::from),
            required_tool_available: spec.required_tool.map(&tool_available),
            default_keybinding: Some(spec.default_keybinding.to_string()),
        });
    }

    if let Ok(rd) = std::fs::read_dir(&scripts_dir) {
        let mut custom = Vec::new();
        for entry in rd.flatten() {
            let path = entry.path();
            let Some(fname) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if fname.starts_with('.') || claimed_names.contains(fname) {
                continue;
            }
            if !is_script_file(&path) && !is_script_dir(&path) {
                continue;
            }
            let raw_id = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(fname)
                .to_string();
            let Ok(id) = validate_plugin_id(&raw_id) else {
                continue;
            };
            let opt_name = validate_script_opt_name(&id).unwrap_or_else(|_| id.clone());
            let opt_path = script_opts_dir.join(format!("{opt_name}.conf"));
            custom.push(MpvPluginInfo {
                id: id.clone(),
                name: fname.to_string(),
                curated: false,
                installed: true,
                enabled: !disabled.contains(id.as_str()) && !disabled.contains(fname),
                description: "User-installed mpv script from Kyaru's managed scripts folder."
                    .to_string(),
                repo: None,
                homepage_url: None,
                entry_path: Some(path.to_string_lossy().to_string()),
                script_opt_name: opt_name,
                has_script_opt: opt_path.is_file(),
                required_tool: None,
                required_tool_available: None,
                default_keybinding: None,
            });
        }
        custom.sort_by(|a, b| a.id.cmp(&b.id));
        plugins.extend(custom);
    }

    Ok(MpvPluginsOverview {
        config: cfg,
        mpv_config_dir: config_dir.to_string_lossy().to_string(),
        scripts_dir: scripts_dir.to_string_lossy().to_string(),
        script_opts_dir: script_opts_dir.to_string_lossy().to_string(),
        host_tools,
        plugins,
    })
}

// =========================================================================
// Curated ZIP Installation & Uninstallation
// =========================================================================

pub fn extract_curated_archive(
    app_data_dir: &Path,
    plugin_id: &str,
    zip_bytes: &[u8],
) -> Result<(), DbError> {
    let spec = find_curated(plugin_id)
        .ok_or_else(|| DbError::NotFound(format!("Unknown curated MPV plugin: '{plugin_id}'")))?;
    let (_, scripts_dir, script_opts_dir) = ensure_mpv_dirs(app_data_dir)?;

    let mut archive = zip::ZipArchive::new(Cursor::new(zip_bytes))
        .map_err(|e| DbError::Validation(format!("Invalid plugin ZIP archive: {e}")))?;
    if archive.len() > MAX_PLUGIN_ARCHIVE_ENTRIES {
        return Err(DbError::Validation(format!(
            "Plugin archive has too many entries ({})",
            archive.len()
        )));
    }

    // Prepare target directory cleanly before extraction
    match spec.layout {
        CuratedInstallLayout::ScriptDirectory => {
            let target_dir = scripts_dir.join(spec.id);
            if target_dir.exists() {
                std::fs::remove_dir_all(&target_dir).map_err(|e| {
                    DbError::Validation(format!("Failed to replace existing plugin dir: {e}"))
                })?;
            }
            std::fs::create_dir_all(&target_dir).map_err(|e| {
                DbError::Validation(format!("Failed to create plugin dir: {e}"))
            })?;
        }
        CuratedInstallLayout::SponsorBlockFlat => {
            let shared_dir = scripts_dir.join("sponsorblock_shared");
            if shared_dir.exists() {
                std::fs::remove_dir_all(&shared_dir).map_err(|e| {
                    DbError::Validation(format!("Failed to replace sponsorblock_shared: {e}"))
                })?;
            }
        }
    }

    let mut total_written: usize = 0;
    let mut extracted_default_conf: Option<String> = None;

    for idx in 0..archive.len() {
        let mut entry = archive
            .by_index(idx)
            .map_err(|e| DbError::Validation(format!("Failed reading plugin archive entry: {e}")))?;
        if entry.is_dir() || entry.is_symlink() || entry.enclosed_name().is_none() {
            continue;
        }
        let Ok(raw_name) = entry.name() else {
            continue;
        };
        let Some(clean_raw) = sanitize_zip_rel_path(&raw_name) else {
            continue;
        };
        let Some(rel) = strip_top_level_dir(&clean_raw) else {
            continue;
        };
        // Skip hidden dotfiles / git metadata
        if rel.split('/').any(|s| s.starts_with('.')) {
            continue;
        }

        let dest_rel: Option<(PathBuf, String)> = match spec.layout {
            CuratedInstallLayout::ScriptDirectory => {
                Some((scripts_dir.join(spec.id), rel.to_string()))
            }
            CuratedInstallLayout::SponsorBlockFlat => {
                if rel == "sponsorblock.lua" || rel.starts_with("sponsorblock_shared/") {
                    Some((scripts_dir.clone(), rel.to_string()))
                } else {
                    None
                }
            }
        };

        let Some((base_dir, out_rel)) = dest_rel else {
            continue;
        };

        let mut buf = Vec::new();
        let limit = (MAX_PLUGIN_FILE_BYTES + 1) as u64;
        entry
            .by_ref()
            .take(limit)
            .read_to_end(&mut buf)
            .map_err(|e| DbError::Validation(format!("Failed reading plugin file: {e}")))?;
        if buf.len() > MAX_PLUGIN_FILE_BYTES {
            return Err(DbError::Validation(
                "Plugin archive contains a file exceeding the 10 MiB safety limit".into(),
            ));
        }
        total_written = total_written.saturating_add(buf.len());
        if total_written > MAX_PLUGIN_TOTAL_EXTRACTED_BYTES {
            return Err(DbError::Validation(
                "Plugin archive exceeds 25 MiB extracted safety limit".into(),
            ));
        }

        if rel.ends_with("default_config.conf") {
            extracted_default_conf = Some(String::from_utf8_lossy(&buf).into_owned());
        }
        write_confined_file(&base_dir, &out_rel, &buf)?;
    }

    if detect_curated_entry(&scripts_dir, spec).is_none() {
        return Err(DbError::Validation(format!(
            "Archive for '{}' did not contain expected mpv script entry files",
            spec.name
        )));
    }

    // Seed script-opts/<name>.conf if the user does not already have one
    let opt_path = script_opts_dir.join(format!("{}.conf", spec.script_opt_name));
    if !opt_path.exists() {
        let initial_conf = extracted_default_conf
            .as_deref()
            .unwrap_or(spec.default_script_opt);
        let _ = std::fs::write(&opt_path, initial_conf);
    }

    Ok(())
}

pub async fn install_curated_plugin(
    db: &DbHandle,
    app_data_dir: &Path,
    plugin_id: &str,
) -> Result<MpvPluginsOverview, DbError> {
    let spec = find_curated(plugin_id)
        .ok_or_else(|| DbError::NotFound(format!("Unknown curated MPV plugin: '{plugin_id}'")))?;

    let mut last_err: Option<String> = None;
    let mut downloaded: Option<Vec<u8>> = None;
    for url in spec.archive_urls {
        match fetch_public_bytes(url, FetchMethod::Get, None, None, MAX_PLUGIN_ARCHIVE_BYTES).await {
            Ok(bytes) if !bytes.is_empty() => {
                downloaded = Some(bytes);
                break;
            }
            Ok(_) => {
                last_err = Some("Empty archive response from GitHub".into());
            }
            Err(e) => {
                last_err = Some(e.to_string());
            }
        }
    }

    let bytes = downloaded.ok_or_else(|| {
        DbError::Validation(format!(
            "Failed to download {} from GitHub: {}",
            spec.repo,
            last_err.unwrap_or_else(|| "unknown error".into())
        ))
    })?;

    extract_curated_archive(app_data_dir, spec.id, &bytes)?;
    let _ = set_plugin_enabled(db, spec.id, true).await?;
    get_overview(db, app_data_dir).await
}

pub async fn uninstall_plugin(
    db: &DbHandle,
    app_data_dir: &Path,
    plugin_id: &str,
) -> Result<MpvPluginsOverview, DbError> {
    let id = validate_plugin_id(plugin_id)?;
    let (_, scripts_dir, _) = ensure_mpv_dirs(app_data_dir)?;
    let canonical_scripts = std::fs::canonicalize(&scripts_dir)
        .map_err(|e| DbError::Validation(format!("Failed to resolve scripts dir: {e}")))?;

    if let Some(spec) = find_curated(&id) {
        match spec.layout {
            CuratedInstallLayout::ScriptDirectory => {
                let target = canonical_scripts.join(spec.id);
                if target.starts_with(&canonical_scripts) && target.is_dir() {
                    std::fs::remove_dir_all(&target).map_err(|e| {
                        DbError::Validation(format!("Failed to remove plugin directory: {e}"))
                    })?;
                }
            }
            CuratedInstallLayout::SponsorBlockFlat => {
                let lua = canonical_scripts.join("sponsorblock.lua");
                if lua.starts_with(&canonical_scripts) && lua.is_file() {
                    std::fs::remove_file(&lua).map_err(|e| {
                        DbError::Validation(format!("Failed to remove sponsorblock.lua: {e}"))
                    })?;
                }
                let shared = canonical_scripts.join("sponsorblock_shared");
                if shared.starts_with(&canonical_scripts) && shared.is_dir() {
                    std::fs::remove_dir_all(&shared).map_err(|e| {
                        DbError::Validation(format!("Failed to remove sponsorblock_shared: {e}"))
                    })?;
                }
            }
        }
    } else {
        // Custom script file or directory inside scripts/
        for candidate in [
            canonical_scripts.join(&id),
            canonical_scripts.join(format!("{id}.lua")),
            canonical_scripts.join(format!("{id}.js")),
            canonical_scripts.join(format!("{id}.mjs")),
        ] {
            if !candidate.starts_with(&canonical_scripts) {
                continue;
            }
            if candidate.is_dir() {
                std::fs::remove_dir_all(&candidate).map_err(|e| {
                    DbError::Validation(format!("Failed to remove custom plugin dir: {e}"))
                })?;
            } else if candidate.is_file() {
                std::fs::remove_file(&candidate).map_err(|e| {
                    DbError::Validation(format!("Failed to remove custom plugin file: {e}"))
                })?;
            }
        }
    }

    let dev = db.device_id().to_string();
    let id_clone = id.clone();
    let _ = db
        .write_internal(DbPriority::High, move |conn| {
            let mut cfg = load_config_sync(conn)?;
            cfg.disabled_plugins.retain(|d| d != &id_clone);
            save_config_sync(conn, &dev, &cfg)?;
            Ok(())
        })
        .await;

    get_overview(db, app_data_dir).await
}

// =========================================================================
// Script-Opts Editor (`<mpv_dir>/script-opts/<name>.conf`)
// =========================================================================

pub fn read_script_opt(app_data_dir: &Path, name: &str) -> Result<MpvScriptOptFile, DbError> {
    let clean_name = validate_script_opt_name(name)?;
    let (_, _, opts_dir) = ensure_mpv_dirs(app_data_dir)?;
    let canonical_opts = std::fs::canonicalize(&opts_dir)
        .map_err(|e| DbError::Validation(format!("Failed to resolve script-opts dir: {e}")))?;
    let target = canonical_opts.join(format!("{clean_name}.conf"));
    if !target.starts_with(&canonical_opts) {
        return Err(DbError::Validation("Invalid script-opt path".into()));
    }
    if target.is_file() {
        let content = std::fs::read_to_string(&target)
            .map_err(|e| DbError::Validation(format!("Failed to read script-opt file: {e}")))?;
        Ok(MpvScriptOptFile {
            name: clean_name,
            path: target.to_string_lossy().to_string(),
            exists: true,
            content,
        })
    } else {
        let default_content = find_curated(&clean_name)
            .map(|s| s.default_script_opt.to_string())
            .unwrap_or_default();
        Ok(MpvScriptOptFile {
            name: clean_name,
            path: target.to_string_lossy().to_string(),
            exists: false,
            content: default_content,
        })
    }
}

pub fn save_script_opt(
    app_data_dir: &Path,
    input: SaveMpvScriptOptInput,
) -> Result<MpvScriptOptFile, DbError> {
    let clean_name = validate_script_opt_name(&input.name)?;
    if input.content.len() > MAX_SCRIPT_OPT_BYTES {
        return Err(DbError::Validation(
            "Script options file exceeds 64 KiB limit".into(),
        ));
    }
    if input.content.contains('\0') {
        return Err(DbError::Validation(
            "Script options cannot contain NUL bytes".into(),
        ));
    }
    let (_, _, opts_dir) = ensure_mpv_dirs(app_data_dir)?;
    let canonical_opts = std::fs::canonicalize(&opts_dir)
        .map_err(|e| DbError::Validation(format!("Failed to resolve script-opts dir: {e}")))?;
    let target = canonical_opts.join(format!("{clean_name}.conf"));
    if !target.starts_with(&canonical_opts) {
        return Err(DbError::Validation("Invalid script-opt path".into()));
    }
    std::fs::write(&target, &input.content)
        .map_err(|e| DbError::Validation(format!("Failed to save script-opt file: {e}")))?;
    Ok(MpvScriptOptFile {
        name: clean_name,
        path: target.to_string_lossy().to_string(),
        exists: true,
        content: input.content,
    })
}

/// Extracts a canonical 11-char YouTube video ID from a URL or `[VIDEO_ID]` string
/// so Kyaru can pass `Referer:https://www.youtube.com/watch?v=<id>` to `libmpv`
/// (which `po5/mpv_sponsorblock` automatically parses from `http-header-fields`).
pub fn extract_youtube_video_id(input: &str) -> Option<String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(parsed) = url::Url::parse(trimmed) {
        let host = parsed.host_str()?.to_ascii_lowercase();
        let is_yt = host == "youtu.be"
            || host == "youtube.com"
            || host.ends_with(".youtube.com")
            || host == "youtube-nocookie.com"
            || host.ends_with(".youtube-nocookie.com");
        if is_yt {
            if host == "youtu.be" {
                let seg = parsed.path_segments()?.next()?;
                return sanitize_yt_id(seg);
            }
            for (k, v) in parsed.query_pairs() {
                if k == "v" {
                    if let Some(id) = sanitize_yt_id(&v) {
                        return Some(id);
                    }
                }
            }
            let segs: Vec<&str> = parsed.path_segments()?.collect();
            if segs.len() >= 2 && matches!(segs[0], "embed" | "shorts" | "v" | "live") {
                return sanitize_yt_id(segs[1]);
            }
        }
    }
    None
}

fn sanitize_yt_id(candidate: &str) -> Option<String> {
    let clean = candidate.trim();
    if clean.len() == 11
        && clean
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        Some(clean.to_string())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync::snapshot::WHITELISTED_SYNC_SETTINGS;
    use std::io::Write;
    use tempfile::tempdir;
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    fn make_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut zw = ZipWriter::new(&mut cursor);
            let opts = SimpleFileOptions::default();
            for (name, data) in entries {
                zw.start_file(*name, opts).unwrap();
                zw.write_all(data).unwrap();
            }
            zw.finish().unwrap();
        }
        cursor.into_inner()
    }

    #[test]
    fn mpv_plugins_setting_key_is_never_synced() {
        assert!(!WHITELISTED_SYNC_SETTINGS.contains(&MPV_PLUGINS_CONFIG_SETTING_KEY));
    }

    #[test]
    fn validates_plugin_ids_and_script_opt_names() {
        assert!(validate_plugin_id("videoclip").is_ok());
        assert!(validate_plugin_id("sponsorblock").is_ok());
        assert!(validate_plugin_id("../evil").is_err());
        assert!(validate_plugin_id("foo/bar").is_err());

        assert_eq!(validate_script_opt_name("videoclip.conf").unwrap(), "videoclip");
        assert!(validate_script_opt_name("../etc/passwd").is_err());
        assert!(validate_script_opt_name("a/b").is_err());
    }

    #[test]
    fn extracts_videoclip_directory_layout_and_seeds_script_opt() {
        let dir = tempdir().unwrap();
        let zip_bytes = make_zip(&[
            ("videoclip-master/main.lua", b"local mp = require('mp')\n"),
            (
                "videoclip-master/config/default_config.conf",
                b"video_height=720\nuse_ffmpeg=yes\n",
            ),
            ("videoclip-master/../../escape.lua", b"evil"),
        ]);
        extract_curated_archive(dir.path(), "videoclip", &zip_bytes).unwrap();
        assert!(dir.path().join("mpv/scripts/videoclip/main.lua").is_file());
        let conf = read_script_opt(dir.path(), "videoclip").unwrap();
        assert!(conf.exists);
        assert!(conf.content.contains("video_height=720"));
        assert!(!dir.path().join("escape.lua").exists());
    }

    #[test]
    fn extracts_sponsorblock_flat_layout_and_resolves_runtime_plan() {
        let dir = tempdir().unwrap();
        let zip_bytes = make_zip(&[
            ("mpv_sponsorblock-master/sponsorblock.lua", b"-- sponsorblock\n"),
            ("mpv_sponsorblock-master/sponsorblock_shared/main.lua", b""),
            (
                "mpv_sponsorblock-master/sponsorblock_shared/sponsorblock.py",
                b"print('ok')\n",
            ),
            ("mpv_sponsorblock-master/README.md", b"# ignored"),
        ]);
        extract_curated_archive(dir.path(), "sponsorblock", &zip_bytes).unwrap();
        assert!(dir.path().join("mpv/scripts/sponsorblock.lua").is_file());
        assert!(dir
            .path()
            .join("mpv/scripts/sponsorblock_shared/sponsorblock.py")
            .is_file());
        assert!(!dir.path().join("mpv/scripts/README.md").exists());

        let plan = build_runtime_plan_from_config(
            dir.path(),
            &MpvPluginsConfig {
                enabled: true,
                allow_mpv_osd: true,
                forward_unbound_keys: true,
                disabled_plugins: vec![],
            },
        );
        assert_eq!(plan.script_paths.len(), 1);
        assert!(plan.script_paths[0].ends_with("sponsorblock.lua"));
        assert!(plan.allow_mpv_osd);
    }

    #[test]
    fn extracts_youtube_ids_from_standard_urls() {
        assert_eq!(
            extract_youtube_video_id("https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=12"),
            Some("dQw4w9WgXcQ".to_string())
        );
        assert_eq!(
            extract_youtube_video_id("https://youtu.be/abcDEF123_-"),
            Some("abcDEF123_-".to_string())
        );
        assert_eq!(extract_youtube_video_id("https://example.com/watch?v=dQw4w9WgXcQ"), None);
    }
}
