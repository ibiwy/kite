use base64::engine::general_purpose::{STANDARD, URL_SAFE, URL_SAFE_NO_PAD};
use base64::Engine;
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Emitter, Manager};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::Mutex;
use url::Url;
use uuid::Uuid;

const APP_DIR_NAME: &str = "kite";
const LEGACY_APP_DIR_NAME: &str = "throne-md3";
const STORE_FILE_NAME: &str = "subscriptions.json";
const ROUTES_FILE_NAME: &str = "routes.json";
const SETTINGS_FILE_NAME: &str = "settings.json";
const THEME_FILE_NAME: &str = "theme.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Server {
    pub id: String,
    pub name: String,
    pub uri: String,
    pub protocol: String,
    pub address: String,
    pub port: u16,
    pub host: Option<String>,
    pub region: String,
    pub flag: String,
    pub subscription_id: Option<String>,
    pub subscription_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Subscription {
    pub id: String,
    pub name: String,
    pub url: String,
    pub created_at: i64,
    pub updated_at: i64,
    pub server_count: usize,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct Store {
    subscriptions: Vec<Subscription>,
    servers: Vec<Server>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StoreSnapshot {
    pub subscriptions: Vec<Subscription>,
    pub servers: Vec<Server>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingMode {
    AllProxy,
    BypassRu,
    OnlyListProxy,
}

impl Default for RoutingMode {
    fn default() -> Self {
        RoutingMode::BypassRu
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RouteSettings {
    pub mode: RoutingMode,
    pub bypass_private: bool,
    pub block_quic: bool,
    pub direct_rules: Vec<String>,
    pub proxy_rules: Vec<String>,
    pub block_rules: Vec<String>,
}

impl Default for RouteSettings {
    fn default() -> Self {
        Self {
            mode: RoutingMode::BypassRu,
            bypass_private: true,
            block_quic: false,
            direct_rules: Vec::new(),
            proxy_rules: Vec::new(),
            block_rules: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ThemeModeSetting {
    Dark,
    Light,
    System,
}

impl Default for ThemeModeSetting {
    fn default() -> Self { Self::Dark }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ThemeSourceSetting {
    Auto,
    Manual,
}

impl Default for ThemeSourceSetting {
    fn default() -> Self { Self::Auto }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TunStackSetting {
    Gvisor,
    Mixed,
    System,
}

impl Default for TunStackSetting {
    fn default() -> Self { Self::Gvisor }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub theme_source: ThemeSourceSetting,
    pub seed_color: String,
    pub theme_mode: ThemeModeSetting,
    pub mixed_port: u16,
    pub tun_stack: TunStackSetting,
    pub auto_connect: bool,
    #[serde(default = "default_auto_update_subscriptions")]
    pub auto_update_subscriptions: bool,
    #[serde(default)]
    pub last_server_id: Option<String>,
    #[serde(default)]
    pub last_mode: Option<String>,
}

fn default_auto_update_subscriptions() -> bool { true }

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme_source: ThemeSourceSetting::Auto,
            seed_color: "#A8C7FA".to_string(),
            theme_mode: ThemeModeSetting::Dark,
            mixed_port: 2080,
            tun_stack: TunStackSetting::Gvisor,
            auto_connect: false,
            auto_update_subscriptions: true,
            last_server_id: None,
            last_mode: None,
        }
    }
}

fn now_ts() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn migrate_legacy_config_if_needed(base: &PathBuf) -> Result<(), String> {
    let legacy = dirs::config_dir().map(|p| p.join(LEGACY_APP_DIR_NAME));
    let Some(legacy) = legacy else { return Ok(()); };
    if !legacy.exists() || !legacy.is_dir() {
        return Ok(());
    }

    for name in [STORE_FILE_NAME, ROUTES_FILE_NAME] {
        let target = base.join(name);
        let source = legacy.join(name);
        if !target.exists() && source.exists() {
            fs::copy(&source, &target)
                .map_err(|e| format!("Не удалось перенести {} из старой конфигурации: {e}", name))?;
        }
    }
    Ok(())
}

fn app_config_base(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    let base = dirs::config_dir()
        .map(|p| p.join(APP_DIR_NAME))
        .or_else(|| app.path().app_config_dir().ok())
        .ok_or_else(|| "Не удалось определить директорию конфигурации".to_string())?;

    let existed = base.exists();
    fs::create_dir_all(&base).map_err(|e| format!("Не удалось создать директорию конфигурации: {e}"))?;

    // One-time migration from ~/.config/throne-md3 -> ~/.config/kite when kite config is new.
    if !existed {
        migrate_legacy_config_if_needed(&base)?;
    } else {
        // Also migrate missing files if directory exists but files were not copied yet.
        let has_store = base.join(STORE_FILE_NAME).exists();
        let has_routes = base.join(ROUTES_FILE_NAME).exists();
        if !has_store || !has_routes {
            migrate_legacy_config_if_needed(&base)?;
        }
    }

    Ok(base)
}

fn store_path(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    Ok(app_config_base(app)?.join(STORE_FILE_NAME))
}

fn routes_path(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    Ok(app_config_base(app)?.join(ROUTES_FILE_NAME))
}

fn settings_path(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    Ok(app_config_base(app)?.join(SETTINGS_FILE_NAME))
}

fn theme_path(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    Ok(app_config_base(app)?.join(THEME_FILE_NAME))
}

fn load_settings(app: &tauri::AppHandle) -> Result<AppSettings, String> {
    let path = settings_path(app)?;
    if !path.exists() {
        return Ok(AppSettings::default());
    }
    let data = fs::read_to_string(&path).map_err(|e| format!("Не удалось прочитать настройки: {e}"))?;
    if data.trim().is_empty() {
        return Ok(AppSettings::default());
    }
    serde_json::from_str(&data).map_err(|e| format!("Не удалось разобрать настройки: {e}"))
}

fn save_settings_file(app: &tauri::AppHandle, settings: &AppSettings) -> Result<(), String> {
    let path = settings_path(app)?;
    let data = serde_json::to_string_pretty(settings).map_err(|e| format!("Не удалось сериализовать настройки: {e}"))?;
    fs::write(path, data).map_err(|e| format!("Не удалось сохранить настройки: {e}"))
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PalettePayload {
    pub seed_color: Option<String>,
    pub dark: Option<HashMap<String, String>>,
    pub light: Option<HashMap<String, String>>,
    pub source: Option<String>,
}

#[derive(Debug, Clone, Default)]
struct NoctaliaThemeConfig {
    source: Option<String>,
    community_palette: Option<String>,
    builtin: Option<String>,
    mode: Option<String>,
}

fn strip_toml_comment(line: &str) -> &str {
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        match ch {
            '\\' if in_double && !escaped => {
                escaped = true;
                continue;
            }
            '"' if !in_single && !escaped => in_double = !in_double,
            '\'' if !in_double && !escaped => in_single = !in_single,
            '#' if !in_double && !in_single => return &line[..idx],
            _ => {}
        }
        escaped = false;
    }
    line
}

fn parse_toml_scalar(value: &str) -> String {
    let value = value.trim().trim_end_matches(',').trim();
    if value.len() >= 2 {
        let bytes = value.as_bytes();
        if (bytes[0] == b'"' && bytes[value.len() - 1] == b'"')
            || (bytes[0] == b'\'' && bytes[value.len() - 1] == b'\'')
        {
            return value[1..value.len() - 1].to_string();
        }
    }
    value.to_string()
}

fn parse_noctalia_theme_config_data(data: &str) -> NoctaliaThemeConfig {
    let mut config = NoctaliaThemeConfig::default();
    let mut in_theme_section = false;

    for raw_line in data.lines() {
        let line = strip_toml_comment(raw_line).trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') {
            in_theme_section = line == "[theme]";
            continue;
        }
        if !in_theme_section {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = parse_toml_scalar(value);
        match key {
            "source" => config.source = Some(value),
            "community_palette" => config.community_palette = Some(value),
            "builtin" => config.builtin = Some(value),
            "mode" => config.mode = Some(value),
            _ => {}
        }
    }

    config
}

fn read_noctalia_theme_config() -> Option<NoctaliaThemeConfig> {
    let home = dirs::home_dir()?;
    let mut candidates = vec![home.join(".local/state/noctalia/settings.toml")];
    if let Some(config_dir) = dirs::config_dir() {
        candidates.push(config_dir.join("noctalia/config.toml"));
    }

    for path in candidates {
        let Ok(data) = fs::read_to_string(&path) else {
            continue;
        };
        let config = parse_noctalia_theme_config_data(&data);
        if config.source.is_some() || config.community_palette.is_some() || config.mode.is_some() {
            return Some(config);
        }
    }

    None
}

fn compact_home_path(path: &Path) -> String {
    if let Some(home) = dirs::home_dir() {
        if let Ok(stripped) = path.strip_prefix(&home) {
            return format!("~/{}", stripped.display());
        }
    }
    path.to_string_lossy().to_string()
}

fn noctalia_source_label(kind: &str, path: &Path) -> String {
    format!("Noctalia ({}) · {}", kind, compact_home_path(path))
}

fn normalize_hex_color(input: &str) -> Option<String> {
    let s = input.trim().trim_matches('"').trim_matches('\'');
    let hex = s.strip_prefix('#').unwrap_or(s);
    if hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return Some(format!("#{}", hex.to_uppercase()));
    }
    if hex.len() == 8 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
        // Accept AARRGGBB or RRGGBBAA; prefer RRGGBBAA-like from some tools? 
        // Common in matugen/noctalia: #RRGGBB or #AARRGGBB. We'll treat as AARRGGBB if came from that form.
        return Some(format!("#{}", hex[2..].to_uppercase()));
    }
    None
}

fn extract_hex_from_text(text: &str) -> Option<String> {
    // find #RRGGBB
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'#' {
            let rest: String = text[i+1..].chars().take(8).collect();
            if rest.len() >= 6 && rest.chars().take(6).all(|c| c.is_ascii_hexdigit()) {
                if rest.len() >= 8 && rest.chars().take(8).all(|c| c.is_ascii_hexdigit()) {
                    // could be RRGGBBAA or AARRGGBB; heuristically assume RRGGBBAA
                    let candidate = format!("#{}", &rest[0..6]);
                    return Some(candidate.to_uppercase());
                }
                return Some(format!("#{}", &rest[0..6].to_uppercase()));
            }
        }
        i += 1;
    }
    None
}

fn map_role_name(key: &str) -> Option<String> {
    let k = key.trim().to_lowercase().replace(['-', '.', ' '], "_");
    let k = k.trim_start_matches("md_sys_color_").trim_start_matches("md_").trim_start_matches("color_").to_string();
    let mapped = match k.as_str() {
        "primary" => "primary",
        "on_primary" => "on-primary",
        "primary_container" => "primary-container",
        "on_primary_container" => "on-primary-container",
        "secondary" => "secondary",
        "on_secondary" => "on-secondary",
        "secondary_container" => "secondary-container",
        "on_secondary_container" => "on-secondary-container",
        "tertiary" => "tertiary",
        "on_tertiary" => "on-tertiary",
        "tertiary_container" => "tertiary-container",
        "on_tertiary_container" => "on-tertiary-container",
        "error" => "error",
        "on_error" => "on-error",
        "error_container" => "error-container",
        "on_error_container" => "on-error-container",
        "surface" => "surface",
        "surface_dim" => "surface-dim",
        "surface_bright" => "surface-bright",
        "surface_container_lowest" => "surface-container-lowest",
        "surface_container_low" => "surface-container-low",
        "surface_container" => "surface-container",
        "surface_container_high" => "surface-container-high",
        "surface_container_highest" => "surface-container-highest",
        "on_surface" => "on-surface",
        "on_surface_variant" => "on-surface-variant",
        "outline" => "outline",
        "outline_variant" => "outline-variant",
        "background" => "surface",
        "on_background" => "on-surface",
        _ => return None,
    };
    Some(mapped.to_string())
}

fn parse_scheme_value(val: &serde_json::Value) -> Option<String> {
    match val {
        serde_json::Value::String(s) => normalize_hex_color(s).or_else(|| extract_hex_from_text(s)),
        serde_json::Value::Object(map) => {
            // Common formats: {"default":{"hex":"#..."}} or {"hex":"#..."} or {"color":"#..."}
            for key in ["hex", "color", "value", "default"] {
                if let Some(v) = map.get(key) {
                    if let Some(hex) = parse_scheme_value(v) {
                        return Some(hex);
                    }
                }
            }
            // matugen-like nested: {"dark":"#..","light":"#.."} not a single color
            None
        }
        _ => None,
    }
}

fn extract_roles_from_map(map: &serde_json::Map<String, serde_json::Value>) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for (k, v) in map {
        if let Some(role) = map_role_name(k) {
            if let Some(hex) = parse_scheme_value(v) {
                out.insert(role, hex);
            }
        }
    }
    out
}

fn parse_kite_theme_json_value(v: &serde_json::Value) -> Option<PalettePayload> {
    let obj = v.as_object()?;
    let mut payload = PalettePayload::default();

    if let Some(seed) = obj.get("seedColor").or_else(|| obj.get("seed_color")).or_else(|| obj.get("seed")) {
        payload.seed_color = parse_scheme_value(seed);
    }

    // Format: { "dark": { "primary": "#..." }, "light": { ... } }
    if let Some(dark) = obj.get("dark").and_then(|x| x.as_object()) {
        let roles = extract_roles_from_map(dark);
        if !roles.is_empty() { payload.dark = Some(roles); }
    }
    if let Some(light) = obj.get("light").and_then(|x| x.as_object()) {
        let roles = extract_roles_from_map(light);
        if !roles.is_empty() { payload.light = Some(roles); }
    }

    // Format: { "colors": { "primary": { "default": {"hex": "#.."} , "dark":... } } } (Noctalia-like)
    if payload.dark.is_none() && payload.light.is_none() {
        if let Some(colors) = obj.get("colors").and_then(|x| x.as_object()) {
            let mut dark: HashMap<String, String> = HashMap::new();
            let mut light: HashMap<String, String> = HashMap::new();
            for (k, v) in colors {
                let Some(role) = map_role_name(k) else { continue; };
                if let Some(m) = v.as_object() {
                    // try dark/light/default
                    if let Some(d) = m.get("dark").and_then(parse_scheme_value) { dark.insert(role.clone(), d); }
                    if let Some(l) = m.get("light").and_then(parse_scheme_value) { light.insert(role.clone(), l); }
                    if let Some(def) = m.get("default").and_then(parse_scheme_value) {
                        dark.entry(role.clone()).or_insert(def.clone());
                        light.entry(role.clone()).or_insert(def);
                    }
                    if dark.get(&role).is_none() && light.get(&role).is_none() {
                        if let Some(hex) = parse_scheme_value(v) {
                            dark.insert(role.clone(), hex.clone());
                            light.insert(role, hex);
                        }
                    }
                } else if let Some(hex) = parse_scheme_value(v) {
                    dark.insert(role.clone(), hex.clone());
                    light.insert(role, hex);
                }
            }
            if !dark.is_empty() { payload.dark = Some(dark); }
            if !light.is_empty() { payload.light = Some(light); }
        }
    }

    // Format: flat role map { "primary": "#...", ... }
    if payload.dark.is_none() && payload.light.is_none() {
        let roles = extract_roles_from_map(obj);
        if !roles.is_empty() {
            // treat as single scheme for both; frontend will pick by mode
            payload.dark = Some(roles.clone());
            payload.light = Some(roles);
        }
    }

    if payload.seed_color.is_none() && payload.dark.is_none() && payload.light.is_none() {
        return None;
    }
    Some(payload)
}

fn parse_palette_from_file(path: &PathBuf) -> Option<PalettePayload> {
    let data = fs::read_to_string(path).ok()?;
    let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("").to_lowercase();

    if ext == "json" {
        let v: serde_json::Value = serde_json::from_str(&data).ok()?;
        // pywal colors.json
        if path.file_name().and_then(|s| s.to_str()) == Some("colors.json") {
            if let Some(special) = v.get("special").and_then(|x| x.as_object()) {
                let mut p = PalettePayload::default();
                if let Some(bg) = special.get("background").and_then(parse_scheme_value) {
                    p.seed_color = Some(bg.clone());
                }
                if let Some(accent) = v.get("colors").and_then(|c| c.get("color4")).and_then(parse_scheme_value)
                    .or_else(|| v.get("colors").and_then(|c| c.get("color5")).and_then(parse_scheme_value)) {
                    p.seed_color = Some(accent);
                }
                if p.seed_color.is_some() {
                    p.source = Some(path.to_string_lossy().to_string());
                    return Some(p);
                }
            }
        }
        if let Some(mut p) = parse_kite_theme_json_value(&v) {
            // special case: noctalia json may have primary as seed
            if p.seed_color.is_none() {
                p.seed_color = p.dark.as_ref().and_then(|m| m.get("primary")).cloned()
                    .or_else(|| p.light.as_ref().and_then(|m| m.get("primary")).cloned());
            }
            p.source = Some(path.to_string_lossy().to_string());
            return Some(p);
        }
        // try to find any hex color as seed
        if let Some(hex) = extract_hex_from_text(&data) {
            return Some(PalettePayload { seed_color: Some(hex), dark: None, light: None, source: Some(path.to_string_lossy().to_string()) });
        }
        return None;
    }

    if ext == "toml" {
        // cheap parse: look for seed/accent/primary = "#xxxxxx"
        for key in ["primary", "accent", "seed", "color"] {
            for line in data.lines() {
                let l = line.trim().to_lowercase();
                if l.starts_with(key) && l.contains('=') {
                    if let Some(hex) = extract_hex_from_text(line) {
                        return Some(PalettePayload { seed_color: Some(hex), dark: None, light: None, source: Some(path.to_string_lossy().to_string()) });
                    }
                }
            }
        }
        if let Some(hex) = extract_hex_from_text(&data) {
            return Some(PalettePayload { seed_color: Some(hex), dark: None, light: None, source: Some(path.to_string_lossy().to_string()) });
        }
        return None;
    }

    if ext == "css" || ext == "conf" || ext == "txt" {
        // GTK css: @define-color accent_bg_color #xxxxxx;
        for key in ["accent_bg_color", "accent_color", "theme_selected_bg_color", "primary"] {
            for line in data.lines() {
                let l = line.to_lowercase();
                if l.contains(key) {
                    if let Some(hex) = extract_hex_from_text(line) {
                        return Some(PalettePayload { seed_color: Some(hex), dark: None, light: None, source: Some(path.to_string_lossy().to_string()) });
                    }
                }
            }
        }
    }

    None
}

fn resolve_community_palette_path(name: &str) -> Option<PathBuf> {
    let home = dirs::home_dir()?;
    let dir = home.join(".local/state/noctalia/community-palettes");
    if !dir.is_dir() {
        return None;
    }

    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    let raw = Path::new(name);

    let mut candidates = Vec::new();
    if raw.extension().is_some() {
        candidates.push(dir.join(raw.file_name()?));
    } else {
        candidates.push(dir.join(format!("{name}.json")));
        candidates.push(dir.join(format!("{name}.toml")));
        candidates.push(dir.join(name));
    }
    for candidate in candidates {
        if candidate.is_file() {
            return Some(candidate);
        }
    }

    let target = raw
        .file_stem()
        .map(|s| s.to_string_lossy())
        .unwrap_or_else(|| raw.to_string_lossy())
        .to_lowercase();
    fs::read_dir(&dir).ok()?.flatten().find_map(|entry| {
        let path = entry.path();
        if !path.is_file() {
            return None;
        }
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
        if ext != "json" && ext != "toml" {
            return None;
        }
        let stem = path.file_stem()?.to_string_lossy().to_lowercase();
        (stem == target).then_some(path)
    })
}

fn load_community_palette(name: &str) -> Option<PalettePayload> {
    let path = resolve_community_palette_path(name)?;
    let mut payload = parse_palette_from_file(&path)?;

    if payload.seed_color.is_none() {
        payload.seed_color = payload
            .dark
            .as_ref()
            .and_then(|m| m.get("primary"))
            .cloned()
            .or_else(|| payload.light.as_ref().and_then(|m| m.get("primary")).cloned());
    }
    if payload.seed_color.is_none() && payload.dark.is_none() && payload.light.is_none() {
        return None;
    }

    let label = path.file_stem().and_then(|s| s.to_str()).unwrap_or(name);
    payload.source = Some(noctalia_source_label(label, &path));
    Some(payload)
}

fn normalize_css_name(name: &str) -> String {
    name.trim()
        .trim_start_matches('-')
        .replace('_', "-")
        .to_lowercase()
}

fn raw_palette_color(raw: &HashMap<String, String>, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|key| raw.get(*key).cloned())
}

fn insert_palette_role(roles: &mut HashMap<String, String>, role: &str, color: Option<String>) {
    if let Some(hex) = color {
        roles.entry(role.to_string()).or_insert(hex);
    }
}

fn gtk_roles_from_css(data: &str) -> HashMap<String, String> {
    let mut raw: HashMap<String, String> = HashMap::new();

    for raw_line in data.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with("/*") || line.starts_with('*') {
            continue;
        }

        if let Some(rest) = line.strip_prefix("@define-color") {
            let rest = rest.trim();
            let mut parts = rest.splitn(2, char::is_whitespace);
            let Some(name) = parts.next() else {
                continue;
            };
            let Some(value) = parts.next() else {
                continue;
            };
            if let Some(hex) = extract_hex_from_text(value.trim().trim_end_matches(';')) {
                raw.insert(normalize_css_name(name), hex);
            }
            continue;
        }

        if let Some(rest) = line.strip_prefix("--") {
            let Some((name, value)) = rest.split_once(':') else {
                continue;
            };
            if let Some(hex) = extract_hex_from_text(value.trim().trim_end_matches(';')) {
                raw.insert(normalize_css_name(name), hex);
            }
        }
    }

    let mut roles = HashMap::new();
    insert_palette_role(
        &mut roles,
        "primary",
        raw_palette_color(&raw, &["accent-bg-color", "accent-color", "theme-selected-bg-color"]),
    );
    insert_palette_role(
        &mut roles,
        "on-primary",
        raw_palette_color(&raw, &["accent-fg-color", "theme-selected-fg-color"]),
    );
    insert_palette_role(
        &mut roles,
        "surface",
        raw_palette_color(&raw, &["window-bg-color", "view-bg-color"]),
    );
    insert_palette_role(
        &mut roles,
        "on-surface",
        raw_palette_color(&raw, &["window-fg-color", "view-fg-color"]),
    );
    insert_palette_role(
        &mut roles,
        "surface-container",
        raw_palette_color(&raw, &["card-bg-color", "sidebar-bg-color"]),
    );
    insert_palette_role(
        &mut roles,
        "surface-container-low",
        raw_palette_color(&raw, &["headerbar-bg-color", "sidebar-bg-color"]),
    );
    insert_palette_role(
        &mut roles,
        "surface-container-high",
        raw_palette_color(&raw, &["popover-bg-color", "overview-bg-color", "card-bg-color"]),
    );
    insert_palette_role(
        &mut roles,
        "surface-container-highest",
        raw_palette_color(&raw, &["popover-bg-color", "overview-bg-color"]),
    );
    insert_palette_role(
        &mut roles,
        "surface-container-lowest",
        raw_palette_color(&raw, &["view-bg-color", "window-bg-color"]),
    );
    insert_palette_role(
        &mut roles,
        "on-surface-variant",
        raw_palette_color(&raw, &["card-fg-color", "popover-fg-color", "window-fg-color"]),
    );
    insert_palette_role(
        &mut roles,
        "error",
        raw_palette_color(&raw, &["error-bg-color", "destructive-bg-color"]),
    );
    insert_palette_role(
        &mut roles,
        "on-error",
        raw_palette_color(&raw, &["error-fg-color", "destructive-fg-color"]),
    );
    insert_palette_role(
        &mut roles,
        "error-container",
        raw_palette_color(&raw, &["error-bg-color", "destructive-bg-color"]),
    );
    insert_palette_role(
        &mut roles,
        "on-error-container",
        raw_palette_color(&raw, &["error-fg-color", "destructive-fg-color"]),
    );
    insert_palette_role(
        &mut roles,
        "success",
        raw_palette_color(&raw, &["success-color", "success-bg-color"]),
    );
    insert_palette_role(
        &mut roles,
        "on-success",
        raw_palette_color(&raw, &["success-fg-color"]),
    );
    insert_palette_role(
        &mut roles,
        "success-container",
        raw_palette_color(&raw, &["success-bg-color"]),
    );
    insert_palette_role(
        &mut roles,
        "on-success-container",
        raw_palette_color(&raw, &["success-fg-color"]),
    );

    roles
}

fn import_target(line: &str) -> Option<String> {
    let rest = line.strip_prefix("@import")?.trim();
    if let Some(start) = rest.find("url(") {
        let after = rest[start + 4..].trim_start();
        let quote = after.chars().next()?;
        let target = if quote == '"' || quote == '\'' {
            after[1..].split(quote).next()?
        } else {
            after.split(')').next()?
        };
        return Some(target.trim().to_string());
    }
    Some(
        rest.trim_start_matches(['"', '\''])
            .split(['"', '\'', ';', ' '])
            .next()?
            .trim()
            .to_string(),
    )
}

fn collect_gtk_css_files(
    path: &Path,
    depth: usize,
    visited: &mut HashSet<PathBuf>,
    files: &mut Vec<PathBuf>,
) {
    if depth > 3 {
        return;
    }
    let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if !visited.insert(canonical) {
        return;
    }
    let Ok(data) = fs::read_to_string(path) else {
        return;
    };

    files.push(path.to_path_buf());

    for raw_line in data.lines() {
        let line = raw_line.trim();
        let Some(target) = import_target(line) else {
            continue;
        };
        if target.is_empty()
            || target.starts_with("http://")
            || target.starts_with("https://")
            || target.starts_with("data:")
        {
            continue;
        }
        let imported = path.parent().unwrap_or(Path::new("")).join(target);
        if imported.is_file() {
            collect_gtk_css_files(&imported, depth + 1, visited, files);
        }
    }
}

fn is_light_hex(hex: &str) -> bool {
    let raw = hex.trim().trim_start_matches('#');
    if raw.len() < 6 {
        return false;
    }
    let channel = |slice: &str| u8::from_str_radix(slice, 16).unwrap_or(0) as f32 / 255.0;
    let r = channel(&raw[0..2]);
    let g = channel(&raw[2..4]);
    let b = channel(&raw[4..6]);
    (0.2126 * r + 0.7152 * g + 0.0722 * b) > 0.5
}

fn palette_is_dark(roles: &HashMap<String, String>, mode: Option<&str>) -> bool {
    match mode.map(|m| m.to_ascii_lowercase()).as_deref() {
        Some("light") => false,
        Some("dark") => true,
        _ => {
            let base = roles
                .get("surface")
                .or_else(|| roles.get("primary"))
                .map(String::as_str)
                .unwrap_or("#000000");
            !is_light_hex(base)
        }
    }
}

fn load_gtk_file_palette(path: &Path, kind: &str, mode: Option<&str>) -> Option<PalettePayload> {
    if !path.is_file() {
        return None;
    }

    let mut visited = HashSet::new();
    let mut files = Vec::new();
    collect_gtk_css_files(path, 0, &mut visited, &mut files);
    if files.is_empty() {
        return None;
    }

    let mut roles: HashMap<String, String> = HashMap::new();
    let mut accent_path: Option<PathBuf> = None;

    for file in files {
        let Ok(data) = fs::read_to_string(&file) else {
            continue;
        };
        let file_roles = gtk_roles_from_css(&data);
        if accent_path.is_none() && file_roles.contains_key("primary") {
            accent_path = Some(file.clone());
        }
        for (role, hex) in file_roles {
            roles.entry(role).or_insert(hex);
        }
    }

    let seed = roles
        .get("primary")
        .cloned()
        .or_else(|| roles.get("surface").cloned())?;
    let dark = palette_is_dark(&roles, mode);
    let source_path = accent_path.unwrap_or_else(|| path.to_path_buf());
    let mut payload = PalettePayload {
        seed_color: Some(seed),
        dark: None,
        light: None,
        source: Some(noctalia_source_label(kind, &source_path)),
    };
    if dark {
        payload.dark = Some(roles);
    } else {
        payload.light = Some(roles);
    }
    Some(payload)
}

fn kitty_roles_from_raw(raw: &HashMap<String, String>) -> HashMap<String, String> {
    let mut roles = HashMap::new();
    let color = |index: usize| raw.get(&format!("color{index}")).cloned();

    insert_palette_role(
        &mut roles,
        "primary",
        raw_palette_color(raw, &["color4", "selection-background", "cursor"]),
    );
    insert_palette_role(
        &mut roles,
        "on-primary",
        raw_palette_color(raw, &["background", "cursor-text-color"]),
    );
    insert_palette_role(
        &mut roles,
        "surface",
        raw_palette_color(raw, &["background", "color0"]),
    );
    insert_palette_role(
        &mut roles,
        "on-surface",
        raw_palette_color(raw, &["foreground", "cursor", "color7"]),
    );
    insert_palette_role(
        &mut roles,
        "surface-container",
        raw_palette_color(raw, &["selection-background", "color0"]),
    );
    insert_palette_role(
        &mut roles,
        "surface-container-low",
        color(0).or_else(|| raw.get("background").cloned()),
    );
    insert_palette_role(
        &mut roles,
        "surface-container-high",
        color(8).or_else(|| raw.get("selection-background").cloned()),
    );
    insert_palette_role(&mut roles, "surface-container-highest", color(8));
    insert_palette_role(
        &mut roles,
        "surface-container-lowest",
        raw.get("background").cloned(),
    );
    insert_palette_role(
        &mut roles,
        "on-surface-variant",
        raw_palette_color(raw, &["color7", "foreground"]),
    );
    insert_palette_role(
        &mut roles,
        "outline",
        raw_palette_color(raw, &["color8", "color7"]),
    );
    insert_palette_role(
        &mut roles,
        "outline-variant",
        raw_palette_color(raw, &["color8", "color0"]),
    );
    insert_palette_role(&mut roles, "secondary", color(5).or_else(|| color(6)));
    insert_palette_role(
        &mut roles,
        "on-secondary",
        raw.get("background").cloned(),
    );
    insert_palette_role(&mut roles, "tertiary", color(6).or_else(|| color(5)));
    insert_palette_role(
        &mut roles,
        "on-tertiary",
        raw.get("background").cloned(),
    );
    insert_palette_role(&mut roles, "error", color(1));
    insert_palette_role(
        &mut roles,
        "on-error",
        raw.get("background").cloned(),
    );
    insert_palette_role(&mut roles, "error-container", color(9).or_else(|| color(1)));
    insert_palette_role(
        &mut roles,
        "on-error-container",
        raw.get("background").cloned(),
    );
    insert_palette_role(&mut roles, "success", color(2));
    insert_palette_role(
        &mut roles,
        "on-success",
        raw.get("background").cloned(),
    );
    insert_palette_role(&mut roles, "success-container", color(2));
    insert_palette_role(
        &mut roles,
        "on-success-container",
        raw.get("background").cloned(),
    );

    roles
}

fn collect_kitty_colors(
    path: &Path,
    depth: usize,
    visited: &mut HashSet<PathBuf>,
    raw: &mut HashMap<String, String>,
    accent_path: &mut Option<PathBuf>,
) {
    if depth > 2 {
        return;
    }
    let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if !visited.insert(canonical) {
        return;
    }
    let Ok(data) = fs::read_to_string(path) else {
        return;
    };

    for raw_line in data.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.splitn(2, char::is_whitespace);
        let Some(key) = parts.next() else {
            continue;
        };
        let value = parts.next().unwrap_or("").trim();

        if key.eq_ignore_ascii_case("include") {
            let target = value.trim_matches('"').trim_matches('\'');
            if target.is_empty()
                || target.starts_with("http://")
                || target.starts_with("https://")
            {
                continue;
            }
            let include_path = path.parent().unwrap_or(Path::new("")).join(target);
            if include_path.is_file() {
                collect_kitty_colors(&include_path, depth + 1, visited, raw, accent_path);
            }
            continue;
        }

        if let Some(hex) = normalize_hex_color(value) {
            let normalized_key = normalize_css_name(key);
            raw.entry(normalized_key.clone()).or_insert(hex);
            if normalized_key == "color4" && accent_path.is_none() {
                *accent_path = Some(path.to_path_buf());
            }
        }
    }
}

