//! User-owned UI customization layer stored outside the signed app bundle.
//!
//! Files live under `~/.agent-doctor/custom/`:
//! - `manifest.json`       — active user customization (appearance, layout, copy overrides)
//! - `baseline.json`       — last accepted official defaults (needed for 3-way merge)
//! - `intent.json`         — log of what the user asked to customize and why
//! - `pending_update.json` — staged conflicts when a new app version overlaps user edits
//! - `snapshots/`          — automatic backups before every write for one-click undo

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::adapters::util::home_join;

pub const UI_CUSTOM_SCHEMA_VERSION: u32 = 1;
const MAX_SNAPSHOTS: usize = 10;
const MAX_INTENTS: usize = 50;
const MAX_COPY_ENTRIES: usize = 200;
const MAX_COPY_VALUE_CHARS: usize = 200;

/// Color tokens for either light or dark theme.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemePalette {
    pub bg: Option<String>,
    pub panel: Option<String>,
    pub side_bg: Option<String>,
    pub composer_bg: Option<String>,
    pub text: Option<String>,
    pub muted: Option<String>,
    pub accent: Option<String>,
    pub user_bubble: Option<String>,
}

/// Appearance tokens shared across themes.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppearanceTokens {
    pub light: ThemePalette,
    pub dark: ThemePalette,
    /// Border radius in px (0..=24).
    pub radius_px: Option<u16>,
    /// Font scale multiplier (0.85..=1.25).
    pub font_scale: Option<f32>,
}

/// Explicit, safe layout switches.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LayoutPrefs {
    /// Sidebar width in px (180..=360).
    pub side_width_px: Option<u16>,
    /// Max content column width in px (760..=1400).
    pub content_width_px: Option<u16>,
    /// Spacing density: "compact" | "comfortable" | "spacious".
    pub density: Option<String>,
}

/// One settings sidebar section (nav button).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SettingsNavEntry {
    pub visible: bool,
    /// Lower sorts first. Gaps are fine.
    pub order: u16,
}

impl Default for SettingsNavEntry {
    fn default() -> Self {
        Self {
            visible: true,
            order: 100,
        }
    }
}

/// One settings row inside a panel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SettingsItemEntry {
    pub visible: bool,
    pub order: u16,
}

impl Default for SettingsItemEntry {
    fn default() -> Self {
        Self {
            visible: true,
            order: 100,
        }
    }
}

/// Declarative settings shell: which nav sections / rows show, and in what order.
/// Unknown ids are dropped on sanitize. Empty maps mean "use built-in catalog defaults"
/// on the renderer; official baselines fill every known id.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SettingsShellPrefs {
    pub nav: BTreeMap<String, SettingsNavEntry>,
    pub items: BTreeMap<String, SettingsItemEntry>,
}

/// Ids the renderer and Agent Doctor understand. Anything else is ignored.
pub const KNOWN_SETTINGS_NAV_IDS: &[&str] = &[
    "appearance",
    "conversation",
    "phrases",
    "control",
    "phone",
    "language",
    "archive",
    "feedback",
    "about",
];

pub const KNOWN_SETTINGS_ITEM_IDS: &[&str] = &[
    "theme",
    "island",
    "island_idle",
    "read_comfort",
    "custom_shell",
    "voice",
    "enter_send",
    "phrases",
    "phrases_list",
    "import_chat",
    "archived",
    "read_image",
    "auto_approve",
    "knowledge_sync",
    "computer",
    "browser",
    "phone_qr",
    "phone_channel",
    "phone_transcript",
    "language",
    "about_version",
    "feedback",
];

/// Official filled-in settings shell (every known id visible, stable order).
pub fn official_settings_shell() -> SettingsShellPrefs {
    let mut nav = BTreeMap::new();
    for (i, id) in KNOWN_SETTINGS_NAV_IDS.iter().enumerate() {
        nav.insert(
            (*id).to_string(),
            SettingsNavEntry {
                visible: true,
                order: ((i + 1) * 10) as u16,
            },
        );
    }
    let mut items = BTreeMap::new();
    for (i, id) in KNOWN_SETTINGS_ITEM_IDS.iter().enumerate() {
        items.insert(
            (*id).to_string(),
            SettingsItemEntry {
                visible: true,
                order: ((i + 1) * 10) as u16,
            },
        );
    }
    SettingsShellPrefs { nav, items }
}

/// Active customization manifest (also used as the shape of official baselines).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiCustomization {
    pub schema_version: u32,
    pub base_app_version: String,
    pub appearance: AppearanceTokens,
    pub layout: LayoutPrefs,
    pub settings: SettingsShellPrefs,
    pub copy_zh: BTreeMap<String, String>,
    pub copy_en: BTreeMap<String, String>,
}

impl Default for UiCustomization {
    fn default() -> Self {
        Self {
            schema_version: UI_CUSTOM_SCHEMA_VERSION,
            base_app_version: String::new(),
            appearance: AppearanceTokens::default(),
            layout: LayoutPrefs::default(),
            settings: SettingsShellPrefs::default(),
            copy_zh: BTreeMap::new(),
            copy_en: BTreeMap::new(),
        }
    }
}

/// One recorded user customization intent so future version upgrades know *why*
/// a field was changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomIntent {
    pub timestamp_ms: u64,
    pub app_version: String,
    pub user_prompt: String,
    pub summary: String,
    pub changed_fields: Vec<String>,
}

/// One field where both the user and the new official release changed the value
/// compared to the last accepted baseline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldConflict {
    pub field: String,
    pub base_value: String,
    pub user_value: String,
    pub incoming_value: String,
}

/// Staged upgrade state persisted until the user chooses how to resolve conflicts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PendingUiUpdate {
    pub from_version: String,
    pub to_version: String,
    pub baseline: UiCustomization,
    pub user: UiCustomization,
    pub incoming: UiCustomization,
    /// Non-conflicting automatic merge result (user wins on conflicts by default).
    pub auto_merged: UiCustomization,
    pub conflicts: Vec<FieldConflict>,
    /// Optional draft proposed by the built-in agent.
    #[serde(default)]
    pub agent_draft: Option<UiCustomization>,
    #[serde(default)]
    pub agent_summary: Option<String>,
}

