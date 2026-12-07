//! How tags look: a marker (circle, square, hexagon or none) and a colour.
//!
//! Each vault keeps one record of its own (`custom:tag_styles`): this
//! device's own in `__sessions__`, which syncs to the user's devices, and a
//! shared vault's in that vault, so everyone in it sees the same markers.
//! The order of the list is the order markers are drawn in. A tag nobody
//! styled has no marker. An older Reach never reads the record.

use crate::ipc::session_commands as sessions;
use crate::state::AppState;
use crate::vault::types::SecretCategory;
use secrecy::{ExposeSecret, SecretBox};
use serde::{Deserialize, Serialize};
use tauri::State;

const CATEGORY: &str = "tag_styles";
/// One record per vault, so the same id in each.
const RECORD_ID: &str = "tag-styles";
const MAX_STYLES: usize = 500;
const MAX_NAME: usize = 64;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TagShape {
    None,
    Circle,
    Square,
    Hexagon,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct TagStyle {
    pub name: String,
    pub shape: TagShape,
    /// A colour name (`red`, `blue`…) or `#rrggbb`. None: the theme's
    /// secondary text colour.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Stored {
    #[serde(default)]
    styles: Vec<TagStyle>,
}

/// The looks one vault keeps: `vault_id` None for this device's own.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultTagStyles {
    pub vault_id: Option<String>,
    pub styles: Vec<TagStyle>,
}

fn stored_category() -> String {
    format!("custom:{CATEGORY}")
}

async fn styles_in(manager: &crate::vault::VaultManager, vault_id: &str) -> Vec<TagStyle> {
    let cat = stored_category();
    let Ok(rows) = manager.read_secrets_in(vault_id, &[cat.as_str()]).await else { return Vec::new() };
    rows.into_iter()
        .filter_map(|(_, p)| p.ok())
        .filter_map(|p| serde_json::from_slice::<Stored>(p.expose_secret()).ok())
        .flat_map(|s| s.styles)
        .collect()
}

fn valid_color(c: &str) -> bool {
    if let Some(hex) = c.strip_prefix('#') {
        return hex.len() == 6 && hex.chars().all(|ch| ch.is_ascii_hexdigit());
    }
    !c.is_empty() && c.len() <= 16 && c.chars().all(|ch| ch.is_ascii_lowercase())
}

/// Trimmed, checked, one entry per name (case ignored; the first wins).
pub(crate) fn clean(styles: Vec<TagStyle>) -> Result<Vec<TagStyle>, String> {
    if styles.len() > MAX_STYLES {
        return Err(format!("At most {MAX_STYLES} tag styles"));
    }
    let mut out: Vec<TagStyle> = Vec::with_capacity(styles.len());
    for mut s in styles {
        s.name = s.name.trim().to_string();
        if s.name.is_empty() || s.name.chars().count() > MAX_NAME || s.name.contains(',') {
            return Err(format!("Invalid tag name: {}", s.name));
        }
        s.color = s.color.map(|c| c.trim().to_string()).filter(|c| !c.is_empty());
        if let Some(c) = &s.color {
            if !valid_color(c) {
                return Err(format!("Invalid colour: {c}"));
            }
        }
        if out.iter().any(|o| o.name.to_lowercase() == s.name.to_lowercase()) {
            continue;
        }
        out.push(s);
    }
    Ok(out)
}

/// An item's tags as saved: trimmed, empty ones and case duplicates
/// dropped, commas taken out, at most 64 characters each.
pub(crate) fn clean_tags(tags: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for t in tags {
        let t: String = t.replace(',', " ").trim().chars().take(MAX_NAME).collect();
        if !t.is_empty() && !out.iter().any(|o| o.to_lowercase() == t.to_lowercase()) {
            out.push(t);
        }
    }
    out
}

/// Every vault's tag looks: this device's own first, then each shared or
/// user vault that has any.
#[tauri::command]
#[tracing::instrument(skip(state))]
pub async fn tag_styles_list(state: State<'_, AppState>) -> Result<Vec<VaultTagStyles>, String> {
    let manager = state.vault_manager.lock().await;
    if manager.is_locked() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    if let Some(vault) = sessions::sessions_vault_id(&manager) {
        out.push(VaultTagStyles { vault_id: None, styles: styles_in(&manager, &vault).await });
    }
    for vault in manager.list_vaults().await.unwrap_or_default() {
        if vault.name.starts_with("__") {
            continue;
        }
        let styles = styles_in(&manager, &vault.id).await;
        if !styles.is_empty() {
            out.push(VaultTagStyles { vault_id: Some(vault.id), styles });
        }
    }
    Ok(out)
}