fn load_kitty_palette(path: &Path, mode: Option<&str>) -> Option<PalettePayload> {
    if !path.is_file() {
        return None;
    }

    let mut raw = HashMap::new();
    let mut visited = HashSet::new();
    let mut accent_path = None;
    collect_kitty_colors(path, 0, &mut visited, &mut raw, &mut accent_path);
    if raw.is_empty() {
        return None;
    }

    let roles = kitty_roles_from_raw(&raw);
    let seed = roles
        .get("primary")
        .cloned()
        .or_else(|| roles.get("surface").cloned())?;
    let dark = palette_is_dark(&roles, mode);
    let source_path = accent_path.unwrap_or_else(|| path.to_path_buf());
    let mut payload = PalettePayload {
        seed_color: Some(seed),
        dark: None,
        light: None,
        source: Some(noctalia_source_label("kitty", &source_path)),
    };
    if dark {
        payload.dark = Some(roles);
    } else {
        payload.light = Some(roles);
    }
    Some(payload)
}

fn load_noctalia_generated_palette(config: Option<&NoctaliaThemeConfig>) -> Option<PalettePayload> {
    let config_dir = dirs::config_dir().or_else(|| dirs::home_dir().map(|h| h.join(".config")))?;
    let mode = config.and_then(|c| c.mode.as_deref());

    let gtk4_candidates = [
        config_dir.join("gtk-4.0/gtk.css"),
        config_dir.join("gtk-4.0/colors.css"),
        config_dir.join("gtk-4.0/noctalia.css"),
    ];
    for path in gtk4_candidates {
        if let Some(payload) = load_gtk_file_palette(&path, "gtk-4.0", mode) {
            return Some(payload);
        }
    }

    let gtk3_candidates = [
        config_dir.join("gtk-3.0/gtk.css"),
        config_dir.join("gtk-3.0/colors.css"),
        config_dir.join("gtk-3.0/noctalia.css"),
    ];
    for path in gtk3_candidates {
        if let Some(payload) = load_gtk_file_palette(&path, "gtk-3.0", mode) {
            return Some(payload);
        }
    }

    let kitty_candidates = [
        config_dir.join("kitty/themes/noctalia.conf"),
        config_dir.join("kitty/kitty.conf"),
    ];
    for path in kitty_candidates {
        if let Some(payload) = load_kitty_palette(&path, mode) {
            return Some(payload);
        }
    }

    None
}