/// Full state returned to the desktop frontend.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiCustomState {
    pub active: UiCustomization,
    pub has_customization: bool,
    pub intents: Vec<CustomIntent>,
    pub undo_count: usize,
    pub pending_update: Option<PendingUiUpdate>,
    /// Non-empty when a corrupted file was automatically recovered to official defaults.
    pub recovery_notice: Option<String>,
}

/// Default root directory: `~/.agent-doctor/custom`.
pub fn default_ui_custom_dir() -> PathBuf {
    home_join(".agent-doctor/custom")
}

fn manifest_path(root: &Path) -> PathBuf {
    root.join("manifest.json")
}

fn baseline_path(root: &Path) -> PathBuf {
    root.join("baseline.json")
}

fn intent_path(root: &Path) -> PathBuf {
    root.join("intent.json")
}

fn pending_path(root: &Path) -> PathBuf {
    root.join("pending_update.json")
}

fn snapshots_dir(root: &Path) -> PathBuf {
    root.join("snapshots")
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Validate a CSS color token to block CSS injection (`;`, `}`, `url(`, etc.).
pub fn is_safe_css_color(raw: &str) -> bool {
    let s = raw.trim();
    if s.is_empty() || s.len() > 64 {
        return false;
    }
    let lower = s.to_ascii_lowercase();
    if lower.contains(';')
        || lower.contains('{')
        || lower.contains('}')
        || lower.contains("url(")
        || lower.contains("expression(")
        || lower.contains("import")
        || lower.contains('\\')
    {
        return false;
    }
    if let Some(hex) = s.strip_prefix('#') {
        return matches!(hex.len(), 3 | 4 | 6 | 8) && hex.chars().all(|c| c.is_ascii_hexdigit());
    }
    if (lower.starts_with("rgb(")
        || lower.starts_with("rgba(")
        || lower.starts_with("hsl(")
        || lower.starts_with("hsla("))
        && s.ends_with(')')
    {
        return s.chars().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '(' | ')' | ',' | '.' | '%' | ' ' | '/')
        });
    }
    false
}

fn sanitize_color(opt: &Option<String>) -> Option<String> {
    opt.as_deref()
        .map(str::trim)
        .filter(|s| is_safe_css_color(s))
        .map(str::to_string)
}

fn sanitize_palette(p: &ThemePalette) -> ThemePalette {
    ThemePalette {
        bg: sanitize_color(&p.bg),
        panel: sanitize_color(&p.panel),
        side_bg: sanitize_color(&p.side_bg),
        composer_bg: sanitize_color(&p.composer_bg),
        text: sanitize_color(&p.text),
        muted: sanitize_color(&p.muted),
        accent: sanitize_color(&p.accent),
        user_bubble: sanitize_color(&p.user_bubble),
    }
}

fn sanitize_copy_map(map: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for (k, v) in map {
        if out.len() >= MAX_COPY_ENTRIES {
            break;
        }
        let key = k.trim();
        let val = v.trim();
        if key.is_empty()
            || key.len() > 80
            || !key
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        {
            continue;
        }
        if val.is_empty() {
            continue;
        }
        let truncated: String = val.chars().take(MAX_COPY_VALUE_CHARS).collect();
        out.insert(key.to_string(), truncated);
    }
    out
}

fn sanitize_settings_shell(input: &SettingsShellPrefs) -> SettingsShellPrefs {
    let mut nav = BTreeMap::new();
    for (id, entry) in &input.nav {
        let key = id.trim();
        if !KNOWN_SETTINGS_NAV_IDS.contains(&key) {
            continue;
        }
        nav.insert(
            key.to_string(),
            SettingsNavEntry {
                visible: entry.visible,
                order: entry.order.min(10_000),
            },
        );
    }
    // Never lock the user out of Settings: appearance must stay reachable.
    if !nav.is_empty() && nav.values().all(|e| !e.visible) {
        if let Some(appearance) = nav.get_mut("appearance") {
            appearance.visible = true;
        } else {
            nav.insert(
                "appearance".into(),
                SettingsNavEntry {
                    visible: true,
                    order: 10,
                },
            );
        }
    }

    let mut items = BTreeMap::new();
    for (id, entry) in &input.items {
        let key = id.trim();
        if !KNOWN_SETTINGS_ITEM_IDS.contains(&key) {
            continue;
        }
        items.insert(
            key.to_string(),
            SettingsItemEntry {
                visible: entry.visible,
                order: entry.order.min(10_000),
            },
        );
    }
    // Keep the customization recovery controls reachable whenever listed.
    if let Some(custom) = items.get_mut("custom_shell") {
        custom.visible = true;
    }

    SettingsShellPrefs { nav, items }
}

/// Sanitize and clamp all fields so broken or malicious input can never lock out the UI.
pub fn sanitize_customization(input: &UiCustomization) -> UiCustomization {
    let density = input
        .layout
        .density
        .as_deref()
        .map(str::trim)
        .filter(|d| matches!(*d, "compact" | "comfortable" | "spacious"))
        .map(str::to_string);

    let radius_px = input.appearance.radius_px.map(|v| v.min(24));
    let font_scale = input
        .appearance
        .font_scale
        .filter(|v| v.is_finite())
        .map(|v| (v.clamp(0.85, 1.25) * 100.0).round() / 100.0);

    UiCustomization {
        schema_version: UI_CUSTOM_SCHEMA_VERSION,
        base_app_version: input.base_app_version.trim().to_string(),
        appearance: AppearanceTokens {
            light: sanitize_palette(&input.appearance.light),
            dark: sanitize_palette(&input.appearance.dark),
            radius_px,
            font_scale,
        },
        layout: LayoutPrefs {
            side_width_px: input.layout.side_width_px.map(|v| v.clamp(180, 360)),
            content_width_px: input.layout.content_width_px.map(|v| v.clamp(760, 1400)),
            density,
        },
        settings: sanitize_settings_shell(&input.settings),
        copy_zh: sanitize_copy_map(&input.copy_zh),
        copy_en: sanitize_copy_map(&input.copy_en),
    }
}