/// Replace a vault's tag looks (None: this device's own). A vault the user
/// may only read refuses, as for any other change in it.
#[tauri::command]
#[tracing::instrument(skip(state, styles))]
pub async fn tag_styles_save(
    state: State<'_, AppState>,
    vault_id: Option<String>,
    styles: Vec<TagStyle>,
) -> Result<Vec<TagStyle>, String> {
    let styles = clean(styles)?;
    let mut manager = state.vault_manager.lock().await;
    if manager.is_locked() {
        return Err("Vault is locked. Set a master password first.".to_string());
    }
    let storage = match vault_id {
        Some(v) if sessions::user_vault(&manager, &v).await? => v,
        Some(v) => return Err(format!("Vault not found: {v}")),
        None => sessions::sessions_vault(&mut manager).await?,
    };
    let json = serde_json::to_vec(&Stored { styles: styles.clone() }).map_err(|e| e.to_string())?;
    let plaintext = SecretBox::new(Box::new(json));
    if manager.secret_exists(&storage, RECORD_ID).await {
        manager.update_secret(&storage, RECORD_ID, plaintext).await.map_err(|e| e.to_string())?;
    } else {
        manager
            .create_secret_with_id(&storage, RECORD_ID, "Tag styles", SecretCategory::Custom(CATEGORY.to_string()), plaintext)
            .await
            .map_err(|e| e.to_string())?;
    }
    tracing::info!("Saved {} tag styles", styles.len());
    Ok(styles)
}

/// Give the vault at `to` the looks the vault at `from` has for `tags`,
/// where it has none of its own (case ignored), so sessions moved between
/// vaults keep their markers. The looks `to` already has win.
pub(crate) async fn carry_styles(
    manager: &crate::vault::VaultManager,
    from: &str,
    to: &str,
    tags: &[String],
) -> Result<(), String> {
    if from == to || tags.is_empty() {
        return Ok(());
    }
    let source = styles_in(manager, from).await;
    let mut target = styles_in(manager, to).await;
    let had = target.len();
    for tag in tags {
        let lower = tag.to_lowercase();
        if target.iter().any(|s| s.name.to_lowercase() == lower) {
            continue;
        }
        if let Some(style) = source.iter().find(|s| s.name.to_lowercase() == lower) {
            target.push(style.clone());
        }
    }
    if target.len() == had || target.len() > MAX_STYLES {
        return Ok(());
    }
    let json = serde_json::to_vec(&Stored { styles: target }).map_err(|e| e.to_string())?;
    let plaintext = SecretBox::new(Box::new(json));
    if manager.secret_exists(to, RECORD_ID).await {
        manager.update_secret(to, RECORD_ID, plaintext).await.map_err(|e| e.to_string())
    } else {
        manager
            .create_secret_with_id(to, RECORD_ID, "Tag styles", SecretCategory::Custom(CATEGORY.to_string()), plaintext)
            .await
            .map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn style(name: &str, shape: TagShape, color: Option<&str>) -> TagStyle {
        TagStyle { name: name.into(), shape, color: color.map(Into::into) }
    }

    #[test]
    fn clean_trims_and_drops_case_duplicates() {
        let out = clean(vec![
            style(" production ", TagShape::Circle, Some("red")),
            style("Production", TagShape::Square, None),
            style("dev", TagShape::Hexagon, Some("#22c55e")),
        ])
        .unwrap();
        assert_eq!(out, vec![style("production", TagShape::Circle, Some("red")), style("dev", TagShape::Hexagon, Some("#22c55e"))]);
    }

    #[test]
    fn clean_refuses_bad_names_and_colours() {
        assert!(clean(vec![style("", TagShape::Circle, None)]).is_err());
        assert!(clean(vec![style("a,b", TagShape::Circle, None)]).is_err());
        assert!(clean(vec![style("x", TagShape::Circle, Some("#12345"))]).is_err());
        assert!(clean(vec![style("x", TagShape::Circle, Some("url(x)"))]).is_err());
        assert!(clean(vec![style("x", TagShape::None, Some("  "))]).unwrap()[0].color.is_none());
    }

    #[test]
    fn item_tags_are_cleaned() {
        assert_eq!(clean_tags(vec![" prod ".into(), "".into(), "Prod".into(), "a,b".into()]), vec!["prod", "a b"]);
    }

    #[test]
    fn shapes_round_trip_lowercase() {
        let json = serde_json::to_string(&style("p", TagShape::Hexagon, None)).unwrap();
        assert_eq!(json, r#"{"name":"p","shape":"hexagon"}"#);
    }
}