fn load_theme_json_override(app: &tauri::AppHandle) -> Option<PalettePayload> {
    let path = theme_path(app).ok()?;
    if !path.is_file() {
        return None;
    }
    let data = fs::read_to_string(&path).ok()?;
    let value: serde_json::Value = serde_json::from_str(&data).ok()?;
    let mut payload = parse_palette_from_file(&path)?;

    if value.get("source").and_then(|v| v.as_str()) == Some("kite-starter") {
        return None;
    }

    let has_schemes = payload
        .dark
        .as_ref()
        .map(|m| !m.is_empty())
        .unwrap_or(false)
        || payload
            .light
            .as_ref()
            .map(|m| !m.is_empty())
            .unwrap_or(false);
    let custom_seed = payload
        .seed_color
        .as_deref()
        .map(|hex| normalize_hex_color(hex).as_deref() != Some("#A8C7FA"))
        .unwrap_or(false);

    if !has_schemes && !custom_seed {
        return None;
    }

    payload.source = Some(format!(
        "Kite (theme.json) · {}",
        compact_home_path(&path)
    ));
    Some(payload)
}

fn load_system_palette(app: &tauri::AppHandle) -> PalettePayload {
    let noctalia_config = read_noctalia_theme_config();

    // Source 1a: an explicitly selected Noctalia community palette.
    if let Some(config) = noctalia_config.as_ref() {
        let source = config.source.as_deref().unwrap_or("");
        if source.eq_ignore_ascii_case("community") {
            if let Some(name) = config.community_palette.as_deref() {
                if let Some(payload) = load_community_palette(name) {
                    return payload;
                }
            }
        }
    }

    // Source 1b: files generated by Noctalia for GTK / Kitty.
    if let Some(payload) = load_noctalia_generated_palette(noctalia_config.as_ref()) {
        return payload;
    }

    // Source 2: a user-provided ~/.config/kite/theme.json with non-default colors.
    if let Some(payload) = load_theme_json_override(app) {
        return payload;
    }

    // Legacy fallback: pywal, if present.
    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"));
    let pywal = home.join(".cache/wal/colors.json");
    if let Some(mut payload) = parse_palette_from_file(&pywal) {
        payload.source = Some(format!("pywal · {}", compact_home_path(&pywal)));
        return payload;
    }

    PalettePayload {
        seed_color: Some("#A8C7FA".to_string()),
        dark: None,
        light: None,
        source: Some("Kite (по умолчанию)".to_string()),
    }
}

fn load_store(app: &tauri::AppHandle) -> Result<Store, String> {
    let path = store_path(app)?;
    if !path.exists() {
        return Ok(Store::default());
    }
    let data = fs::read_to_string(&path).map_err(|e| format!("Не удалось прочитать хранилище: {e}"))?;
    if data.trim().is_empty() {
        return Ok(Store::default());
    }
    serde_json::from_str(&data).map_err(|e| format!("Не удалось разобрать хранилище: {e}"))
}

fn save_store(app: &tauri::AppHandle, store: &Store) -> Result<(), String> {
    let path = store_path(app)?;
    let data = serde_json::to_string_pretty(store).map_err(|e| format!("Не удалось сериализовать хранилище: {e}"))?;
    fs::write(&path, data).map_err(|e| format!("Не удалось сохранить хранилище: {e}"))
}

fn snapshot(store: Store) -> StoreSnapshot {
    StoreSnapshot {
        subscriptions: store.subscriptions,
        servers: store.servers,
    }
}

fn load_route_settings(app: &tauri::AppHandle) -> Result<RouteSettings, String> {
    let path = routes_path(app)?;
    if !path.exists() {
        return Ok(RouteSettings::default());
    }
    let data = fs::read_to_string(&path).map_err(|e| format!("Не удалось прочитать настройки маршрутов: {e}"))?;
    if data.trim().is_empty() {
        return Ok(RouteSettings::default());
    }
    serde_json::from_str(&data).map_err(|e| format!("Не удалось разобрать настройки маршрутов: {e}"))
}

fn save_route_settings(app: &tauri::AppHandle, settings: &RouteSettings) -> Result<(), String> {
    let path = routes_path(app)?;
    let data = serde_json::to_string_pretty(settings).map_err(|e| format!("Не удалось сериализовать настройки маршрутов: {e}"))?;
    fs::write(path, data).map_err(|e| format!("Не удалось сохранить настройки маршрутов: {e}"))
}

fn normalize_rule_value(value: &str) -> Option<String> {
    let v = value.trim();
    if v.is_empty() {
        return None;
    }
    Some(v.trim_start_matches('.').to_lowercase())
}

fn clean_rule_list(values: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for v in values {
        if let Some(norm) = normalize_rule_value(v) {
            if seen.insert(norm.clone()) {
                out.push(norm);
            }
        }
    }
    out
}

fn normalize_route_settings(mut settings: RouteSettings) -> RouteSettings {
    settings.direct_rules = clean_rule_list(&settings.direct_rules);
    settings.proxy_rules = clean_rule_list(&settings.proxy_rules);
    settings.block_rules = clean_rule_list(&settings.block_rules);
    settings
}

fn looks_like_ip_or_cidr(value: &str) -> bool {
    // IPv4/IPv6 or CIDR (very permissive, sufficient for routing rules UI).
    let v = value.trim();
    if v.is_empty() { return false; }
    if v.contains('/') {
        let parts: Vec<&str> = v.split('/').collect();
        if parts.len() != 2 { return false; }
        return looks_like_ip_or_cidr(parts[0]) && parts[1].parse::<u8>().is_ok();
    }
    if v.parse::<std::net::IpAddr>().is_ok() {
        return true;
    }
    // bare IPv6 without brackets may still parse; also allow simple hextet: form
    v.contains(':') && v.chars().all(|c| c.is_ascii_hexdigit() || c == ':')
}

fn build_route_match_rule(values: &[String], outbound: &str) -> Option<serde_json::Value> {
    let mut domain_suffixes: Vec<String> = Vec::new();
    let mut ip_cidrs: Vec<String> = Vec::new();
    for raw in values {
        let Some(v) = normalize_rule_value(raw) else { continue; };
        if looks_like_ip_or_cidr(&v) {
            ip_cidrs.push(v);
        } else {
            // sing-box domain_suffix matches suffix; keep value as-is (without leading dot)
            domain_suffixes.push(v);
        }
    }
    if domain_suffixes.is_empty() && ip_cidrs.is_empty() {
        return None;
    }
    let mut obj = serde_json::Map::new();
    obj.insert("outbound".to_string(), serde_json::json!(outbound));
    if !domain_suffixes.is_empty() {
        obj.insert("domain_suffix".to_string(), serde_json::json!(domain_suffixes));
    }
    if !ip_cidrs.is_empty() {
        obj.insert("ip_cidr".to_string(), serde_json::json!(ip_cidrs));
    }
    Some(serde_json::Value::Object(obj))
}

fn decode_base64_flexible(input: &str) -> Option<String> {
    let compact: String = input.chars().filter(|c| !c.is_whitespace()).collect();
    if compact.is_empty() {
        return None;
    }
    // Try URL-safe no-pad first (common for subscription payloads and vmess), then padded variants, then standard.
    let candidates: [Result<Vec<u8>, base64::DecodeError>; 4] = [
        URL_SAFE_NO_PAD.decode(&compact),
        URL_SAFE.decode(&compact),
        STANDARD.decode(&compact),
        {
            let mut padded = compact.replace('-', "+").replace('_', "/");
            while padded.len() % 4 != 0 {
                padded.push('=');
            }
            STANDARD.decode(padded)
        },
    ];
    for candidate in candidates {
        if let Ok(bytes) = candidate {
            if let Ok(text) = String::from_utf8(bytes) {
                if !text.is_empty() {
                    return Some(text);
                }
            }
        }
    }
    None
}

fn maybe_decode_subscription_payload(body: &str) -> String {
    let trimmed = body.trim();
    // If it already looks like a list of URI links, keep as-is.
    let lower = trimmed.to_lowercase();
    if lower.contains("vless://")
        || lower.contains("vmess://")
        || lower.contains("trojan://")
        || lower.contains("ss://")
    {
        return trimmed.to_string();
    }
    decode_base64_flexible(trimmed).unwrap_or_else(|| trimmed.to_string())
}

fn extract_links(text: &str) -> Vec<String> {
    let mut links = Vec::new();
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let lower = line.to_lowercase();
        if lower.starts_with("vless://")
            || lower.starts_with("vmess://")
            || lower.starts_with("trojan://")
            || lower.starts_with("ss://")
        {
            links.push(line.to_string());
            continue;
        }
        // Some providers embed links in plain text; try to pick them out.
        for token in line.split_whitespace() {
            let t = token.trim_matches(|c: char| c == ',' || c == ';' || c == '"');
            let tl = t.to_lowercase();
            if tl.starts_with("vless://")
                || tl.starts_with("vmess://")
                || tl.starts_with("trojan://")
                || tl.starts_with("ss://")
            {
                links.push(t.to_string());
            }
        }
    }
    links
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hi = (bytes[i + 1] as char).to_digit(16);
                let lo = (bytes[i + 2] as char).to_digit(16);
                if let (Some(hi), Some(lo)) = (hi, lo) {
                    out.push((hi * 16 + lo) as u8);
                    i += 3;
                    continue;
                }
                out.push(b'%');
                i += 1;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn display_name_from_fragment(fragment: Option<&str>, fallback: &str) -> String {
    let raw = fragment.unwrap_or("").trim();
    if raw.is_empty() {
        return fallback.to_string();
    }
    let decoded = percent_decode(raw);
    let trimmed = decoded.trim();
    if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed.to_string()
    }
}

fn region_from_text(text: &str) -> (String, String) {
    let t = text.to_lowercase();
    let checks: &[(&str, &str, &str)] = &[
        ("netherlands", "NL", "🇳🇱"), ("amsterdam", "NL", "🇳🇱"), ("nederland", "NL", "🇳🇱"),
        ("germany", "DE", "🇩🇪"), ("frankfurt", "DE", "🇩🇪"), ("deutschland", "DE", "🇩🇪"),
        ("sweden", "SE", "🇸🇪"), ("stockholm", "SE", "🇸🇪"),
        ("finland", "FI", "🇫🇮"), ("helsinki", "FI", "🇫🇮"),
        ("poland", "PL", "🇵🇱"), ("warsaw", "PL", "🇵🇱"),
        ("united kingdom", "UK", "🇬🇧"), ("great britain", "UK", "🇬🇧"), ("england", "UK", "🇬🇧"), ("london", "UK", "🇬🇧"),
        ("france", "FR", "🇫🇷"), ("paris", "FR", "🇫🇷"),
        ("united states", "US", "🇺🇸"), ("usa", "US", "🇺🇸"), ("new york", "US", "🇺🇸"), ("los angeles", "US", "🇺🇸"),
        ("canada", "CA", "🇨🇦"), ("toronto", "CA", "🇨🇦"),
        ("japan", "JP", "🇯🇵"), ("tokyo", "JP", "🇯🇵"),
        ("singapore", "SG", "🇸🇬"),
        ("hong kong", "HK", "🇭🇰"),
        ("turkey", "TR", "🇹🇷"), ("istanbul", "TR", "🇹🇷"),
        ("ukraine", "UA", "🇺🇦"), ("russia", "RU", "🇷🇺"), ("moscow", "RU", "🇷🇺"),
        ("latvia", "LV", "🇱🇻"), ("estonia", "EE", "🇪🇪"), ("lithuania", "LT", "🇱🇹"),
        ("switzerland", "CH", "🇨🇭"), ("austria", "AT", "🇦🇹"), ("spain", "ES", "🇪🇸"),
        ("italy", "IT", "🇮🇹"), ("romania", "RO", "🇷🇴"),
        ("israel", "IL", "🇮🇱"), ("india", "IN", "🇮🇳"), ("korea", "KR", "🇰🇷"),
        ("australia", "AU", "🇦🇺"), ("brazil", "BR", "🇧🇷"),
    ];
    for (needle, region, flag) in checks {
        if t.contains(needle) {
            return (region.to_string(), flag.to_string());
        }
    }
    // Try to detect leading country code token like "[NL]" or "NL-"
    let upper = text.to_uppercase();
    for code in ["NL","DE","SE","FI","PL","UK","FR","US","CA","JP","SG","HK","TR","RU","LV","EE","LT","CH","AT","ES","IT","RO","UA","IL","IN","KR","AU","BR"] {
        if upper.contains(&format!("[{code}]")) || upper.starts_with(&format!("{code} ")) || upper.starts_with(&format!("{code}-")) {
            let flag = flag_for_code(code);
            return (code.to_string(), flag);
        }
    }
    ("OTHER".to_string(), "🌐".to_string())
}

fn flag_for_code(code: &str) -> String {
    match code {
        "NL" => "🇳🇱", "DE" => "🇩🇪", "SE" => "🇸🇪", "FI" => "🇫🇮", "PL" => "🇵🇱",
        "UK" | "GB" => "🇬🇧", "FR" => "🇫🇷", "US" => "🇺🇸", "CA" => "🇨🇦", "JP" => "🇯🇵",
        "SG" => "🇸🇬", "HK" => "🇭🇰", "TR" => "🇹🇷", "RU" => "🇷🇺", "LV" => "🇱🇻",
        "EE" => "🇪🇪", "LT" => "🇱🇹", "CH" => "🇨🇭", "AT" => "🇦🇹", "ES" => "🇪🇸",
        "IT" => "🇮🇹", "RO" => "🇷🇴", "UA" => "🇺🇦", "IL" => "🇮🇱", "IN" => "🇮🇳",
        "KR" => "🇰🇷", "AU" => "🇦🇺", "BR" => "🇧🇷",
        _ => "🌐",
    }.to_string()
}

fn host_from_authority(uri: &Url) -> String {
    uri.host_str().unwrap_or("unknown").to_string()
}

fn port_from_uri(uri: &Url, default: u16) -> u16 {
    uri.port().unwrap_or(default)
}