/// True when `active` differs from `official` on at least one customizable field.
pub fn differs_from_official(active: &UiCustomization, official: &UiCustomization) -> bool {
    active.appearance != official.appearance
        || active.layout != official.layout
        || active.settings != official.settings
        || active.copy_zh != official.copy_zh
        || active.copy_en != official.copy_en
}

fn fmt_opt<T: ToString>(v: &Option<T>) -> String {
    v.as_ref().map(ToString::to_string).unwrap_or_default()
}

fn merge_opt<T: Clone + PartialEq + ToString>(
    field: &str,
    base: &Option<T>,
    user: &Option<T>,
    incoming: &Option<T>,
    conflicts: &mut Vec<FieldConflict>,
) -> Option<T> {
    if user == base {
        incoming.clone()
    } else if incoming == base || user == incoming {
        user.clone()
    } else {
        conflicts.push(FieldConflict {
            field: field.to_string(),
            base_value: fmt_opt(base),
            user_value: fmt_opt(user),
            incoming_value: fmt_opt(incoming),
        });
        // Default policy: keep the user's customization until they explicitly pick otherwise.
        user.clone()
    }
}

fn merge_palette(
    prefix: &str,
    base: &ThemePalette,
    user: &ThemePalette,
    incoming: &ThemePalette,
    conflicts: &mut Vec<FieldConflict>,
) -> ThemePalette {
    ThemePalette {
        bg: merge_opt(
            &format!("{prefix}.bg"),
            &base.bg,
            &user.bg,
            &incoming.bg,
            conflicts,
        ),
        panel: merge_opt(
            &format!("{prefix}.panel"),
            &base.panel,
            &user.panel,
            &incoming.panel,
            conflicts,
        ),
        side_bg: merge_opt(
            &format!("{prefix}.side_bg"),
            &base.side_bg,
            &user.side_bg,
            &incoming.side_bg,
            conflicts,
        ),
        composer_bg: merge_opt(
            &format!("{prefix}.composer_bg"),
            &base.composer_bg,
            &user.composer_bg,
            &incoming.composer_bg,
            conflicts,
        ),
        text: merge_opt(
            &format!("{prefix}.text"),
            &base.text,
            &user.text,
            &incoming.text,
            conflicts,
        ),
        muted: merge_opt(
            &format!("{prefix}.muted"),
            &base.muted,
            &user.muted,
            &incoming.muted,
            conflicts,
        ),
        accent: merge_opt(
            &format!("{prefix}.accent"),
            &base.accent,
            &user.accent,
            &incoming.accent,
            conflicts,
        ),
        user_bubble: merge_opt(
            &format!("{prefix}.user_bubble"),
            &base.user_bubble,
            &user.user_bubble,
            &incoming.user_bubble,
            conflicts,
        ),
    }
}

fn merge_copy_map(
    prefix: &str,
    base: &BTreeMap<String, String>,
    user: &BTreeMap<String, String>,
    incoming: &BTreeMap<String, String>,
    conflicts: &mut Vec<FieldConflict>,
) -> BTreeMap<String, String> {
    let mut keys = std::collections::BTreeSet::new();
    for k in base.keys().chain(user.keys()).chain(incoming.keys()) {
        keys.insert(k.clone());
    }
    let mut out = BTreeMap::new();
    for key in keys {
        let b = base.get(&key).cloned();
        let u = user.get(&key).cloned();
        let inc = incoming.get(&key).cloned();
        if let Some(val) = merge_opt(&format!("{prefix}.{key}"), &b, &u, &inc, conflicts) {
            out.insert(key, val);
        }
    }
    out
}

fn merge_nav_map(
    base: &BTreeMap<String, SettingsNavEntry>,
    user: &BTreeMap<String, SettingsNavEntry>,
    incoming: &BTreeMap<String, SettingsNavEntry>,
    conflicts: &mut Vec<FieldConflict>,
) -> BTreeMap<String, SettingsNavEntry> {
    let mut keys = std::collections::BTreeSet::new();
    for k in base.keys().chain(user.keys()).chain(incoming.keys()) {
        keys.insert(k.clone());
    }
    let mut out = BTreeMap::new();
    for key in keys {
        let b = base.get(&key).cloned();
        let u = user.get(&key).cloned();
        let inc = incoming.get(&key).cloned();
        let visible = merge_opt(
            &format!("settings.nav.{key}.visible"),
            &b.as_ref().map(|e| e.visible),
            &u.as_ref().map(|e| e.visible),
            &inc.as_ref().map(|e| e.visible),
            conflicts,
        );
        let order = merge_opt(
            &format!("settings.nav.{key}.order"),
            &b.as_ref().map(|e| e.order),
            &u.as_ref().map(|e| e.order),
            &inc.as_ref().map(|e| e.order),
            conflicts,
        );
        if visible.is_none() && order.is_none() && b.is_none() && u.is_none() && inc.is_none() {
            continue;
        }
        out.insert(
            key,
            SettingsNavEntry {
                visible: visible.unwrap_or(true),
                order: order.unwrap_or(100),
            },
        );
    }
    out
}

fn merge_item_map(
    base: &BTreeMap<String, SettingsItemEntry>,
    user: &BTreeMap<String, SettingsItemEntry>,
    incoming: &BTreeMap<String, SettingsItemEntry>,
    conflicts: &mut Vec<FieldConflict>,
) -> BTreeMap<String, SettingsItemEntry> {
    let mut keys = std::collections::BTreeSet::new();
    for k in base.keys().chain(user.keys()).chain(incoming.keys()) {
        keys.insert(k.clone());
    }
    let mut out = BTreeMap::new();
    for key in keys {
        let b = base.get(&key).cloned();
        let u = user.get(&key).cloned();
        let inc = incoming.get(&key).cloned();
        let visible = merge_opt(
            &format!("settings.items.{key}.visible"),
            &b.as_ref().map(|e| e.visible),
            &u.as_ref().map(|e| e.visible),
            &inc.as_ref().map(|e| e.visible),
            conflicts,
        );
        let order = merge_opt(
            &format!("settings.items.{key}.order"),
            &b.as_ref().map(|e| e.order),
            &u.as_ref().map(|e| e.order),
            &inc.as_ref().map(|e| e.order),
            conflicts,
        );
        if visible.is_none() && order.is_none() && b.is_none() && u.is_none() && inc.is_none() {
            continue;
        }
        out.insert(
            key,
            SettingsItemEntry {
                visible: visible.unwrap_or(true),
                order: order.unwrap_or(100),
            },
        );
    }
    out
}