fn build_server(
    protocol: &str,
    name: String,
    uri: String,
    address: String,
    port: u16,
    host: Option<String>,
    subscription_id: Option<String>,
    subscription_name: Option<String>,
) -> Server {
    let hint = format!("{} {} {}", name, host.clone().unwrap_or_default(), address);
    let (region, flag) = region_from_text(&hint);
    Server {
        id: Uuid::new_v4().to_string(),
        name,
        uri,
        protocol: protocol.to_uppercase(),
        address,
        port,
        host,
        region,
        flag,
        subscription_id,
        subscription_name,
    }
}

fn parse_vless(uri: &str, subscription_id: Option<&str>, subscription_name: Option<&str>) -> Option<Server> {
    let parsed = Url::parse(uri).ok()?;
    let host = host_from_authority(&parsed);
    let port = port_from_uri(&parsed, 443);
    let name = display_name_from_fragment(parsed.fragment(), &format!("VLESS {host}"));
    Some(build_server(
        "vless",
        name,
        uri.to_string(),
        host.clone(),
        port,
        Some(host),
        subscription_id.map(str::to_string),
        subscription_name.map(str::to_string),
    ))
}

fn parse_trojan(uri: &str, subscription_id: Option<&str>, subscription_name: Option<&str>) -> Option<Server> {
    let parsed = Url::parse(uri).ok()?;
    let host = host_from_authority(&parsed);
    let port = port_from_uri(&parsed, 443);
    let name = display_name_from_fragment(parsed.fragment(), &format!("Trojan {host}"));
    Some(build_server(
        "trojan",
        name,
        uri.to_string(),
        host.clone(),
        port,
        Some(host),
        subscription_id.map(str::to_string),
        subscription_name.map(str::to_string),
    ))
}

fn parse_ss(uri: &str, subscription_id: Option<&str>, subscription_name: Option<&str>) -> Option<Server> {
    // ss:// can be ss://base64(method:pass)@host:port#name or ss://base64(method:pass@host:port)#name
    let raw = uri.trim();
    let without_scheme = raw.strip_prefix("ss://")?;
    let (main, fragment) = without_scheme.split_once('#').unwrap_or((without_scheme, ""));
    let (main_part, _query) = main.split_once('?').unwrap_or((main, ""));

    let (host, port, decoded_hint_name) = if main_part.contains('@') {
        // form: userinfo@host:port (userinfo may be base64)
        let (userinfo, hostport) = main_part.rsplit_once('@')?;
        let (host, port_str) = hostport.rsplit_once(':')?;
        let port = port_str.parse::<u16>().unwrap_or(8388);
        // try decode userinfo for potential hint (not required)
        let _ = decode_base64_flexible(userinfo);
        (host.to_string(), port, None::<String>)
    } else {
        // whole thing might be base64(method:password@host:port)
        let decoded = decode_base64_flexible(main_part)?;
        // decoded like method:password@host:port
        let after_at = decoded.rsplit_once('@').map(|x| x.1).unwrap_or(decoded.as_str());
        let (host, port_str) = after_at.rsplit_once(':')?;
        let port = port_str.parse::<u16>().unwrap_or(8388);
        (host.to_string(), port, None)
    };

    let name = if !fragment.is_empty() {
        display_name_from_fragment(Some(fragment), &format!("SS {host}"))
    } else {
        decoded_hint_name.unwrap_or_else(|| format!("SS {host}"))
    };

    Some(build_server(
        "ss",
        name,
        raw.to_string(),
        host.clone(),
        port,
        Some(host),
        subscription_id.map(str::to_string),
        subscription_name.map(str::to_string),
    ))
}

fn parse_vmess(uri: &str, subscription_id: Option<&str>, subscription_name: Option<&str>) -> Option<Server> {
    let raw = uri.trim();
    let payload = raw.strip_prefix("vmess://")?;
    let decoded = decode_base64_flexible(payload)?;
    let v: serde_json::Value = serde_json::from_str(&decoded).ok()?;
    let host = v.get("add").and_then(|x| x.as_str()).unwrap_or("unknown").to_string();
    let port = match v.get("port") {
        Some(serde_json::Value::Number(n)) => n.as_u64().unwrap_or(443) as u16,
        Some(serde_json::Value::String(s)) => s.parse::<u16>().unwrap_or(443),
        _ => 443,
    };
    let name = v.get("ps").and_then(|x| x.as_str()).map(str::trim).filter(|s| !s.is_empty()).unwrap_or(&format!("VMess {host}")).to_string();
    Some(build_server(
        "vmess",
        name,
        raw.to_string(),
        host.clone(),
        port,
        Some(host),
        subscription_id.map(str::to_string),
        subscription_name.map(str::to_string),
    ))
}

fn parse_uri_line(line: &str, subscription_id: Option<&str>, subscription_name: Option<&str>) -> Option<Server> {
    let lower = line.to_lowercase();
    if lower.starts_with("vless://") {
        return parse_vless(line, subscription_id, subscription_name);
    }
    if lower.starts_with("vmess://") {
        return parse_vmess(line, subscription_id, subscription_name);
    }
    if lower.starts_with("trojan://") {
        return parse_trojan(line, subscription_id, subscription_name);
    }
    if lower.starts_with("ss://") {
        return parse_ss(line, subscription_id, subscription_name);
    }
    None
}

fn parse_servers_from_text(text: &str, subscription_id: Option<&str>, subscription_name: Option<&str>) -> Vec<Server> {
    let links = extract_links(text);
    let mut out = Vec::new();
    for link in links {
        if let Some(server) = parse_uri_line(&link, subscription_id, subscription_name) {
            out.push(server);
        }
    }
    out
}

fn dedupe_servers(servers: Vec<Server>) -> Vec<Server> {
    let mut seen: HashMap<String, bool> = HashMap::new();
    let mut out = Vec::new();
    for s in servers {
        let key = s.uri.clone();
        if seen.contains_key(&key) {
            continue;
        }
        seen.insert(key, true);
        out.push(s);
    }
    out
}

fn query_params(uri: &Url) -> HashMap<String, String> {
    uri.query_pairs()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

// reserved for future parsing helpers

fn parse_bool_param(params: &HashMap<String, String>, key: &str) -> Option<bool> {
    params.get(key).map(|v| matches!(v.to_lowercase().as_str(), "1" | "true" | "yes"))
}

fn build_transport(params: &HashMap<String, String>) -> Option<serde_json::Value> {
    let net = params.get("type").map(|s| s.as_str()).unwrap_or("tcp");
    match net {
        "ws" => {
            let path = params.get("path").cloned().unwrap_or_else(|| "/".to_string());
            let host = params.get("host").cloned();
            let mut transport = serde_json::json!({
                "type": "ws",
                "path": path,
            });
            if let Some(h) = host {
                if !h.is_empty() {
                    transport["headers"] = serde_json::json!({"Host": h});
                }
            }
            Some(transport)
        }
        "grpc" => {
            let service_name = params
                .get("serviceName")
                .or_else(|| params.get("service_name"))
                .cloned()
                .unwrap_or_default();
            Some(serde_json::json!({
                "type": "grpc",
                "service_name": service_name,
            }))
        }
        "httpupgrade" => {
            let path = params.get("path").cloned().unwrap_or_else(|| "/".to_string());
            let host = params.get("host").cloned().unwrap_or_default();
            let mut transport = serde_json::json!({
                "type": "httpupgrade",
                "path": path,
            });
            if !host.is_empty() {
                transport["host"] = serde_json::json!(host);
            }
            Some(transport)
        }
        "http" | "h2" => {
            let path = params.get("path").cloned().unwrap_or_else(|| "/".to_string());
            let host = params.get("host").cloned().unwrap_or_default();
            let mut transport = serde_json::json!({
                "type": "http",
                "path": path,
            });
            if !host.is_empty() {
                let hosts: Vec<String> = host.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
                if !hosts.is_empty() {
                    transport["host"] = serde_json::json!(hosts);
                }
            }
            Some(transport)
        }
        "tcp" | "" => None,
        other => {
            // Unknown transport: omit to avoid invalid config; tcp fallback.
            let _ = other;
            None
        }
    }
}

fn build_tls(params: &HashMap<String, String>) -> Option<serde_json::Value> {
    let security = params.get("security").map(|s| s.to_lowercase()).unwrap_or_else(|| "none".to_string());
    if security == "none" || security.is_empty() {
        return None;
    }

    let sni = params.get("sni").or_else(|| params.get("serverName")).cloned().unwrap_or_default();
    let insecure = parse_bool_param(params, "allowInsecure")
        .or_else(|| parse_bool_param(params, "insecure"))
        .unwrap_or(false);
    let fp = params.get("fp").cloned().unwrap_or_default();
    let alpn: Vec<String> = params
        .get("alpn")
        .map(|v| v.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect())
        .unwrap_or_default();

    let mut tls = serde_json::json!({
        "enabled": true,
    });
    if !sni.is_empty() {
        tls["server_name"] = serde_json::json!(sni);
    }
    if insecure {
        tls["insecure"] = serde_json::json!(true);
    }
    if !alpn.is_empty() {
        tls["alpn"] = serde_json::json!(alpn);
    }
    if !fp.is_empty() {
        tls["utls"] = serde_json::json!({
            "enabled": true,
            "fingerprint": fp,
        });
    }

    if security == "reality" {
        let pbk = params.get("pbk").cloned().unwrap_or_default();
        let sid = params.get("sid").cloned().unwrap_or_default();
        let mut reality = serde_json::json!({
            "enabled": true,
            "public_key": pbk,
        });
        if !sid.is_empty() {
            reality["short_id"] = serde_json::json!(sid);
        }
        tls["reality"] = reality;
        // Reality requires utls; ensure it's present.
        if tls.get("utls").is_none() {
            tls["utls"] = serde_json::json!({
                "enabled": true,
                "fingerprint": "chrome",
            });
        }
    }

    Some(tls)
}

fn build_vless_outbound(server: &Server) -> Result<serde_json::Value, String> {
    let uri = Url::parse(&server.uri).map_err(|e| format!("Некорректная VLESS-ссылка: {e}"))?;
    let uuid = uri.username().to_string();
    if uuid.is_empty() {
        return Err("В VLESS-ссылке отсутствует UUID".to_string());
    }
    let host = host_from_authority(&uri);
    let port = port_from_uri(&uri, 443);
    let params = query_params(&uri);
    let flow = params.get("flow").cloned().unwrap_or_default();

    let mut outbound = serde_json::json!({
        "type": "vless",
        "tag": "proxy",
        "server": host,
        "server_port": port,
        "uuid": uuid,
        "packet_encoding": "xudp",
    });
    if !flow.is_empty() {
        outbound["flow"] = serde_json::json!(flow);
    }
    if let Some(tls) = build_tls(&params) {
        outbound["tls"] = tls;
    }
    if let Some(transport) = build_transport(&params) {
        outbound["transport"] = transport;
    }
    Ok(outbound)
}

fn build_vmess_outbound(server: &Server) -> Result<serde_json::Value, String> {
    let raw = server.uri.trim();
    let payload = raw.strip_prefix("vmess://").ok_or("Некорректная VMess-ссылка")?;
    let decoded = decode_base64_flexible(payload).ok_or("Не удалось декодировать VMess-ссылку")?;
    let v: serde_json::Value = serde_json::from_str(&decoded).map_err(|e| format!("Некорректный VMess JSON: {e}"))?;

    let host = v.get("add").and_then(|x| x.as_str()).unwrap_or("").to_string();
    if host.is_empty() {
        return Err("В VMess-ссылке отсутствует адрес сервера".to_string());
    }
    let port = match v.get("port") {
        Some(serde_json::Value::Number(n)) => n.as_u64().unwrap_or(443) as u16,
        Some(serde_json::Value::String(s)) => s.parse::<u16>().unwrap_or(443),
        _ => 443,
    };
    let uuid = v.get("id").and_then(|x| x.as_str()).unwrap_or("").to_string();
    if uuid.is_empty() {
        return Err("В VMess-ссылке отсутствует UUID".to_string());
    }
    let alter_id = match v.get("aid") {
        Some(serde_json::Value::Number(n)) => n.as_u64().unwrap_or(0) as u32,
        Some(serde_json::Value::String(s)) => s.parse::<u32>().unwrap_or(0),
        _ => 0,
    };
    let security = v.get("scy").and_then(|x| x.as_str()).unwrap_or("auto").to_string();
    let net = v.get("net").and_then(|x| x.as_str()).unwrap_or("tcp").to_string();
    let tls_mode = v.get("tls").and_then(|x| x.as_str()).unwrap_or("").to_string();
    let sni = v.get("sni").and_then(|x| x.as_str()).unwrap_or("").to_string();
    let host_header = v.get("host").and_then(|x| x.as_str()).unwrap_or("").to_string();
    let path = v.get("path").and_then(|x| x.as_str()).unwrap_or("/").to_string();

    let mut outbound = serde_json::json!({
        "type": "vmess",
        "tag": "proxy",
        "server": host,
        "server_port": port,
        "uuid": uuid,
        "security": security,
        "alter_id": alter_id,
    });

    if tls_mode == "tls" {
        let mut tls = serde_json::json!({
            "enabled": true,
        });
        let server_name = if !sni.is_empty() { sni } else { host_header.clone() };
        if !server_name.is_empty() {
            tls["server_name"] = serde_json::json!(server_name);
        }
        outbound["tls"] = tls;
    }

    match net.as_str() {
        "ws" => {
            let mut transport = serde_json::json!({
                "type": "ws",
                "path": if path.is_empty() { "/".to_string() } else { path.clone() },
            });
            if !host_header.is_empty() {
                transport["headers"] = serde_json::json!({"Host": host_header});
            }
            outbound["transport"] = transport;
        }
        "grpc" => {
            outbound["transport"] = serde_json::json!({
                "type": "grpc",
                "service_name": path,
            });
        }
        "h2" | "http" => {
            let mut transport = serde_json::json!({
                "type": "http",
                "path": path,
            });
            if !host_header.is_empty() {
                transport["host"] = serde_json::json!(vec![host_header]);
            }
            outbound["transport"] = transport;
        }
        _ => {}
    }

    Ok(outbound)
}

fn build_trojan_outbound(server: &Server) -> Result<serde_json::Value, String> {
    let uri = Url::parse(&server.uri).map_err(|e| format!("Некорректная Trojan-ссылка: {e}"))?;
    let password = uri.username().to_string();
    if password.is_empty() {
        return Err("В Trojan-ссылке отсутствует пароль".to_string());
    }
    let host = host_from_authority(&uri);
    let port = port_from_uri(&uri, 443);
    let params = query_params(&uri);

    let mut outbound = serde_json::json!({
        "type": "trojan",
        "tag": "proxy",
        "server": host,
        "server_port": port,
        "password": password,
    });

    // Trojan typically uses TLS. If security is omitted, default to tls enabled.
    let security = params.get("security").map(|s| s.to_lowercase()).unwrap_or_else(|| "tls".to_string());
    if security != "none" {
        let mut tls_params = params.clone();
        tls_params.entry("security".to_string()).or_insert_with(|| "tls".to_string());
        if let Some(tls) = build_tls(&tls_params) {
            outbound["tls"] = tls;
        } else {
            outbound["tls"] = serde_json::json!({"enabled": true});
        }
    }
    if let Some(transport) = build_transport(&params) {
        outbound["transport"] = transport;
    }
    Ok(outbound)
}

fn build_ss_outbound(server: &Server) -> Result<serde_json::Value, String> {
    let raw = server.uri.trim();
    let without_scheme = raw.strip_prefix("ss://").ok_or("Некорректная SS-ссылка")?;
    let (main, _fragment) = without_scheme.split_once('#').unwrap_or((without_scheme, ""));
    let (main_part, query) = main.split_once('?').unwrap_or((main, ""));
    let params = url::form_urlencoded::parse(query.as_bytes())
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect::<HashMap<String, String>>();

    let (method, password, host, port) = if main_part.contains('@') {
        let (userinfo, hostport) = main_part.rsplit_once('@').ok_or("Некорректная SS-ссылка")?;
        let (host, port_str) = hostport.rsplit_once(':').ok_or("Некорректная SS-ссылка")?;
        let port = port_str.parse::<u16>().map_err(|_| "Некорректный порт в SS-ссылке")?;
        let decoded_userinfo = decode_base64_flexible(userinfo).unwrap_or_else(|| userinfo.to_string());
        let (method, password) = decoded_userinfo
            .split_once(':')
            .ok_or("Некорректные учетные данные SS")?;
        (method.to_string(), password.to_string(), host.to_string(), port)
    } else {
        let decoded = decode_base64_flexible(main_part).ok_or("Не удалось декодировать SS-ссылку")?;
        // method:password@host:port
        let (creds, hostport) = decoded.rsplit_once('@').ok_or("Некорректная SS-ссылка")?;
        let (method, password) = creds.split_once(':').ok_or("Некорректные учетные данные SS")?;
        let (host, port_str) = hostport.rsplit_once(':').ok_or("Некорректная SS-ссылка")?;
        let port = port_str.parse::<u16>().map_err(|_| "Некорректный порт в SS-ссылке")?;
        (method.to_string(), password.to_string(), host.to_string(), port)
    };

    let mut outbound = serde_json::json!({
        "type": "shadowsocks",
        "tag": "proxy",
        "server": host,
        "server_port": port,
        "method": method,
        "password": password,
    });

    // Basic plugin support (v2ray-plugin / obfs-local) via plugin/plugin_opts in query if present.
    let plugin = params.get("plugin").cloned().unwrap_or_default();
    if !plugin.is_empty() {
        // plugin may be like "v2ray-plugin;obfs=http;obfs-host=..."
        let parts: Vec<String> = plugin.split(';').map(|s| s.to_string()).collect();
        if let Some((name, opts)) = parts.split_first() {
            if !name.is_empty() {
                outbound["plugin"] = serde_json::json!(name);
                let opt_str = opts.join(";");
                if !opt_str.is_empty() {
                    outbound["plugin_opts"] = serde_json::json!(opt_str);
                }
            }
        }
    }

    Ok(outbound)
}

fn build_proxy_outbound(server: &Server) -> Result<serde_json::Value, String> {
    match server.protocol.to_lowercase().as_str() {
        "vless" => build_vless_outbound(server),
        "vmess" => build_vmess_outbound(server),
        "trojan" => build_trojan_outbound(server),
        "ss" | "shadowsocks" => build_ss_outbound(server),
        other => Err(format!("Протокол не поддерживается: {other}")),
    }
}

fn build_route_rules(settings: &RouteSettings, mode: &str) -> (Vec<serde_json::Value>, String) {
    let mut rules: Vec<serde_json::Value> = Vec::new();
    rules.push(serde_json::json!({ "action": "sniff" }));
    if mode == "tun" {
        rules.push(serde_json::json!({ "protocol": "dns", "action": "hijack-dns" }));
    }

    if settings.block_quic {
        rules.push(serde_json::json!({
            "protocol": "quic",
            "action": "reject"
        }));
    }

    if settings.bypass_private {
        rules.push(serde_json::json!({
            "ip_is_private": true,
            "outbound": "direct"
        }));
    }

    // User overrides take priority over the selected mode.
    if let Some(rule) = build_route_match_rule(&settings.block_rules, "block") {
        rules.push(rule);
    }
    if let Some(rule) = build_route_match_rule(&settings.direct_rules, "direct") {
        rules.push(rule);
    }
    if let Some(rule) = build_route_match_rule(&settings.proxy_rules, "proxy") {
        rules.push(rule);
    }

    match settings.mode {
        RoutingMode::AllProxy => {
            (rules, "proxy".to_string())
        }
        RoutingMode::BypassRu => {
            rules.push(serde_json::json!({
                "domain_suffix": [".ru", ".su", ".xn--p1ai", ".рф"],
                "outbound": "direct"
            }));
            (rules, "proxy".to_string())
        }
        RoutingMode::OnlyListProxy => {
            // In this mode only explicit proxy rules (above) go to proxy.
            (rules, "direct".to_string())
        }
    }
}

fn build_singbox_config(server: &Server, mode: &str, settings: &RouteSettings, app_settings: &AppSettings) -> Result<serde_json::Value, String> {
    let proxy = build_proxy_outbound(server)?;
    let settings = normalize_route_settings(settings.clone());

    let tun_stack = match app_settings.tun_stack {
        TunStackSetting::Gvisor => "gvisor",
        TunStackSetting::Mixed => "mixed",
        TunStackSetting::System => "system",
    };

    let inbound = match mode {
        "tun" => serde_json::json!({
            "type": "tun",
            "tag": "tun-in",
            "interface_name": "kite0",
            "address": ["172.19.0.1/30"],
            "mtu": 1400,
            "auto_route": true,
            "strict_route": true,
            "stack": tun_stack
        }),
        "system" => serde_json::json!({
            "type": "mixed",
            "tag": "mixed-in",
            "listen": "127.0.0.1",
            "listen_port": app_settings.mixed_port,
            "reuse_addr": true
        }),
        other => return Err(format!("Неизвестный режим: {other}")),
    };

    let (route_rules, final_outbound) = build_route_rules(&settings, mode);

    let config = serde_json::json!({
        "log": {
            "level": "info",
            "timestamp": true
        },
        "dns": {
            "servers": [
                {
                    "type": "udp",
                    "tag": "dns-remote",
                    "server": "1.1.1.1",
                    "detour": "proxy"
                },
                {
                    "type": "udp",
                    "tag": "dns-local",
                    "server": "8.8.8.8"
                }
            ],
            "final": "dns-remote",
            "strategy": "prefer_ipv4"
        },
        "inbounds": [inbound],
        "outbounds": [
            proxy,
            {
                "type": "direct",
                "tag": "direct"
            },
            {
                "type": "block",
                "tag": "block"
            }
        ],
        "route": {
            "default_domain_resolver": "dns-local",
            "auto_detect_interface": true,
            "rules": route_rules,
            "final": final_outbound
        }
    });

    Ok(config)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct LogEvent {
    ts: i64,
    level: String,
    source: String,
    message: String,
}

#[derive(Default)]
struct RuntimeState {
    child: Option<Child>,
    config_path: Option<PathBuf>,
    pid_file: Option<PathBuf>,
    used_pkexec: bool,
    active_server: Option<Server>,
    active_mode: Option<String>,
}

#[derive(Clone, Default)]
struct SingBoxState(Arc<Mutex<RuntimeState>>);

#[derive(Clone)]
struct TrayState {
    allow_exit: Arc<AtomicBool>,
}

impl Default for TrayState {
    fn default() -> Self {
        Self { allow_exit: Arc::new(AtomicBool::new(false)) }
    }
}

impl TrayState {
    fn request_exit(&self) {
        self.allow_exit.store(true, Ordering::SeqCst);
    }
    fn is_exit_allowed(&self) -> bool {
        self.allow_exit.load(Ordering::SeqCst)
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct VpnStatusPayload {
    connected: bool,
    server_id: Option<String>,
    server_name: Option<String>,
    mode: Option<String>,
}

fn mode_label(mode: &str) -> &str {
    match mode {
        "tun" => "TUN",
        "system" => "Системный прокси",
        _ => mode,
    }
}

fn routing_label(mode: &RoutingMode) -> &str {
    match mode {
        RoutingMode::AllProxy => "Весь трафик",
        RoutingMode::BypassRu => "Обход РФ и локальных сетей",
        RoutingMode::OnlyListProxy => "Только список через VPN",
    }
}

fn short_server_name(name: &str, max: usize) -> String {
    let s = name.trim();
    if s.chars().count() <= max { return s.to_string(); }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn emit_log(app: &tauri::AppHandle, level: &str, source: &str, message: impl Into<String>) {
    let payload = LogEvent {
        ts: now_ts(),
        level: level.to_string(),
        source: source.to_string(),
        message: message.into(),
    };
    let _ = app.emit("singbox-log", payload);
}

fn classify_level(line: &str) -> &'static str {
    let upper = line.to_uppercase();
    if upper.contains("FATAL") || upper.contains("ERROR") || upper.contains("PANIC") {
        "ERROR"
    } else if upper.contains("WARN") {
        "WARN"
    } else if upper.contains("DEBUG") || upper.contains("TRACE") {
        "DEBUG"
    } else {
        "INFO"
    }
}

fn config_path_for(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    let base = dirs::config_dir()
        .map(|p| p.join(APP_DIR_NAME))
        .or_else(|| app.path().app_config_dir().ok())
        .ok_or_else(|| "Не удалось определить директорию конфигурации".to_string())?;
    fs::create_dir_all(&base).map_err(|e| format!("Не удалось создать директорию конфигурации: {e}"))?;
    Ok(base.join("sing-box-config.json"))
}

fn pid_file_path_for(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    let base = dirs::config_dir()
        .map(|p| p.join(APP_DIR_NAME))
        .or_else(|| app.path().app_config_dir().ok())
        .ok_or_else(|| "Не удалось определить директорию конфигурации".to_string())?;
    fs::create_dir_all(&base).map_err(|e| format!("Не удалось создать директорию конфигурации: {e}"))?;
    Ok(base.join("sing-box.pid"))
}

fn is_root() -> bool {
    libc_uid() == 0
}

fn libc_uid() -> u32 {
    // Avoid adding libc dependency; read from /proc.
    fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            for line in s.lines() {
                if line.starts_with("Uid:") {
                    return line.split_whitespace().nth(1).and_then(|v| v.parse().ok());
                }
            }
            None
        })
        .unwrap_or(1)
}

async fn kill_stale_singbox(app: &tauri::AppHandle) {
    // Kill stale process recorded in pid file (covers orphaned root/TUN process from previous run).
    if let Ok(pid_path) = pid_file_path_for(app) {
        if let Ok(pid_str) = fs::read_to_string(&pid_path) {
            if let Ok(pid) = pid_str.trim().parse::<i32>() {
                if pid > 1 {
                    libc_kill(pid, 15);
                    let alive = std::path::Path::new(&format!("/proc/{pid}")).exists();
                    if alive {
                        // Root-owned process (pkexec mode) may need elevated kill.
                        let _ = Command::new("pkexec")
                            .arg("sh")
                            .arg("-c")
                            .arg("kill -TERM \"$1\" 2>/dev/null || true; sleep 0.2; kill -KILL \"$1\" 2>/dev/null || true")
                            .arg("sh")
                            .arg(pid.to_string())
                            .status()
                            .await;
                    }
                }
            }
        }
        let _ = fs::remove_file(&pid_path);
    }

    // Best-effort cleanup for orphaned sing-box using our exact config path.
    if let Ok(cfg) = config_path_for(app) {
        let cfg_s = cfg.to_string_lossy().to_string();
        let _ = Command::new("sh")
            .arg("-c")
            .arg("pkill -TERM -f \"sing-box run -c $1\" 2>/dev/null || true")
            .arg("sh")
            .arg(&cfg_s)
            .status()
            .await;
    }
}

async fn terminate_child(state: &SingBoxState, app: &tauri::AppHandle) -> Result<(), String> {
    let (child_opt, used_pkexec, pid_file) = {
        let mut guard = state.0.lock().await;
        (guard.child.take(), guard.used_pkexec, guard.pid_file.take())
    };

    if let Some(mut child) = child_opt {
        // Try graceful termination first.
        #[cfg(unix)]
        {
            if let Some(id) = child.id() {
                // If pkexec was used, killing pkexec won't kill root sing-box. Use pkexec to kill by pid file.
                if used_pkexec {
                    if let Some(pid_path) = pid_file.as_ref() {
                        let _ = Command::new("pkexec")
                            .arg("sh")
                            .arg("-c")
                            .arg("kill -TERM $(cat \"$1\") 2>/dev/null || true")
                            .arg("sh")
                            .arg(pid_path)
                            .status()
                            .await;
                    }
                } else {
                    libc_kill(id as i32, 15);
                }
            }
        }

        // Wait a bit, then force kill if needed.
        let wait = tokio::time::timeout(std::time::Duration::from_secs(3), child.wait()).await;
        match wait {
            Ok(Ok(_status)) => {}
            Ok(Err(_)) => {}
            Err(_) => {
                let _ = child.kill().await;
                let _ = child.wait().await;
            }
        }

        // Extra cleanup for pkexec mode.
        if used_pkexec {
            if let Some(pid_path) = pid_file.as_ref() {
                let _ = Command::new("pkexec")
                    .arg("sh")
                    .arg("-c")
                    .arg("kill -KILL $(cat \"$1\") 2>/dev/null || true; rm -f \"$1\"")
                    .arg("sh")
                    .arg(pid_path)
                    .status()
                    .await;
            }
        }
    }

    if let Some(pid_path) = pid_file {
        let _ = fs::remove_file(pid_path);
    }

    // Ensure no stale process keeps port 2080 busy (e.g. orphan from previous run).
    kill_stale_singbox(app).await;

    emit_log(app, "INFO", "app", "sing-box остановлен");
    Ok(())
}

#[cfg(unix)]
fn libc_kill(pid: i32, sig: i32) {
    unsafe extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    unsafe {
        let _ = kill(pid, sig);
    }
}

fn spawn_log_reader(app: tauri::AppHandle, reader: impl tokio::io::AsyncRead + Unpin + Send + 'static, source: &'static str) {
    tauri::async_runtime::spawn(async move {
        let mut lines = BufReader::new(reader).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let level = classify_level(&line);
            emit_log(&app, level, source, line);
        }
    });
}

fn detect_default_interface_linux() -> Option<String> {
    // Read /proc/net/route and pick the interface for the default route (destination 00000000).
    // Choose the one with the smallest metric if multiple exist.
    let data = fs::read_to_string("/proc/net/route").ok()?;
    let mut best: Option<(u32, String)> = None;
    for line in data.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 11 { continue; }
        let iface = cols[0];
        let destination = cols[1];
        let flags = u16::from_str_radix(cols[3], 16).unwrap_or(0);
        let metric = cols[6].parse::<u32>().unwrap_or(u32::MAX);
        // Default route: destination 0.0.0.0 and route is up+gateway (flags & 2 == U, & 2? actually U=1, G=2)
        if destination != "00000000" { continue; }
        if flags & 0x1 == 0 { continue; } // not UP
        // Skip common VPN/tunnel interface names
        let il = iface.to_lowercase();
        if il.starts_with("kite") || il.starts_with("tun") || il.starts_with("tap")
            || il.starts_with("wg") || il.starts_with("utun") || il.starts_with("sing")
        {
            continue;
        }
        let dominated = best.as_ref().map(|(m, _)| *m <= metric).unwrap_or(false);
        if !dominated {
            best = Some((metric, iface.to_string()));
        }
    }
    best.map(|(_, i)| i)
}

fn build_direct_reqwest_client(timeout_secs: u64) -> Result<reqwest::Client, String> {
    let mut builder = reqwest::Client::builder()
        .user_agent("Kite/0.1")
        .timeout(std::time::Duration::from_secs(timeout_secs));

    // When TUN (kite0) is active, some subscription hosts may only be reachable
    // via the user's real (RU/direct) IP and block VPN egress. Bind requests to the
    // physical default interface so manual/background refresh works while TUN is up.
    // (Same intent as check_ping bypassing TUN; no_proxy() alone is not enough for TUN.)
    #[cfg(target_os = "linux")]
    {
        if let Some(iface) = detect_default_interface_linux() {
            // Keep a simple log-free path here (called from multiple contexts).
            // On Linux, reqwest uses SO_BINDTODEVICE under the hood.
            builder = builder.interface(&iface);
        }
    }

    builder
        .build()
        .map_err(|e| format!("Не удалось создать HTTP-клиент: {e}"))
}

async fn fetch_subscription_body(url: &str) -> Result<String, String> {
    let client = build_direct_reqwest_client(20)?;
    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("Ошибка запроса подписки: {e}"))?;
    let status = resp.status();
    let body = resp
        .text()
        .await
        .map_err(|e| format!("Не удалось прочитать ответ подписки: {e}"))?;
    if !status.is_success() {
        return Err(format!("Сервер подписки вернул статус {status}"));
    }
    Ok(body)
}