/// Three-way field merge between `baseline` (previous official), `user` (local),
/// and `incoming` (new official). User values win on conflict by default.
pub fn three_way_merge(
    baseline: &UiCustomization,
    user: &UiCustomization,
    incoming: &UiCustomization,
) -> (UiCustomization, Vec<FieldConflict>) {
    let mut conflicts = Vec::new();
    let merged = UiCustomization {
        schema_version: UI_CUSTOM_SCHEMA_VERSION,
        base_app_version: incoming.base_app_version.clone(),
        appearance: AppearanceTokens {
            light: merge_palette(
                "appearance.light",
                &baseline.appearance.light,
                &user.appearance.light,
                &incoming.appearance.light,
                &mut conflicts,
            ),
            dark: merge_palette(
                "appearance.dark",
                &baseline.appearance.dark,
                &user.appearance.dark,
                &incoming.appearance.dark,
                &mut conflicts,
            ),
            radius_px: merge_opt(
                "appearance.radius_px",
                &baseline.appearance.radius_px,
                &user.appearance.radius_px,
                &incoming.appearance.radius_px,
                &mut conflicts,
            ),
            font_scale: merge_opt(
                "appearance.font_scale",
                &baseline.appearance.font_scale,
                &user.appearance.font_scale,
                &incoming.appearance.font_scale,
                &mut conflicts,
            ),
        },
        layout: LayoutPrefs {
            side_width_px: merge_opt(
                "layout.side_width_px",
                &baseline.layout.side_width_px,
                &user.layout.side_width_px,
                &incoming.layout.side_width_px,
                &mut conflicts,
            ),
            content_width_px: merge_opt(
                "layout.content_width_px",
                &baseline.layout.content_width_px,
                &user.layout.content_width_px,
                &incoming.layout.content_width_px,
                &mut conflicts,
            ),
            density: merge_opt(
                "layout.density",
                &baseline.layout.density,
                &user.layout.density,
                &incoming.layout.density,
                &mut conflicts,
            ),
        },
        settings: SettingsShellPrefs {
            nav: merge_nav_map(
                &baseline.settings.nav,
                &user.settings.nav,
                &incoming.settings.nav,
                &mut conflicts,
            ),
            items: merge_item_map(
                &baseline.settings.items,
                &user.settings.items,
                &incoming.settings.items,
                &mut conflicts,
            ),
        },
        copy_zh: merge_copy_map(
            "copy_zh",
            &baseline.copy_zh,
            &user.copy_zh,
            &incoming.copy_zh,
            &mut conflicts,
        ),
        copy_en: merge_copy_map(
            "copy_en",
            &baseline.copy_en,
            &user.copy_en,
            &incoming.copy_en,
            &mut conflicts,
        ),
    };
    (sanitize_customization(&merged), conflicts)
}

/// Compute human-readable list of field paths that changed from `before` to `after`.
pub fn diff_changed_fields(before: &UiCustomization, after: &UiCustomization) -> Vec<String> {
    let mut out = Vec::new();
    let check_palette =
        |prefix: &str, a: &ThemePalette, b: &ThemePalette, out: &mut Vec<String>| {
            if a.bg != b.bg {
                out.push(format!("{prefix}.bg"));
            }
            if a.panel != b.panel {
                out.push(format!("{prefix}.panel"));
            }
            if a.side_bg != b.side_bg {
                out.push(format!("{prefix}.side_bg"));
            }
            if a.composer_bg != b.composer_bg {
                out.push(format!("{prefix}.composer_bg"));
            }
            if a.text != b.text {
                out.push(format!("{prefix}.text"));
            }
            if a.muted != b.muted {
                out.push(format!("{prefix}.muted"));
            }
            if a.accent != b.accent {
                out.push(format!("{prefix}.accent"));
            }
            if a.user_bubble != b.user_bubble {
                out.push(format!("{prefix}.user_bubble"));
            }
        };
    check_palette(
        "appearance.light",
        &before.appearance.light,
        &after.appearance.light,
        &mut out,
    );
    check_palette(
        "appearance.dark",
        &before.appearance.dark,
        &after.appearance.dark,
        &mut out,
    );
    if before.appearance.radius_px != after.appearance.radius_px {
        out.push("appearance.radius_px".into());
    }
    if before.appearance.font_scale != after.appearance.font_scale {
        out.push("appearance.font_scale".into());
    }
    if before.layout.side_width_px != after.layout.side_width_px {
        out.push("layout.side_width_px".into());
    }
    if before.layout.content_width_px != after.layout.content_width_px {
        out.push("layout.content_width_px".into());
    }
    if before.layout.density != after.layout.density {
        out.push("layout.density".into());
    }
    {
        let mut keys = std::collections::BTreeSet::new();
        for k in before.settings.nav.keys().chain(after.settings.nav.keys()) {
            keys.insert(k.clone());
        }
        for k in keys {
            let a = before.settings.nav.get(&k);
            let b = after.settings.nav.get(&k);
            if a.map(|e| e.visible) != b.map(|e| e.visible) {
                out.push(format!("settings.nav.{k}.visible"));
            }
            if a.map(|e| e.order) != b.map(|e| e.order) {
                out.push(format!("settings.nav.{k}.order"));
            }
        }
    }
    {
        let mut keys = std::collections::BTreeSet::new();
        for k in before
            .settings
            .items
            .keys()
            .chain(after.settings.items.keys())
        {
            keys.insert(k.clone());
        }
        for k in keys {
            let a = before.settings.items.get(&k);
            let b = after.settings.items.get(&k);
            if a.map(|e| e.visible) != b.map(|e| e.visible) {
                out.push(format!("settings.items.{k}.visible"));
            }
            if a.map(|e| e.order) != b.map(|e| e.order) {
                out.push(format!("settings.items.{k}.order"));
            }
        }
    }
    for (prefix, a, b) in [
        ("copy_zh", &before.copy_zh, &after.copy_zh),
        ("copy_en", &before.copy_en, &after.copy_en),
    ] {
        let mut keys = std::collections::BTreeSet::new();
        for k in a.keys().chain(b.keys()) {
            keys.insert(k.clone());
        }
        for k in keys {
            if a.get(&k) != b.get(&k) {
                out.push(format!("{prefix}.{k}"));
            }
        }
    }
    out
}

fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let body = serde_json::to_string_pretty(value)? + "\n";
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, body)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<Option<T>> {
    if !path.is_file() {
        return Ok(None);
    }
    let raw = fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    let parsed = serde_json::from_str(&raw).with_context(|| format!("parse {}", path.display()))?;
    Ok(Some(parsed))
}

fn list_snapshot_files(root: &Path) -> Vec<PathBuf> {
    let dir = snapshots_dir(root);
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("json"))
        .collect();
    files.sort();
    files
}

fn push_snapshot(root: &Path, current: &UiCustomization) -> Result<()> {
    let dir = snapshots_dir(root);
    fs::create_dir_all(&dir)?;
    // Always use `{ms}-{seq}.json` so same-millisecond saves sort in write order.
    // A bare `{ms}.json` next to `{ms}-01.json` sorts *after* the suffix ('.' > '-'),
    // which made rapid undo restore the wrong snapshot on fast CI hosts.
    let ms = now_ms();
    let mut seq = list_snapshot_files(root).len() as u32;
    let mut target = dir.join(format!("{ms:020}-{seq:04}.json"));
    while target.exists() {
        seq = seq.saturating_add(1);
        target = dir.join(format!("{ms:020}-{seq:04}.json"));
    }
    write_json_atomic(&target, current)?;
    let mut files = list_snapshot_files(root);
    while files.len() > MAX_SNAPSHOTS {
        if let Some(oldest) = files.first() {
            let _ = fs::remove_file(oldest);
        }
        files.remove(0);
    }
    Ok(())
}

pub fn load_intents(root: &Path) -> Vec<CustomIntent> {
    read_json::<Vec<CustomIntent>>(&intent_path(root))
        .ok()
        .flatten()
        .unwrap_or_default()
}

pub fn append_intent(root: &Path, intent: CustomIntent) -> Result<Vec<CustomIntent>> {
    let mut intents = load_intents(root);
    intents.push(intent);
    if intents.len() > MAX_INTENTS {
        let drop = intents.len() - MAX_INTENTS;
        intents.drain(0..drop);
    }
    write_json_atomic(&intent_path(root), &intents)?;
    Ok(intents)
}

/// Boot / version-upgrade reconciliation entry point.
///
/// - First run: seeds `baseline.json` and `manifest.json` from `official`.
/// - Corrupted `manifest.json`: recovers cleanly to `official` with a notice.
/// - Same official version & unchanged defaults: returns active user customization.
/// - New official version (or changed official defaults): runs 3-way merge.
///   - Zero conflicts → silently adopts non-conflicting upstream improvements while
///     preserving all user customizations, and advances `baseline.json`.
///   - Conflicts → keeps user customization active and stages `pending_update.json`.
pub fn load_and_reconcile(root: &Path, official: &UiCustomization) -> Result<UiCustomState> {
    fs::create_dir_all(root)?;
    let incoming = sanitize_customization(official);
    let mut recovery_notice = None;

    let user_opt = match read_json::<UiCustomization>(&manifest_path(root)) {
        Ok(val) => val.map(|c| sanitize_customization(&c)),
        Err(_) => {
            recovery_notice =
                Some("检测到界面定制文件已损坏，已自动恢复为官方默认外观。".to_string());
            None
        }
    };

    let baseline_opt = read_json::<UiCustomization>(&baseline_path(root))
        .ok()
        .flatten()
        .map(|c| sanitize_customization(&c));

    // Fresh machine or recovered from corruption.
    let Some(user) = user_opt else {
        write_json_atomic(&baseline_path(root), &incoming)?;
        write_json_atomic(&manifest_path(root), &incoming)?;
        let _ = fs::remove_file(pending_path(root));
        return Ok(UiCustomState {
            active: incoming,
            has_customization: false,
            intents: load_intents(root),
            undo_count: list_snapshot_files(root).len(),
            pending_update: None,
            recovery_notice,
        });
    };

    let baseline = match baseline_opt {
        Some(b) => b,
        None => {
            write_json_atomic(&baseline_path(root), &incoming)?;
            incoming.clone()
        }
    };

    // Check whether an official update changed defaults relative to the last accepted baseline.
    let upstream_changed = differs_from_official(&baseline, &incoming);
    let mut pending_update = read_json::<PendingUiUpdate>(&pending_path(root))
        .ok()
        .flatten();

    let active = if upstream_changed {
        let (merged, conflicts) = three_way_merge(&baseline, &user, &incoming);
        if conflicts.is_empty() {
            if merged != user {
                let _ = push_snapshot(root, &user);
            }
            write_json_atomic(&manifest_path(root), &merged)?;
            write_json_atomic(&baseline_path(root), &incoming)?;
            let _ = fs::remove_file(pending_path(root));
            pending_update = None;
            merged
        } else {
            // Preserve existing agent draft if we already staged the exact same upgrade pair.
            let reuse_draft = pending_update
                .as_ref()
                .filter(|p| p.to_version == incoming.base_app_version && p.user == user)
                .map(|p| (p.agent_draft.clone(), p.agent_summary.clone()));
            let (agent_draft, agent_summary) = reuse_draft.unwrap_or((None, None));
            let staged = PendingUiUpdate {
                from_version: baseline.base_app_version.clone(),
                to_version: incoming.base_app_version.clone(),
                baseline: baseline.clone(),
                user: user.clone(),
                incoming: incoming.clone(),
                auto_merged: merged,
                conflicts,
                agent_draft,
                agent_summary,
            };
            write_json_atomic(&pending_path(root), &staged)?;
            pending_update = Some(staged);
            // Keep the user's active look untouched until they decide.
            user
        }
    } else {
        // Keep base_app_version fresh even when official defaults didn't change.
        if baseline.base_app_version != incoming.base_app_version {
            write_json_atomic(&baseline_path(root), &incoming)?;
        }
        if pending_update.is_some() {
            let _ = fs::remove_file(pending_path(root));
            pending_update = None;
        }
        user
    };

    let has_customization = differs_from_official(&active, &incoming);
    Ok(UiCustomState {
        active,
        has_customization,
        intents: load_intents(root),
        undo_count: list_snapshot_files(root).len(),
        pending_update,
        recovery_notice,
    })
}