#[tauri::command]
async fn check_ping(_address: String, _port: u16) -> Result<u64, String> {
    // Measure real network latency (TTFB) via an HTTP probe.
    // This avoids false 0-2ms results when TUN intercepts direct TCP connects to the server host.
    // Bind to the physical default interface on Linux so the probe bypasses kite0 (TUN).
    let mut builder = reqwest::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(5))
        .user_agent("Kite/0.1");
    #[cfg(target_os = "linux")]
    {
        if let Some(iface) = detect_default_interface_linux() {
            builder = builder.interface(&iface);
        }
    }
    let client = builder
        .build()
        .map_err(|e| format!("Не удалось создать HTTP-клиент для ping: {e}"))?;

    let started = std::time::Instant::now();
    let resp = client
        .get("http://cp.cloudflare.com/generate_204")
        .send()
        .await
        .map_err(|e| format!("Ошибка проверки задержки: {e}"))?;
    // Ensure headers are received (TTFB).
    let _status = resp.status();
    let elapsed = started.elapsed().as_millis() as u64;
    // Drain a small body to complete request cleanly.
    let _ = resp.bytes().await;
    Ok(elapsed)
}

fn emit_vpn_status(app: &tauri::AppHandle, connected: bool, server: Option<&Server>, mode: Option<&str>) {
    let payload = VpnStatusPayload {
        connected,
        server_id: server.map(|s| s.id.clone()),
        server_name: server.map(|s| s.name.clone()),
        mode: mode.map(|s| s.to_string()),
    };
    let _ = app.emit("vpn-status-changed", payload);
}

async fn current_vpn_snapshot(state: &SingBoxState) -> VpnStatusPayload {
    let guard = state.0.lock().await;
    let server = guard.active_server.clone();
    VpnStatusPayload {
        connected: server.is_some() && guard.child.is_some(),
        server_id: server.as_ref().map(|s| s.id.clone()),
        server_name: server.as_ref().map(|s| s.name.clone()),
        mode: guard.active_mode.clone(),
    }
}

fn resolve_singbox_binary() -> String {
    // Prefer absolute paths. If "sing-box" is ever configured as a bare name,
    // resolve it via PATH so getcap/setcap/spawn all target the same binary.
    let candidates = ["/usr/bin/sing-box", "/usr/local/bin/sing-box"];
    for c in candidates {
        if Path::new(c).is_file() {
            return c.to_string();
        }
    }

    // Fallback: resolve via `which`.
    if let Ok(out) = std::process::Command::new("which").arg("sing-box").output() {
        if out.status.success() {
            let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !p.is_empty() && Path::new(&p).is_absolute() {
                return p;
            }
        }
    }

    "/usr/bin/sing-box".to_string()
}

fn singbox_has_tun_capabilities() -> bool {
    // Check file capabilities for cap_net_admin on the actual sing-box binary.
    // IMPORTANT: use absolute path for getcap. Do NOT check /etc/polkit-1/rules.d/*
    // from the normal user: on Arch/CachyOS that directory is mode 700 and unreadable,
    // which would make the check always fail even after the rule was created.
    let bin = resolve_singbox_binary();
    let out = std::process::Command::new("/usr/bin/getcap")
        .arg(&bin)
        .output()
        .or_else(|_| std::process::Command::new("getcap").arg(&bin).output());

    match out {
        Ok(o) => {
            let stdout = String::from_utf8_lossy(&o.stdout).to_lowercase();
            let stderr = String::from_utf8_lossy(&o.stderr).to_lowercase();
            stdout.contains("cap_net_admin") || stderr.contains("cap_net_admin")
        }
        Err(_) => false,
    }
}

async fn refresh_all_subscriptions_core(app: &tauri::AppHandle) -> Result<StoreSnapshot, String> {
    let mut store = load_store(app)?;
    if store.subscriptions.is_empty() {
        return Ok(snapshot(store));
    }
    let subs: Vec<Subscription> = store.subscriptions.clone();
    let mut any_error: Option<String> = None;
    for sub in subs {
        let url = sub.url.clone();
        let name = sub.name.clone();
        let id = sub.id.clone();
        match fetch_subscription_body(&url).await {
            Ok(body) => {
                let decoded = maybe_decode_subscription_payload(&body);
                let parsed = parse_servers_from_text(&decoded, Some(&id), Some(&name));
                let servers = dedupe_servers(parsed);
                if let Some(idx) = store.subscriptions.iter().position(|s| s.id == id) {
                    if servers.is_empty() {
                        store.subscriptions[idx].last_error = Some("Не найдено поддерживаемых ссылок".to_string());
                        store.subscriptions[idx].updated_at = now_ts();
                        any_error = Some(format!("{}: не найдено ссылок", name));
                    } else {
                        store.servers.retain(|s| s.subscription_id.as_deref() != Some(&id));
                        store.subscriptions[idx].server_count = servers.len();
                        store.subscriptions[idx].updated_at = now_ts();
                        store.subscriptions[idx].last_error = None;
                        store.servers.extend(servers);
                    }
                }
            }
            Err(e) => {
                if let Some(idx) = store.subscriptions.iter().position(|s| s.id == id) {
                    store.subscriptions[idx].last_error = Some(e.clone());
                    any_error = Some(format!("{}: {}", name, e));
                }
            }
        }
    }
    // update counts
    for sub in &mut store.subscriptions {
        sub.server_count = store.servers.iter().filter(|s| s.subscription_id.as_deref() == Some(&sub.id)).count();
    }
    save_store(app, &store)?;
    let snap = snapshot(store);
    let _ = app.emit("store-updated", snap.clone());
    if let Some(e) = any_error {
        emit_log(app, "WARN", "app", format!("Обновление подписок завершено с ошибками: {e}"));
    } else {
        emit_log(app, "INFO", "app", "Подписки обновлены");
    }
    Ok(snap)
}

fn set_tray_tooltip(app: &tauri::AppHandle, connected: bool, server_name: Option<&str>) {
    if let Some(tray) = app.tray_by_id("main-tray") {
        let tip = if connected {
            format!("Kite — подключено{}", server_name.map(|n| format!(" · {}", short_server_name(n, 40))).unwrap_or_default())
        } else {
            "Kite — отключено".to_string()
        };
        let _ = tray.set_tooltip(Some(tip));
    }
}

async fn rebuild_tray_menu(app: &tauri::AppHandle) -> Result<(), String> {
    let store = load_store(app).unwrap_or_default();
    let routes = load_route_settings(app).unwrap_or_default();
    let settings = load_settings(app).unwrap_or_default();
    let state = app.state::<SingBoxState>().inner().clone();
    let vpn = current_vpn_snapshot(&state).await;

    let status_text = if vpn.connected {
        format!(
            "Подключено · {}",
            short_server_name(vpn.server_name.as_deref().unwrap_or("сервер"), 48)
        )
    } else {
        "Отключено".to_string()
    };

    let status_item = MenuItem::with_id(app, "status", &status_text, false, None::<&str>)
        .map_err(|e| e.to_string())?;
    let connect_label = if vpn.connected { "Отключиться" } else { "Подключиться" };
    let toggle_item = MenuItem::with_id(app, "toggle_connect", connect_label, true, None::<&str>)
        .map_err(|e| e.to_string())?;

    // Profile submenu
    let profile_label = format!(
        "Профиль: {}",
        short_server_name(vpn.server_name.as_deref().unwrap_or("не выбран"), 36)
    );
    let profile_sub = Submenu::with_id(app, "profile_menu", &profile_label, true)
        .map_err(|e| e.to_string())?;
    if store.servers.is_empty() {
        let empty = MenuItem::with_id(app, "profile_empty", "Нет серверов", false, None::<&str>)
            .map_err(|e| e.to_string())?;
        profile_sub.append(&empty).map_err(|e| e.to_string())?;
    } else {
        // Show a reasonable number to keep menu usable
        let max = 30usize;
        for server in store.servers.iter().take(max) {
            let label = format!("{} {}  ·  {}", server.flag, short_server_name(&server.name, 42), server.protocol);
            let checked = vpn.server_id.as_deref() == Some(&server.id);
            let item = CheckMenuItem::with_id(
                app,
                format!("profile:{}", server.id),
                &label,
                true,
                checked,
                None::<&str>,
            ).map_err(|e| e.to_string())?;
            profile_sub.append(&item).map_err(|e| e.to_string())?;
        }
        if store.servers.len() > max {
            let more = MenuItem::with_id(app, "profile_more", &format!("… и ещё {}", store.servers.len() - max), false, None::<&str>)
                .map_err(|e| e.to_string())?;
            profile_sub.append(&more).map_err(|e| e.to_string())?;
        }
    }

    // Routing submenu
    let routing_sub = Submenu::with_id(
        app,
        "routing_menu",
        &format!("Маршрутизация: {}", routing_label(&routes.mode)),
        true,
    ).map_err(|e| e.to_string())?;
    let routing_items = [
        ("route:all_proxy", "Весь трафик", RoutingMode::AllProxy),
        ("route:bypass_ru", "Обход РФ и локальных сетей", RoutingMode::BypassRu),
        ("route:only_list_proxy", "Только список через VPN", RoutingMode::OnlyListProxy),
    ];
    for (id, label, mode) in routing_items {
        let item = CheckMenuItem::with_id(app, id, label, true, routes.mode == mode, None::<&str>)
            .map_err(|e| e.to_string())?;
        routing_sub.append(&item).map_err(|e| e.to_string())?;
    }

    let sep1 = PredefinedMenuItem::separator(app).map_err(|e| e.to_string())?;
    let sep2 = PredefinedMenuItem::separator(app).map_err(|e| e.to_string())?;
    let sep3 = PredefinedMenuItem::separator(app).map_err(|e| e.to_string())?;

    let current_mode = vpn.mode.clone().unwrap_or_else(|| settings.last_mode.clone().unwrap_or_else(|| "system".to_string()));
    let system_proxy_item = CheckMenuItem::with_id(
        app,
        "mode:system",
        "Системный прокси",
        true,
        current_mode == "system",
        None::<&str>,
    ).map_err(|e| e.to_string())?;
    let tun_item = CheckMenuItem::with_id(
        app,
        "mode:tun",
        "Режим TUN",
        true,
        current_mode == "tun",
        None::<&str>,
    ).map_err(|e| e.to_string())?;

    let refresh_item = MenuItem::with_id(app, "refresh_subs", "Обновить подписки сейчас", true, None::<&str>)
        .map_err(|e| e.to_string())?;
    let show_item = MenuItem::with_id(app, "show", "Показать окно", true, None::<&str>)
        .map_err(|e| e.to_string())?;
    let quit_item = MenuItem::with_id(app, "quit", "Выход", true, None::<&str>)
        .map_err(|e| e.to_string())?;

    let menu = Menu::with_items(app, &[
        &status_item,
        &toggle_item,
        &sep1,
        &profile_sub,
        &routing_sub,
        &sep2,
        &system_proxy_item,
        &tun_item,
        &sep3,
        &refresh_item,
        &show_item,
        &quit_item,
    ]).map_err(|e| e.to_string())?;

    if let Some(tray) = app.tray_by_id("main-tray") {
        tray.set_menu(Some(menu)).map_err(|e| e.to_string())?;
        set_tray_tooltip(app, vpn.connected, vpn.server_name.as_deref());
    }
    Ok(())
}

async fn handle_tray_menu_event(app: &tauri::AppHandle, id: &str) {
    let state = app.state::<SingBoxState>().inner().clone();
    let tray_state = app.state::<TrayState>().inner().clone();

    match id {
        "show" => {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.show();
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
        }
        "quit" => {
            tray_state.request_exit();
            let app_handle = app.clone();
            // ExitRequested handler will stop sing-box and allow exit.
            app_handle.exit(0);
        }
        "toggle_connect" => {
            let vpn = current_vpn_snapshot(&state).await;
            if vpn.connected {
                let app_handle = app.clone();
                tauri::async_runtime::spawn(async move {
                    let _ = disconnect_vpn_internal(&app_handle, &state).await;
                    let _ = rebuild_tray_menu(&app_handle).await;
                });
            } else {
                let app_handle = app.clone();
                tauri::async_runtime::spawn(async move {
                    let _ = connect_last_or_first(&app_handle, &state).await;
                    let _ = rebuild_tray_menu(&app_handle).await;
                });
            }
        }
        "refresh_subs" => {
            let app_handle = app.clone();
            tauri::async_runtime::spawn(async move {
                match refresh_all_subscriptions_core(&app_handle).await {
                    Ok(_) => { let _ = rebuild_tray_menu(&app_handle).await; }
                    Err(e) => {
                        emit_log(&app_handle, "ERROR", "app", format!("Ошибка обновления подписок: {e}"));
                        let _ = rebuild_tray_menu(&app_handle).await;
                    }
                }
            });
        }
        _ if id.starts_with("profile:") => {
            let server_id = id.trim_start_matches("profile:").to_string();
            let app_handle = app.clone();
            tauri::async_runtime::spawn(async move {
                if let Err(e) = connect_server_by_id(&app_handle, &state, &server_id).await {
                    emit_log(&app_handle, "ERROR", "app", format!("Не удалось переключить сервер: {e}"));
                }
                let _ = rebuild_tray_menu(&app_handle).await;
            });
        }
        _ if id.starts_with("route:") => {
            let route = id.trim_start_matches("route:").to_string();
            let mode = match route.as_str() {
                "all_proxy" => RoutingMode::AllProxy,
                "bypass_ru" => RoutingMode::BypassRu,
                "only_list_proxy" => RoutingMode::OnlyListProxy,
                _ => return,
            };
            let app_handle = app.clone();
            tauri::async_runtime::spawn(async move {
                let mut settings = load_route_settings(&app_handle).unwrap_or_default();
                settings.mode = mode;
                if let Err(e) = save_route_settings(&app_handle, &settings) {
                    emit_log(&app_handle, "ERROR", "app", format!("Не удалось сохранить маршрут: {e}"));
                    return;
                }
                let _ = app_handle.emit("route-settings-changed", settings.clone());
                emit_log(&app_handle, "INFO", "app", "Режим маршрутизации изменён из трея");
                // restart if running
                let (active_server, active_mode) = {
                    let guard = state.0.lock().await;
                    (guard.active_server.clone(), guard.active_mode.clone())
                };
                if let (Some(server), Some(m)) = (active_server, active_mode) {
                    let _ = start_singbox(&app_handle, &state, &server, &m).await;
                }
                let _ = rebuild_tray_menu(&app_handle).await;
            });
        }
        _ if id.starts_with("mode:") => {
            let new_mode = id.trim_start_matches("mode:").to_string();
            if new_mode != "tun" && new_mode != "system" { return; }
            let app_handle = app.clone();
            tauri::async_runtime::spawn(async move {
                let mut app_settings = load_settings(&app_handle).unwrap_or_default();
                app_settings.last_mode = Some(new_mode.clone());
                let _ = save_settings_file(&app_handle, &app_settings);
                let (active_server, _active_mode) = {
                    let guard = state.0.lock().await;
                    (guard.active_server.clone(), guard.active_mode.clone())
                };
                if let Some(server) = active_server {
                    if let Err(e) = start_singbox(&app_handle, &state, &server, &new_mode).await {
                        emit_log(&app_handle, "ERROR", "app", format!("Не удалось переключить режим: {e}"));
                    }
                } else {
                    // just persist preference; no active connection
                    let _ = app_handle.emit("vpn-status-changed", VpnStatusPayload {
                        connected: false,
                        server_id: app_settings.last_server_id.clone(),
                        server_name: None,
                        mode: Some(new_mode),
                    });
                }
                let _ = rebuild_tray_menu(&app_handle).await;
            });
        }
        _ => {}
    }
}

async fn disconnect_vpn_internal(app: &tauri::AppHandle, state: &SingBoxState) -> Result<(), String> {
    terminate_child(state, app).await?;
    let mut guard = state.0.lock().await;
    guard.active_server = None;
    guard.active_mode = None;
    drop(guard);
    emit_vpn_status(app, false, None, load_settings(app).ok().and_then(|s| s.last_mode).as_deref());
    Ok(())
}

async fn connect_last_or_first(app: &tauri::AppHandle, state: &SingBoxState) -> Result<(), String> {
    let store = load_store(app)?;
    let settings = load_settings(app)?;
    let server = settings.last_server_id.as_ref()
        .and_then(|id| store.servers.iter().find(|s| &s.id == id).cloned())
        .or_else(|| store.servers.first().cloned())
        .ok_or_else(|| "Нет доступных серверов".to_string())?;
    let mode = settings.last_mode.clone().unwrap_or_else(|| "system".to_string());
    start_singbox(app, state, &server, &mode).await
}

async fn connect_server_by_id(app: &tauri::AppHandle, state: &SingBoxState, server_id: &str) -> Result<(), String> {
    let store = load_store(app)?;
    let server = store.servers.iter().find(|s| s.id == server_id).cloned()
        .ok_or_else(|| "Сервер не найден".to_string())?;
    let settings = load_settings(app)?;
    let mode = {
        let guard = state.0.lock().await;
        guard.active_mode.clone().or(settings.last_mode.clone()).unwrap_or_else(|| "system".to_string())
    };
    start_singbox(app, state, &server, &mode).await
}

async fn start_singbox(
    app: &tauri::AppHandle,
    state: &SingBoxState,
    server: &Server,
    mode: &str,
) -> Result<(), String> {
    let mode = mode.to_lowercase();
    if mode != "system" && mode != "tun" {
        return Err("Режим должен быть 'system' или 'tun'".to_string());
    }

    // Stop previous instance if any.
    terminate_child(state, app).await?;

    let settings = load_route_settings(app)?;
    let mut app_settings = load_settings(app)?;
    let config = build_singbox_config(server, &mode, &settings, &app_settings)?;
    let config_path = config_path_for(app)?;
    let config_text = serde_json::to_string_pretty(&config)
        .map_err(|e| format!("Не удалось сериализовать конфиг sing-box: {e}"))?;
    fs::write(&config_path, config_text)
        .map_err(|e| format!("Не удалось записать конфиг sing-box: {e}"))?;

    emit_log(app, "INFO", "app", format!("Запуск sing-box ({mode}) для {} ({}:{})", server.name, server.address, server.port));

    let mut used_pkexec = false;
    let mut pid_file: Option<PathBuf> = None;
    let singbox_bin = resolve_singbox_binary();

    let mut child = if mode == "tun" && !is_root() {
        if singbox_has_tun_capabilities() {
            emit_log(app, "INFO", "app", format!("cap_net_admin обнаружен у sing-box ({}) — запуск без pkexec", singbox_bin));
            let mut cmd = Command::new(&singbox_bin);
            cmd.arg("run")
                .arg("-c")
                .arg(&config_path)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            cmd.spawn().map_err(|e| format!("Не удалось запустить sing-box: {e}"))?
        } else {
            // pkexec is required to grant CAP_NET_ADMIN for TUN on Linux when caps are not set.
            emit_log(app, "WARN", "app", "cap_net_admin не найден — используется pkexec (fallback)");
            let pid_path = pid_file_path_for(app)?;
            let _ = fs::remove_file(&pid_path);
            let script = r#"echo $$ > "$3"; exec "$1" run -c "$2""#;
            let mut cmd = Command::new("pkexec");
            cmd.arg("sh")
                .arg("-c")
                .arg(script)
                .arg("throne-singbox")
                .arg(&singbox_bin)
                .arg(&config_path)
                .arg(&pid_path)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            used_pkexec = true;
            pid_file = Some(pid_path);
            cmd.spawn().map_err(|e| format!("Не удалось запустить sing-box через pkexec: {e}"))?
        }
    } else {
        let mut cmd = Command::new(&singbox_bin);
        cmd.arg("run")
            .arg("-c")
            .arg(&config_path)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        cmd.spawn().map_err(|e| format!("Не удалось запустить sing-box: {e}"))?
    };

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    if let Some(out) = stdout {
        spawn_log_reader(app.clone(), out, "sing-box");
    }
    if let Some(err) = stderr {
        spawn_log_reader(app.clone(), err, "sing-box");
    }

    let pid = child.id();
    emit_log(app, "INFO", "app", format!("sing-box запущен (pid: {})", pid.unwrap_or(0)));

    let app_for_wait = app.clone();
    let state_for_wait = state.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            let mut guard = state_for_wait.0.lock().await;
            let Some(child) = guard.child.as_mut() else {
                // Disconnected/cleared by another path.
                return;
            };
            match child.try_wait() {
                Ok(Some(status)) => {
                    let code = status.code().map(|c| c.to_string()).unwrap_or_else(|| "signal".to_string());
                    emit_log(&app_for_wait, "WARN", "app", format!("sing-box завершился (код: {code})"));
                    guard.child = None;
                    guard.used_pkexec = false;
                    guard.active_server = None;
                    guard.active_mode = None;
                    if let Some(pid_path) = guard.pid_file.take() {
                        let _ = fs::remove_file(pid_path);
                    }
                    let _ = guard.config_path.take();
                    emit_vpn_status(&app_for_wait, false, None, None);
                    let _ = app_for_wait.emit("singbox-exited", serde_json::json!({"exited": true}));
                    let app_for_tray = app_for_wait.clone();
                    tauri::async_runtime::spawn(async move { let _ = rebuild_tray_menu(&app_for_tray).await; });
                    return;
                }
                Ok(None) => {
                    // still running
                }
                Err(e) => {
                    emit_log(&app_for_wait, "ERROR", "app", format!("Ошибка ожидания процесса sing-box: {e}"));
                    guard.child = None;
                    guard.used_pkexec = false;
                    guard.active_server = None;
                    guard.active_mode = None;
                    if let Some(pid_path) = guard.pid_file.take() {
                        let _ = fs::remove_file(pid_path);
                    }
                    let _ = guard.config_path.take();
                    emit_vpn_status(&app_for_wait, false, None, None);
                    let _ = app_for_wait.emit("singbox-exited", serde_json::json!({"exited": true}));
                    let app_for_tray = app_for_wait.clone();
                    tauri::async_runtime::spawn(async move { let _ = rebuild_tray_menu(&app_for_tray).await; });
                    return;
                }
            }
        }
    });

    {
        let mut guard = state.0.lock().await;
        guard.child = Some(child);
        guard.config_path = Some(config_path);
        guard.pid_file = pid_file;
        guard.used_pkexec = used_pkexec;
        guard.active_server = Some(server.clone());
        guard.active_mode = Some(mode.clone());
    }

    app_settings.last_server_id = Some(server.id.clone());
    app_settings.last_mode = Some(mode.clone());
    let _ = save_settings_file(app, &app_settings);

    emit_vpn_status(app, true, Some(server), Some(&mode));
    let app_for_tray = app.clone();
    tauri::async_runtime::spawn(async move {
        let _ = rebuild_tray_menu(&app_for_tray).await;
    });
    Ok(())
}

#[tauri::command]
async fn connect_server(
    app: tauri::AppHandle,
    state: tauri::State<'_, SingBoxState>,
    server: Server,
    mode: String,
) -> Result<(), String> {
    start_singbox(&app, state.inner(), &server, &mode).await?;
    let _ = rebuild_tray_menu(&app).await;
    Ok(())
}

#[tauri::command]
async fn disconnect_server(app: tauri::AppHandle, state: tauri::State<'_, SingBoxState>) -> Result<(), String> {
    disconnect_vpn_internal(&app, state.inner()).await?;
    let _ = rebuild_tray_menu(&app).await;
    Ok(())
}

#[tauri::command]
fn get_route_settings(app: tauri::AppHandle) -> Result<RouteSettings, String> {
    load_route_settings(&app)
}

#[tauri::command]
async fn save_route_settings_cmd(
    app: tauri::AppHandle,
    state: tauri::State<'_, SingBoxState>,
    settings: RouteSettings,
) -> Result<RouteSettings, String> {
    let normalized = normalize_route_settings(settings);
    save_route_settings(&app, &normalized)?;
    emit_log(&app, "INFO", "app", "Настройки маршрутизации сохранены");
    let _ = app.emit("route-settings-changed", normalized.clone());

    // If VPN is already running, restart sing-box with the updated config automatically.
    let (active_server, active_mode) = {
        let guard = state.0.lock().await;
        (guard.active_server.clone(), guard.active_mode.clone())
    };
    if let (Some(server), Some(mode)) = (active_server, active_mode) {
        emit_log(&app, "INFO", "app", "Перезапуск sing-box для применения новых правил маршрутизации");
        start_singbox(&app, state.inner(), &server, &mode).await?;
    }
    let _ = rebuild_tray_menu(&app).await;
    Ok(normalized)
}

#[tauri::command]
fn get_settings(app: tauri::AppHandle) -> Result<AppSettings, String> {
    load_settings(&app)
}

#[tauri::command]
fn save_settings(app: tauri::AppHandle, mut settings: AppSettings) -> Result<AppSettings, String> {
    // sanitize
    settings.seed_color = normalize_hex_color(&settings.seed_color).unwrap_or_else(|| "#A8C7FA".to_string());
    if settings.mixed_port == 0 { settings.mixed_port = 2080; }
    save_settings_file(&app, &settings)?;
    Ok(settings)
}

#[tauri::command]
fn get_system_palette(app: tauri::AppHandle) -> Result<PalettePayload, String> {
    Ok(load_system_palette(&app))
}

#[tauri::command]
fn get_tun_capability_status() -> bool {
    singbox_has_tun_capabilities()
}

#[tauri::command]
async fn grant_tun_capabilities() -> Result<bool, String> {
    // One pkexec prompt: set cap_net_admin on sing-box AND install a polkit rule
    // allowing systemd-resolved D-Bus calls for wheel users without password prompts.
    // This is needed because sing-box (running as normal user with caps) talks to
    // org.freedesktop.resolve1 over D-Bus when systemd-resolved is active.
    //
    // IMPORTANT: pass the resolved absolute binary path to setcap (and later getcap),
    // and do NOT rely on reading /etc/polkit-1/rules.d from the normal user (mode 700).
    let bin = resolve_singbox_binary();
    let script = r#"set -e
BIN="$1"
if [ -z "$BIN" ] || [ ! -x "$BIN" ]; then
  echo "sing-box binary not found" >&2
  exit 1
fi
/usr/bin/setcap cap_net_admin,cap_net_bind_service=+ep "$BIN" 2>/dev/null || setcap cap_net_admin,cap_net_bind_service=+ep "$BIN"
mkdir -p /etc/polkit-1/rules.d
cat > /etc/polkit-1/rules.d/50-sing-box-resolved.rules <<'EOF'
polkit.addRule(function(action, subject) {
    if (action.id.indexOf("org.freedesktop.resolve1.") == 0 && subject.isInGroup("wheel")) {
        return polkit.Result.YES;
    }
});
EOF
chmod 0644 /etc/polkit-1/rules.d/50-sing-box-resolved.rules
"#;
    let status = Command::new("pkexec")
        .arg("sh")
        .arg("-c")
        .arg(script)
        .arg("kite-grant-tun")
        .arg(&bin)
        .status()
        .await
        .map_err(|e| format!("Не удалось запустить pkexec: {e}"))?;
    if !status.success() {
        return Err("Команда настройки прав TUN не выполнена (отказано или ошибка pkexec)".to_string());
    }
    // Verify via getcap on the same absolute path.
    Ok(singbox_has_tun_capabilities())
}

#[tauri::command]
async fn refresh_all_subscriptions(app: tauri::AppHandle) -> Result<StoreSnapshot, String> {
    let snap = refresh_all_subscriptions_core(&app).await?;
    let _ = rebuild_tray_menu(&app).await;
    Ok(snap)
}

fn emit_palette_event(app: &tauri::AppHandle) {
    let payload = load_system_palette(app);
    let _ = app.emit("theme-palette-updated", payload);
}

fn start_theme_watcher(app: tauri::AppHandle) {
    std::thread::spawn(move || {
        let (tx, rx) = std::sync::mpsc::channel::<notify::Result<Event>>();
        let mut watcher: RecommendedWatcher = match notify::recommended_watcher(tx) {
            Ok(w) => w,
            Err(e) => {
                emit_log(&app, "WARN", "app", format!("Не удалось запустить watcher темы: {e}"));
                return;
            }
        };

        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"));
        let config_dir = dirs::config_dir().unwrap_or_else(|| home.join(".config"));
        let mut watch_paths: Vec<PathBuf> = vec![];

        // Kite theme override and settings.
        if let Ok(base) = app_config_base(&app) {
            watch_paths.push(base);
        }
        // Noctalia state/settings and community palettes.
        watch_paths.push(home.join(".local/state/noctalia"));
        watch_paths.push(config_dir.join("noctalia"));
        // Noctalia-generated GTK themes (gtk.css imports noctalia.css, watch the dirs).
        watch_paths.push(config_dir.join("gtk-4.0"));
        watch_paths.push(config_dir.join("gtk-3.0"));
        // Noctalia-generated Kitty theme.
        watch_paths.push(config_dir.join("kitty/themes"));
        watch_paths.push(config_dir.join("kitty/kitty.conf"));
        // Legacy pywal fallback.
        watch_paths.push(home.join(".cache/wal"));

        for path in &watch_paths {
            if path.exists() {
                let mode = if path.is_dir() {
                    RecursiveMode::Recursive
                } else {
                    RecursiveMode::NonRecursive
                };
                let _ = watcher.watch(path, mode);
            }
        }

        // Poll as a fallback for atomic file replacements and files created after startup.
        let app_poll = app.clone();
        tauri::async_runtime::spawn(async move {
            let mut last = String::new();
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                let payload = load_system_palette(&app_poll);
                let sig = serde_json::to_string(&payload).unwrap_or_default();
                if sig != last {
                    last = sig;
                    let _ = app_poll.emit("theme-palette-updated", payload);
                }
            }
        });

        while let Ok(event) = rx.recv() {
            if event.is_err() {
                continue;
            }
            // Noctalia updates several files at once; coalesce the burst into one refresh.
            std::thread::sleep(std::time::Duration::from_millis(120));
            while rx.try_recv().is_ok() {}
            emit_palette_event(&app);
        }
    });
}

#[tauri::command]
fn get_store(app: tauri::AppHandle) -> Result<StoreSnapshot, String> {
    let store = load_store(&app)?;
    Ok(snapshot(store))
}

#[tauri::command]
async fn add_subscription(app: tauri::AppHandle, name: String, url: String) -> Result<StoreSnapshot, String> {
    let name = name.trim().to_string();
    let url = url.trim().to_string();
    if name.is_empty() {
        return Err("Название подписки не может быть пустым".to_string());
    }
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err("URL подписки должен начинаться с http:// или https://".to_string());
    }

    let body = fetch_subscription_body(&url).await?;
    let decoded = maybe_decode_subscription_payload(&body);
    let sub_id = Uuid::new_v4().to_string();
    let parsed = parse_servers_from_text(&decoded, Some(&sub_id), Some(&name));
    let servers = dedupe_servers(parsed);
    if servers.is_empty() {
        return Err("В подписке не найдено поддерживаемых ссылок (vless/vmess/trojan/ss)".to_string());
    }

    let mut store = load_store(&app)?;
    let now = now_ts();
    let subscription = Subscription {
        id: sub_id.clone(),
        name,
        url,
        created_at: now,
        updated_at: now,
        server_count: servers.len(),
        last_error: None,
    };
    // Replace servers from same URL's previous? no, new subscription.
    store.subscriptions.push(subscription);
    store.servers.extend(servers);
    save_store(&app, &store)?;
    let _ = rebuild_tray_menu(&app).await;
    Ok(snapshot(store))
}

#[tauri::command]
async fn refresh_subscription(app: tauri::AppHandle, id: String) -> Result<StoreSnapshot, String> {
    let mut store = load_store(&app)?;
    let idx = store
        .subscriptions
        .iter()
        .position(|s| s.id == id)
        .ok_or_else(|| "Подписка не найдена".to_string())?;
    let url = store.subscriptions[idx].url.clone();
    let name = store.subscriptions[idx].name.clone();

    let result = fetch_subscription_body(&url).await;
    match result {
        Ok(body) => {
            let decoded = maybe_decode_subscription_payload(&body);
            let parsed = parse_servers_from_text(&decoded, Some(&id), Some(&name));
            let servers = dedupe_servers(parsed);
            if servers.is_empty() {
                store.subscriptions[idx].last_error = Some("Не найдено поддерживаемых ссылок".to_string());
                store.subscriptions[idx].updated_at = now_ts();
                save_store(&app, &store)?;
                return Err("В подписке не найдено поддерживаемых ссылок (vless/vmess/trojan/ss)".to_string());
            }
            store.servers.retain(|s| s.subscription_id.as_deref() != Some(&id));
            store.subscriptions[idx].server_count = servers.len();
            store.subscriptions[idx].updated_at = now_ts();
            store.subscriptions[idx].last_error = None;
            store.servers.extend(servers);
            save_store(&app, &store)?;
            let _ = rebuild_tray_menu(&app).await;
            Ok(snapshot(store))
        }
        Err(e) => {
            store.subscriptions[idx].last_error = Some(e.clone());
            // keep old servers, but persist error
            let _ = save_store(&app, &store);
            Err(e)
        }
    }
}