/// Save a new customization (from manual controls or from the built-in agent),
/// automatically snapshotting the previous manifest and recording the user's intent.
pub fn save_customization(
    root: &Path,
    official: &UiCustomization,
    next: &UiCustomization,
    user_prompt: Option<&str>,
    summary: Option<&str>,
) -> Result<UiCustomState> {
    fs::create_dir_all(root)?;
    let incoming = sanitize_customization(official);
    let mut sanitized = sanitize_customization(next);
    if sanitized.base_app_version.is_empty() {
        sanitized.base_app_version = incoming.base_app_version.clone();
    }

    let prev = read_json::<UiCustomization>(&manifest_path(root))
        .ok()
        .flatten()
        .map(|c| sanitize_customization(&c))
        .unwrap_or_else(|| incoming.clone());

    if !baseline_path(root).is_file() {
        write_json_atomic(&baseline_path(root), &incoming)?;
    }

    let changed_fields = diff_changed_fields(&prev, &sanitized);
    if !changed_fields.is_empty() {
        push_snapshot(root, &prev)?;
        write_json_atomic(&manifest_path(root), &sanitized)?;
        if let Some(prompt) = user_prompt.map(str::trim).filter(|s| !s.is_empty()) {
            let summary_text = summary
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(prompt)
                .to_string();
            let _ = append_intent(
                root,
                CustomIntent {
                    timestamp_ms: now_ms(),
                    app_version: sanitized.base_app_version.clone(),
                    user_prompt: prompt.to_string(),
                    summary: summary_text,
                    changed_fields,
                },
            );
        }
    }

    Ok(UiCustomState {
        has_customization: differs_from_official(&sanitized, &incoming),
        active: sanitized,
        intents: load_intents(root),
        undo_count: list_snapshot_files(root).len(),
        pending_update: read_json(&pending_path(root)).ok().flatten(),
        recovery_notice: None,
    })
}

/// Store an agent-generated merge draft into `pending_update.json` for user preview.
pub fn store_agent_merge_draft(
    root: &Path,
    draft: &UiCustomization,
    summary: &str,
) -> Result<PendingUiUpdate> {
    let Some(mut pending) = read_json::<PendingUiUpdate>(&pending_path(root))? else {
        bail!("当前没有待确认的界面更新冲突。");
    };
    let mut sanitized = sanitize_customization(draft);
    sanitized.base_app_version = pending.to_version.clone();
    pending.agent_draft = Some(sanitized);
    pending.agent_summary = Some(summary.trim().to_string());
    write_json_atomic(&pending_path(root), &pending)?;
    Ok(pending)
}

/// Resolution choice for a staged upgrade conflict.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateResolution {
    /// Keep user's values on conflicts, adopt non-conflicting upstream changes.
    KeepUser,
    /// Adopt the new official version completely.
    UseIncoming,
    /// Apply the agent-generated merge draft.
    ApplyDraft,
}

pub fn resolve_pending_update(root: &Path, resolution: UpdateResolution) -> Result<UiCustomState> {
    let Some(pending) = read_json::<PendingUiUpdate>(&pending_path(root))? else {
        bail!("当前没有待确认的界面更新冲突。");
    };
    let chosen = match resolution {
        UpdateResolution::KeepUser => pending.auto_merged.clone(),
        UpdateResolution::UseIncoming => pending.incoming.clone(),
        UpdateResolution::ApplyDraft => pending
            .agent_draft
            .clone()
            .context("还没有生成助手合并方案，请先点击「按我的习惯合入新版」。")?,
    };
    let chosen = sanitize_customization(&chosen);
    let _ = push_snapshot(root, &pending.user);
    write_json_atomic(&manifest_path(root), &chosen)?;
    write_json_atomic(&baseline_path(root), &pending.incoming)?;
    let _ = fs::remove_file(pending_path(root));

    Ok(UiCustomState {
        has_customization: differs_from_official(&chosen, &pending.incoming),
        active: chosen,
        intents: load_intents(root),
        undo_count: list_snapshot_files(root).len(),
        pending_update: None,
        recovery_notice: None,
    })
}

/// Roll back to the most recent snapshot.
pub fn undo_customization(root: &Path, official: &UiCustomization) -> Result<UiCustomState> {
    let incoming = sanitize_customization(official);
    let mut files = list_snapshot_files(root);
    let Some(latest) = files.pop() else {
        bail!("没有可以撤回的历史记录了。");
    };
    let Some(prev) = read_json::<UiCustomization>(&latest)? else {
        bail!("历史快照已不可用。");
    };
    let prev = sanitize_customization(&prev);
    let _ = fs::remove_file(&latest);
    write_json_atomic(&manifest_path(root), &prev)?;
    Ok(UiCustomState {
        has_customization: differs_from_official(&prev, &incoming),
        active: prev,
        intents: load_intents(root),
        undo_count: list_snapshot_files(root).len(),
        pending_update: read_json(&pending_path(root)).ok().flatten(),
        recovery_notice: None,
    })
}

/// Reset back to official defaults (snapshotting current state so reset itself can be undone).
pub fn reset_customization(root: &Path, official: &UiCustomization) -> Result<UiCustomState> {
    fs::create_dir_all(root)?;
    let incoming = sanitize_customization(official);
    if let Ok(Some(prev)) = read_json::<UiCustomization>(&manifest_path(root)) {
        if differs_from_official(&prev, &incoming) {
            let _ = push_snapshot(root, &prev);
        }
    }
    write_json_atomic(&manifest_path(root), &incoming)?;
    write_json_atomic(&baseline_path(root), &incoming)?;
    let _ = fs::remove_file(pending_path(root));
    Ok(UiCustomState {
        active: incoming,
        has_customization: false,
        intents: load_intents(root),
        undo_count: list_snapshot_files(root).len(),
        pending_update: None,
        recovery_notice: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn official_v1() -> UiCustomization {
        UiCustomization {
            base_app_version: "0.1.100".into(),
            appearance: AppearanceTokens {
                light: ThemePalette {
                    accent: Some("#2f6fed".into()),
                    bg: Some("#f8f8f8".into()),
                    ..Default::default()
                },
                radius_px: Some(14),
                ..Default::default()
            },
            layout: LayoutPrefs {
                side_width_px: Some(250),
                density: Some("comfortable".into()),
                ..Default::default()
            },
            settings: official_settings_shell(),
            ..Default::default()
        }
    }

    fn official_v2() -> UiCustomization {
        let mut c = official_v1();
        c.base_app_version = "0.1.101".into();
        c.appearance.light.bg = Some("#f6f7f9".into()); // official tweaked bg
        c.appearance.radius_px = Some(12); // official tweaked radius
        c
    }

    #[test]
    fn non_overlapping_upgrade_merges_automatically_and_keeps_user_edits() {
        let dir = tempdir().unwrap();
        let v1 = official_v1();
        let _ = load_and_reconcile(dir.path(), &v1).unwrap();

        // User customizes accent & side width (doesn't touch bg or radius).
        let mut user = v1.clone();
        user.appearance.light.accent = Some("#1f7a4c".into());
        user.layout.side_width_px = Some(210);
        save_customization(
            dir.path(),
            &v1,
            &user,
            Some("改成护眼绿，侧栏窄一点"),
            Some("浅色强调色改为护眼绿，侧栏宽度 210px"),
        )
        .unwrap();

        // App updates to v2 (official changes bg & radius).
        let state = load_and_reconcile(dir.path(), &official_v2()).unwrap();
        assert!(
            state.pending_update.is_none(),
            "no overlap means no conflict"
        );
        assert_eq!(
            state.active.appearance.light.accent.as_deref(),
            Some("#1f7a4c")
        );
        assert_eq!(state.active.layout.side_width_px, Some(210));
        assert_eq!(state.active.appearance.light.bg.as_deref(), Some("#f6f7f9"));
        assert_eq!(state.active.appearance.radius_px, Some(12));
        assert_eq!(state.intents.len(), 1);
    }

    #[test]
    fn overlapping_upgrade_preserves_user_and_stages_conflict_for_resolution() {
        let dir = tempdir().unwrap();
        let v1 = official_v1();
        let _ = load_and_reconcile(dir.path(), &v1).unwrap();

        // User changes radius to 8; v2 also changes radius to 12.
        let mut user = v1.clone();
        user.appearance.radius_px = Some(8);
        save_customization(dir.path(), &v1, &user, Some("圆角小一点"), None).unwrap();

        let state = load_and_reconcile(dir.path(), &official_v2()).unwrap();
        assert_eq!(
            state.active.appearance.radius_px,
            Some(8),
            "user look stays active"
        );
        let pending = state.pending_update.expect("conflict staged");
        assert_eq!(pending.conflicts.len(), 1);
        assert_eq!(pending.conflicts[0].field, "appearance.radius_px");

        // Agent proposes a draft (e.g. keeps user's radius 8, takes v2's bg).
        let mut draft = pending.incoming.clone();
        draft.appearance.radius_px = Some(8);
        store_agent_merge_draft(dir.path(), &draft, "保留了你的 8px 圆角，采纳新版背景色").unwrap();

        let resolved = resolve_pending_update(dir.path(), UpdateResolution::ApplyDraft).unwrap();
        assert!(resolved.pending_update.is_none());
        assert_eq!(resolved.active.appearance.radius_px, Some(8));
        assert_eq!(
            resolved.active.appearance.light.bg.as_deref(),
            Some("#f6f7f9")
        );
    }

    #[test]
    fn sanitizer_blocks_css_injection_and_clamps_numbers() {
        let mut bad = UiCustomization::default();
        bad.appearance.light.accent = Some("red; background: url(evil)".into());
        bad.appearance.dark.accent = Some("#3ecf8e".into());
        bad.appearance.radius_px = Some(999);
        bad.layout.side_width_px = Some(10);
        bad.layout.density = Some("hacked".into());

        let clean = sanitize_customization(&bad);
        assert_eq!(clean.appearance.light.accent, None);
        assert_eq!(clean.appearance.dark.accent.as_deref(), Some("#3ecf8e"));
        assert_eq!(clean.appearance.radius_px, Some(24));
        assert_eq!(clean.layout.side_width_px, Some(180));
        assert_eq!(clean.layout.density, None);
    }

    #[test]
    fn settings_shell_drops_unknown_ids_and_keeps_appearance_reachable() {
        let mut bad = UiCustomization::default();
        bad.settings.nav.insert(
            "hacked".into(),
            SettingsNavEntry {
                visible: true,
                order: 1,
            },
        );
        bad.settings.nav.insert(
            "appearance".into(),
            SettingsNavEntry {
                visible: false,
                order: 10,
            },
        );
        bad.settings.nav.insert(
            "phone".into(),
            SettingsNavEntry {
                visible: false,
                order: 40,
            },
        );
        bad.settings.items.insert(
            "custom_shell".into(),
            SettingsItemEntry {
                visible: false,
                order: 40,
            },
        );
        bad.settings.items.insert(
            "island".into(),
            SettingsItemEntry {
                visible: true,
                order: 20,
            },
        );
        let clean = sanitize_customization(&bad);
        assert!(!clean.settings.nav.contains_key("hacked"));
        assert_eq!(
            clean.settings.nav.get("appearance").map(|e| e.visible),
            Some(true),
            "appearance must stay reachable when every nav was hidden"
        );
        assert_eq!(
            clean.settings.items.get("custom_shell").map(|e| e.visible),
            Some(true),
            "custom_shell must stay reachable for recovery"
        );
    }

    #[test]
    fn hiding_a_settings_item_survives_round_trip_save() {
        let dir = tempdir().unwrap();
        let v1 = official_v1();
        let _ = load_and_reconcile(dir.path(), &v1).unwrap();
        let mut user = v1.clone();
        user.settings.items.insert(
            "island".into(),
            SettingsItemEntry {
                visible: false,
                order: 20,
            },
        );
        let saved = save_customization(
            dir.path(),
            &v1,
            &user,
            Some("把灵动岛藏起来"),
            Some("隐藏灵动岛开关"),
        )
        .unwrap();
        assert_eq!(
            saved.active.settings.items.get("island").map(|e| e.visible),
            Some(false)
        );
        assert!(saved.has_customization);
    }

    #[test]
    fn settings_shell_upgrade_keeps_hidden_item_and_adopts_new_official_order() {
        let dir = tempdir().unwrap();
        let v1 = official_v1();
        let _ = load_and_reconcile(dir.path(), &v1).unwrap();

        let mut user = v1.clone();
        user.settings.items.insert(
            "island".into(),
            SettingsItemEntry {
                visible: false,
                order: 20,
            },
        );
        save_customization(dir.path(), &v1, &user, Some("藏起灵动岛"), None).unwrap();

        // v2 only reshuffles an unrelated official item; island visibility stays user-owned.
        let mut v2 = official_v2();
        v2.settings.items.insert(
            "theme".into(),
            SettingsItemEntry {
                visible: true,
                order: 3,
            },
        );
        let state = load_and_reconcile(dir.path(), &v2).unwrap();
        assert!(state.pending_update.is_none());
        assert_eq!(
            state.active.settings.items.get("island").map(|e| e.visible),
            Some(false),
            "user-hidden island survives upgrade"
        );
        assert_eq!(
            state.active.settings.items.get("theme").map(|e| e.order),
            Some(3),
            "non-overlapping official order is adopted"
        );
    }

    #[test]
    fn settings_shell_order_conflict_keep_user_then_use_incoming() {
        let dir = tempdir().unwrap();
        let v1 = official_v1();
        let _ = load_and_reconcile(dir.path(), &v1).unwrap();

        let mut user = v1.clone();
        user.settings.nav.insert(
            "phone".into(),
            SettingsNavEntry {
                visible: true,
                order: 5, // user moved phone to the top
            },
        );
        save_customization(dir.path(), &v1, &user, Some("手机栏目排最前"), None).unwrap();

        let mut v2 = official_v2();
        v2.settings.nav.insert(
            "phone".into(),
            SettingsNavEntry {
                visible: true,
                order: 90, // official moved phone near the bottom
            },
        );
        let state = load_and_reconcile(dir.path(), &v2).unwrap();
        assert_eq!(
            state.active.settings.nav.get("phone").map(|e| e.order),
            Some(5),
            "user order stays active while conflict is staged"
        );
        let pending = state.pending_update.expect("order conflict staged");
        assert!(pending
            .conflicts
            .iter()
            .any(|c| c.field == "settings.nav.phone.order"));

        let kept = resolve_pending_update(dir.path(), UpdateResolution::KeepUser).unwrap();
        assert!(kept.pending_update.is_none());
        assert_eq!(
            kept.active.settings.nav.get("phone").map(|e| e.order),
            Some(5)
        );

        // Re-stage the same conflict and pick the new official value.
        write_json_atomic(&pending_path(dir.path()), &pending).unwrap();
        let adopted = resolve_pending_update(dir.path(), UpdateResolution::UseIncoming).unwrap();
        assert_eq!(
            adopted.active.settings.nav.get("phone").map(|e| e.order),
            Some(90)
        );
        assert!(!adopted.has_customization);
    }

    #[test]
    fn corrupted_manifest_recovers_safely_and_undo_restores_previous() {
        let dir = tempdir().unwrap();
        let v1 = official_v1();
        fs::write(manifest_path(dir.path()), "{not valid json").unwrap();
        let recovered = load_and_reconcile(dir.path(), &v1).unwrap();
        assert!(recovered.recovery_notice.is_some());
        assert_eq!(recovered.active.appearance.radius_px, Some(14));

        // Edit twice, then undo once.
        let mut step1 = v1.clone();
        step1.layout.side_width_px = Some(220);
        save_customization(dir.path(), &v1, &step1, None, None).unwrap();

        let mut step2 = step1.clone();
        step2.layout.side_width_px = Some(200);
        save_customization(dir.path(), &v1, &step2, None, None).unwrap();

        let undone = undo_customization(dir.path(), &v1).unwrap();
        assert_eq!(undone.active.layout.side_width_px, Some(220));
    }

    #[test]
    fn rapid_saves_keep_snapshot_order_for_undo() {
        let dir = tempdir().unwrap();
        let v1 = official_v1();
        let _ = load_and_reconcile(dir.path(), &v1).unwrap();

        // Burst saves in the same millisecond must still undo newest-first.
        for width in [210u16, 200, 190, 180] {
            let mut next = v1.clone();
            next.layout.side_width_px = Some(width);
            save_customization(dir.path(), &v1, &next, None, None).unwrap();
        }
        let undone = undo_customization(dir.path(), &v1).unwrap();
        assert_eq!(
            undone.active.layout.side_width_px,
            Some(190),
            "undo must restore the previous save, not an older same-ms snapshot"
        );
    }
}