#[tauri::command]
async fn remove_subscription(app: tauri::AppHandle, id: String) -> Result<StoreSnapshot, String> {
    let mut store = load_store(&app)?;
    let before = store.subscriptions.len();
    store.subscriptions.retain(|s| s.id != id);
    if store.subscriptions.len() == before {
        return Err("Подписка не найдена".to_string());
    }
    store.servers.retain(|s| s.subscription_id.as_deref() != Some(&id));
    save_store(&app, &store)?;
    let _ = rebuild_tray_menu(&app).await;
    Ok(snapshot(store))
}

#[tauri::command]
async fn import_link(app: tauri::AppHandle, link: String, name: Option<String>) -> Result<StoreSnapshot, String> {
    let link = link.trim().to_string();
    if link.is_empty() {
        return Err("Ссылка пустая".to_string());
    }
    // allow multiple links in clipboard
    let parsed = parse_servers_from_text(&link, None, name.as_deref());
    let mut servers = dedupe_servers(parsed);
    if servers.is_empty() {
        // maybe a single line without newline extraction issues
        if let Some(server) = parse_uri_line(&link, None, name.as_deref()) {
            servers.push(server);
        }
    }
    if servers.is_empty() {
        return Err("Не удалось распознать ссылку. Поддерживаются: vless://, vmess://, trojan://, ss://".to_string());
    }
    let mut store = load_store(&app)?;
    // avoid duplicates by uri
    let existing: std::collections::HashSet<String> = store.servers.iter().map(|s| s.uri.clone()).collect();
    let mut added = 0usize;
    for mut s in servers {
        if existing.contains(&s.uri) {
            continue;
        }
        // mark as manual source
        s.subscription_name = Some("Импорт вручную".to_string());
        store.servers.push(s);
        added += 1;
    }
    if added == 0 {
        return Err("Эти серверы уже есть в списке".to_string());
    }
    save_store(&app, &store)?;
    let _ = rebuild_tray_menu(&app).await;
    Ok(snapshot(store))
}

#[tauri::command]
async fn remove_server(app: tauri::AppHandle, id: String) -> Result<StoreSnapshot, String> {
    let mut store = load_store(&app)?;
    let before = store.servers.len();
    store.servers.retain(|s| s.id != id);
    if store.servers.len() == before {
        return Err("Сервер не найден".to_string());
    }
    // update counts
    for sub in &mut store.subscriptions {
        sub.server_count = store.servers.iter().filter(|s| s.subscription_id.as_deref() == Some(&sub.id)).count();
    }
    save_store(&app, &store)?;
    let _ = rebuild_tray_menu(&app).await;
    Ok(snapshot(store))
}

fn start_subscription_auto_update(app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(3 * 60 * 60));
        // first tick completes immediately; skip it so we don't refresh right on startup
        interval.tick().await;
        loop {
            interval.tick().await;
            let settings = load_settings(&app).unwrap_or_default();
            if !settings.auto_update_subscriptions {
                continue;
            }
            emit_log(&app, "INFO", "app", "Фоновое обновление подписок (раз в 3 часа)...");
            match refresh_all_subscriptions_core(&app).await {
                Ok(_) => { let _ = rebuild_tray_menu(&app).await; }
                Err(e) => {
                    emit_log(&app, "ERROR", "app", format!("Фоновое обновление подписок не удалось: {e}"));
                    let _ = rebuild_tray_menu(&app).await;
                }
            }
        }
    });
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .manage(SingBoxState::default())
        .manage(TrayState::default())
        .setup(|app| {
            start_theme_watcher(app.handle().clone());
            start_subscription_auto_update(app.handle().clone());

            let status = MenuItem::with_id(app, "status", "Отключено", false, None::<&str>)?;
            let toggle = MenuItem::with_id(app, "toggle_connect", "Подключиться", true, None::<&str>)?;
            let sep1 = PredefinedMenuItem::separator(app)?;
            let show = MenuItem::with_id(app, "show", "Показать окно", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Выход", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&status, &toggle, &sep1, &show, &quit])?;

            let tray_icon = tauri::image::Image::from_bytes(include_bytes!("../icons/tray-icon.png"))
                .expect("failed to load tray icon");

            TrayIconBuilder::with_id("main-tray")
                .icon(tray_icon)
                .tooltip("Kite — отключено")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| {
                    let id = event.id.as_ref().to_string();
                    let app_handle = app.clone();
                    tauri::async_runtime::spawn(async move {
                        handle_tray_menu_event(&app_handle, &id).await;
                    });
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        let app = tray.app_handle();
                        if let Some(window) = app.get_webview_window("main") {
                            let _ = window.show();
                            let _ = window.unminimize();
                            let _ = window.set_focus();
                        }
                    }
                })
                .build(app)?;

            // Build full dynamic menu after window/app state is ready.
            let app_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let _ = rebuild_tray_menu(&app_handle).await;
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            check_ping,
            get_store,
            add_subscription,
            refresh_subscription,
            refresh_all_subscriptions,
            remove_subscription,
            import_link,
            remove_server,
            connect_server,
            disconnect_server,
            get_route_settings,
            save_route_settings_cmd,
            get_settings,
            save_settings,
            get_system_palette,
            get_tun_capability_status,
            grant_tun_capabilities
        ])
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app_handle, event| {
            if let tauri::RunEvent::ExitRequested { api, code, .. } = &event {
                let tray_state = app_handle.state::<TrayState>().inner().clone();
                if !tray_state.is_exit_allowed() {
                    // Prevent app exit when the last window is hidden to tray (Linux/WebKitGTK behavior).
                    api.prevent_exit();
                    return;
                }
                // Explicit exit requested (tray "Выход") - ensure sing-box is stopped.
                let state = app_handle.state::<SingBoxState>().inner().clone();
                let app = app_handle.clone();
                tauri::async_runtime::block_on(async move {
                    let _ = terminate_child(&state, &app).await;
                });
                // allow exit to proceed
                let _ = code;
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_modern_singbox_config_without_legacy_sniff_fields() {
        let server = Server {
            id: "1".into(),
            name: "NL".into(),
            uri: "vless://11111111-1111-1111-1111-111111111111@example.com:443?security=reality&sni=example.com&fp=chrome&pbk=pubkey&sid=abcd&type=tcp&flow=xtls-rprx-vision#NL".into(),
            protocol: "VLESS".into(),
            address: "example.com".into(),
            port: 443,
            host: Some("example.com".into()),
            region: "NL".into(),
            flag: "🇳🇱".into(),
            subscription_id: None,
            subscription_name: None,
        };

        let settings = RouteSettings {
            mode: RoutingMode::BypassRu,
            bypass_private: true,
            block_quic: false,
            direct_rules: vec![],
            proxy_rules: vec![],
            block_rules: vec![],
        };

        let app_settings = AppSettings::default();
        let cfg = build_singbox_config(&server, "tun", &settings, &app_settings).expect("config");
        let inbound = &cfg["inbounds"][0];
        assert!(inbound.get("sniff").is_none());
        assert!(inbound.get("sniff_override_destination").is_none());
        assert_eq!(inbound["mtu"], 1400);
        assert_eq!(inbound["stack"], "gvisor");
        assert_eq!(inbound["auto_route"], true);
        assert_eq!(inbound["strict_route"], true);
        assert_eq!(inbound["address"], serde_json::json!(["172.19.0.1/30"]));

        let rules = cfg["route"]["rules"].as_array().unwrap();
        assert_eq!(rules[0]["action"], "sniff");
        assert_eq!(rules[1]["protocol"], "dns");
        assert_eq!(rules[1]["action"], "hijack-dns");
        assert_eq!(rules[2]["ip_is_private"], true);
        assert_eq!(rules[2]["outbound"], "direct");
        // bypass RU rule
        assert_eq!(rules[3]["domain_suffix"], serde_json::json!([".ru", ".su", ".xn--p1ai", ".рф"]));
        assert_eq!(rules[3]["outbound"], "direct");

        let dns_servers = cfg["dns"]["servers"].as_array().unwrap();
        assert_eq!(dns_servers[0]["type"], "udp");
        assert_eq!(dns_servers[0]["tag"], "dns-remote");
        assert_eq!(dns_servers[0]["server"], "1.1.1.1");
        assert_eq!(dns_servers[0]["detour"], "proxy");
        assert_eq!(dns_servers[1]["type"], "udp");
        assert_eq!(dns_servers[1]["tag"], "dns-local");
        assert_eq!(dns_servers[1]["server"], "8.8.8.8");
        assert!(dns_servers[0].get("address").is_none());

        assert_eq!(cfg["route"]["default_domain_resolver"], "dns-local");
        assert_eq!(cfg["route"]["auto_detect_interface"], true);
        assert_eq!(cfg["route"]["final"], "proxy");
    }

    #[test]
    fn builds_only_list_proxy_mode() {
        let server = Server {
            id: "1".into(),
            name: "NL".into(),
            uri: "vless://11111111-1111-1111-1111-111111111111@example.com:443#NL".into(),
            protocol: "VLESS".into(),
            address: "example.com".into(),
            port: 443,
            host: Some("example.com".into()),
            region: "NL".into(),
            flag: "🇳🇱".into(),
            subscription_id: None,
            subscription_name: None,
        };
        let settings = RouteSettings {
            mode: RoutingMode::OnlyListProxy,
            bypass_private: true,
            block_quic: true,
            direct_rules: vec!["example.local".into()],
            proxy_rules: vec!["youtube.com".into(), "1.2.3.4/32".into()],
            block_rules: vec!["ads.example".into()],
        };
        let app_settings = AppSettings::default();
        let cfg = build_singbox_config(&server, "system", &settings, &app_settings).expect("config");
        let rules = cfg["route"]["rules"].as_array().unwrap();
        assert_eq!(rules[0]["action"], "sniff");
        // no hijack-dns in system mode
        assert_eq!(rules[1]["protocol"], "quic");
        assert_eq!(rules[1]["action"], "reject");
        assert_eq!(rules[2]["ip_is_private"], true);
        // block/direct/proxy custom rules
        assert_eq!(rules[3]["outbound"], "block");
        assert_eq!(rules[4]["outbound"], "direct");
        assert_eq!(rules[5]["outbound"], "proxy");
        assert_eq!(cfg["route"]["final"], "direct");
    }

    #[test]
    fn parses_vless_link_with_fragment() {
        let link = "vless://uuid-123@nl.example.com:443?security=reality&sni=example.com#%F0%9F%87%B3%F0%9F%87%B1%20Amsterdam%20Fast";
        let server = parse_vless(link, Some("sub1"), Some("Demo")).expect("vless parsed");
        assert_eq!(server.protocol, "VLESS");
        assert_eq!(server.address, "nl.example.com");
        assert_eq!(server.port, 443);
        assert!(server.name.contains("Amsterdam"));
        assert_eq!(server.region, "NL");
        assert_eq!(server.flag, "🇳🇱");
        assert_eq!(server.subscription_id.as_deref(), Some("sub1"));
    }

    #[test]
    fn parses_vmess_base64_link() {
        let json = r#"{"v":"2","ps":"Tokyo Node","add":"jp.example.com","port":"8443","id":"uuid","aid":"0","net":"ws","type":"none","host":"","path":"/","tls":"tls"}"#;
        let encoded = STANDARD.encode(json);
        let link = format!("vmess://{encoded}");
        let server = parse_vmess(&link, None, None).expect("vmess parsed");
        assert_eq!(server.protocol, "VMESS");
        assert_eq!(server.address, "jp.example.com");
        assert_eq!(server.port, 8443);
        assert_eq!(server.name, "Tokyo Node");
        assert_eq!(server.region, "JP");
    }

    #[test]
    fn parses_ss_sip002_link() {
        let userinfo = STANDARD.encode("aes-256-gcm:password");
        let link = format!("ss://{userinfo}@us.example.com:8388#New%20York");
        let server = parse_ss(&link, None, None).expect("ss parsed");
        assert_eq!(server.protocol, "SS");
        assert_eq!(server.address, "us.example.com");
        assert_eq!(server.port, 8388);
        assert_eq!(server.name, "New York");
        assert_eq!(server.region, "US");
    }

    #[test]
    fn parses_base64_subscription_payload() {
        let body = "trojan://pass@fi.example.com:443#Helsinki\nvless://uuid@de.example.com:443#Frankfurt";
        let encoded = STANDARD.encode(body);
        let decoded = maybe_decode_subscription_payload(&encoded);
        let servers = parse_servers_from_text(&decoded, Some("sub"), Some("Test"));
        assert_eq!(servers.len(), 2);
        assert_eq!(servers[0].protocol, "TROJAN");
        assert_eq!(servers[0].region, "FI");
        assert_eq!(servers[1].protocol, "VLESS");
        assert_eq!(servers[1].region, "DE");
    }

    #[test]
    fn detects_plain_payload_without_base64() {
        let body = "vless://uuid@se.example.com:443#Stockholm";
        let decoded = maybe_decode_subscription_payload(body);
        assert!(decoded.contains("vless://"));
    }

    #[test]
    fn parses_noctalia_theme_section_only() {
        let data = r#"
config_version = 20
[theme]
mode = "dark"
source = "community"
community_palette = "Oxocarbon"
builtin = "Catppuccin"

[theme.templates]
builtin_ids = [ "gtk3", "gtk4", "kitty" ]

[widget.clock]
source = "not-theme"
"#;
        let config = parse_noctalia_theme_config_data(data);
        assert_eq!(config.mode.as_deref(), Some("dark"));
        assert_eq!(config.source.as_deref(), Some("community"));
        assert_eq!(config.community_palette.as_deref(), Some("Oxocarbon"));
        assert_eq!(config.builtin.as_deref(), Some("Catppuccin"));
    }

    #[test]
    fn extracts_material_roles_from_noctalia_gtk_css() {
        let css = r#"
@define-color accent_color #ffffff;
@define-color accent_bg_color #ffffff;
@define-color accent_fg_color #1b1b1b;
@define-color window_bg_color #131313;
@define-color window_fg_color #e2e2e2;
@define-color card_bg_color #1f1f1f;
@define-color error_bg_color #ffb4ab;
:root {
    --success-bg-color: #474747;
    --success-fg-color: #e2e2e2;
}
"#;
        let roles = gtk_roles_from_css(css);
        assert_eq!(roles.get("primary").map(String::as_str), Some("#FFFFFF"));
        assert_eq!(roles.get("on-primary").map(String::as_str), Some("#1B1B1B"));
        assert_eq!(roles.get("surface").map(String::as_str), Some("#131313"));
        assert_eq!(roles.get("on-surface").map(String::as_str), Some("#E2E2E2"));
        assert_eq!(roles.get("surface-container").map(String::as_str), Some("#1F1F1F"));
        assert_eq!(roles.get("error").map(String::as_str), Some("#FFB4AB"));
        assert_eq!(roles.get("success-container").map(String::as_str), Some("#474747"));
    }

    #[test]
    fn parses_noctalia_community_palette_schema() {
        let value: serde_json::Value = serde_json::from_str(
            r##"{
                "version": 2,
                "dark": { "primary": "#33b1ff", "surface": "#161616", "on_surface": "#f2f4f8" },
                "light": { "primary": "#0f62fe", "surface": "#f2f4f8", "on_surface": "#161616" }
            }"##,
        )
        .unwrap();
        let payload = parse_kite_theme_json_value(&value).expect("community palette");
        assert_eq!(
            payload.dark.as_ref().and_then(|m| m.get("primary")).map(String::as_str),
            Some("#33B1FF")
        );
        assert_eq!(
            payload.dark.as_ref().and_then(|m| m.get("surface")).map(String::as_str),
            Some("#161616")
        );
        assert_eq!(
            payload.light.as_ref().and_then(|m| m.get("primary")).map(String::as_str),
            Some("#0F62FE")
        );
    }

    #[test]
    fn reads_css_import_targets() {
        assert_eq!(
            import_target(r#"@import url("noctalia.css");"#).as_deref(),
            Some("noctalia.css")
        );
        assert_eq!(
            import_target("@import 'colors.css';").as_deref(),
            Some("colors.css")
        );
        assert_eq!(import_target("@define-color accent_bg_color #ffffff;"), None);
    }
}
