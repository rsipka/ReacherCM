//! News shown once at start (Settings > General > Show news at start).
//!
//! The project posts an item by adding it to `news.json` in the
//! ReacherCM-Registry repository. The app reads that one file with a plain
//! GET: no account, no device or version is sent, and nothing is written
//! back. Which items are new to this device is decided in the app
//! (src/lib/news/news.ts), from ids it keeps locally.
//!
//! The file is read leniently: an item that is malformed is left out on its
//! own, so one bad entry cannot hide the others or break the start.

use std::sync::OnceLock;
use std::time::Duration;

use serde::{Deserialize, Serialize};

pub const DEFAULT_NEWS_URL: &str =
    "https://raw.githubusercontent.com/rsipka/ReacherCM-Registry/main/news.json";

/// The whole file. A news list is a few kilobytes.
const MAX_NEWS_BYTES: usize = 256 * 1024;
/// At most this many items are read from the file, newest first as written.
const MAX_ITEMS: usize = 50;
const MAX_TITLE: usize = 200;
const MAX_BODY: usize = 8 * 1024;
const MAX_URL: usize = 2048;

fn client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        crate::http::client_builder()
            .timeout(Duration::from_secs(10))
            .user_agent(crate::USER_AGENT)
            .build()
            .expect("reqwest client build should not fail with default features")
    })
}

/// A title and body in another language, picked by the app's locale.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Translation {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
}

/// One item of `news.json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct NewsItem {
    /// Stable and unique: a device that has shown this id never shows it again.
    pub id: String,
    /// Posted on, YYYY-MM-DD.
    pub date: String,
    pub title: String,
    /// Plain text with `#` headings, `- ` lists and http(s) links, drawn like
    /// release notes.
    #[serde(default)]
    pub body: String,
    /// One https link shown as a button.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link_label: Option<String>,
    /// Last day it is shown, YYYY-MM-DD. Without it, 30 days after `date`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
    /// Shown only from this app version on, and up to that one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_version: Option<String>,
    /// windows, macos, linux, android, ios. Empty or missing: all.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub platforms: Vec<String>,
    /// Keyed by locale (cs, de, ...).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub translations: std::collections::BTreeMap<String, Translation>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct NewsFeed {
    /// This build's platform, as `platforms` names it.
    pub platform: &'static str,
    pub items: Vec<NewsItem>,
}

const PLATFORMS: &[&str] = &["windows", "macos", "linux", "android", "ios"];

fn is_date(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b.iter().enumerate().all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
}

fn is_id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.bytes().all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}

fn is_https(s: &str) -> bool {
    s.len() <= MAX_URL && s.starts_with("https://") && !s.chars().any(char::is_whitespace)
}

fn short(s: &str, max: usize) -> bool {
    s.len() <= max
}

/// An item the app can show, or why not.
fn check(item: &NewsItem) -> Result<(), &'static str> {
    if !is_id(&item.id) {
        return Err("id");
    }
    if !is_date(&item.date) || item.until.as_deref().is_some_and(|u| !is_date(u)) {
        return Err("date");
    }
    if item.title.trim().is_empty() || !short(&item.title, MAX_TITLE) || !short(&item.body, MAX_BODY) {
        return Err("text");
    }
    if item.link.as_deref().is_some_and(|l| !is_https(l))
        || item.link_label.as_deref().is_some_and(|l| !short(l, MAX_TITLE))
    {
        return Err("link");
    }
    if item.platforms.iter().any(|p| !PLATFORMS.contains(&p.as_str())) {
        return Err("platform");
    }
    for v in [&item.min_version, &item.max_version].into_iter().flatten() {
        if v.is_empty() || v.len() > 32 {
            return Err("version");
        }
    }
    if item.translations.len() > 32
        || item.translations.iter().any(|(lang, tr)| {
            lang.is_empty()
                || lang.len() > 16
                || tr.title.as_deref().is_some_and(|t| !short(t, MAX_TITLE))
                || tr.body.as_deref().is_some_and(|b| !short(b, MAX_BODY))
        })
    {
        return Err("translation");
    }
    Ok(())
}

/// The items of a `news.json`, each malformed one left out.
pub fn parse(bytes: &[u8]) -> Result<Vec<NewsItem>, String> {
    let list: Vec<serde_json::Value> =
        serde_json::from_slice(bytes).map_err(|e| format!("Invalid news JSON: {e}"))?;
    let mut seen = std::collections::HashSet::new();
    Ok(list
        .into_iter()
        .filter_map(|v| serde_json::from_value::<NewsItem>(v).ok())
        .filter(|item| check(item).is_ok() && seen.insert(item.id.clone()))
        .take(MAX_ITEMS)
        .collect())
}

pub fn platform() -> &'static str {
    match std::env::consts::OS {
        "windows" => "windows",
        "macos" => "macos",
        "android" => "android",
        "ios" => "ios",
        _ => "linux",
    }
}

/// Read the news file.
pub async fn fetch(url: &str) -> Result<Vec<NewsItem>, String> {
    let resp = client()
        .get(url)
        .send()
        .await
        .map_err(|e| format!("Fetch failed: {e}"))?;
    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        // No news file posted yet.
        return Ok(Vec::new());
    }
    if !resp.status().is_success() {
        return Err(format!("News returned HTTP {}", resp.status()));
    }
    let bytes = crate::http::bounded_body(resp, MAX_NEWS_BYTES)
        .await
        .map_err(|_| "The news file is too large or was cut off".to_string())?;
    parse(&bytes)
}

/// The news for this device to filter. Called at start (when the setting is
/// on) and from Settings > About > News.
#[tauri::command]
pub async fn news_fetch() -> Result<NewsFeed, String> {
    Ok(NewsFeed { platform: platform(), items: fetch(DEFAULT_NEWS_URL).await? })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_url_is_the_registry() {
        assert!(DEFAULT_NEWS_URL.contains("rsipka/ReacherCM-Registry/main/news.json"));
    }

    #[test]
    fn keeps_good_items_and_drops_bad_ones() {
        let json = br#"[
            {"id": "welcome", "date": "2026-12-29", "title": "Hello", "body": "- one\n- two",
             "link": "https://example.com/post", "until": "2027-01-31", "minVersion": "26.12.1",
             "platforms": ["linux", "windows"], "translations": {"cs": {"title": "Ahoj"}}},
            {"id": "no-date", "title": "x"},
            {"id": "bad date", "date": "2026-12-29", "title": "x"},
            {"id": "plain-link", "date": "2026-12-29", "title": "x", "link": "http://example.com"},
            {"id": "toaster", "date": "2026-12-29", "title": "x", "platforms": ["toaster"]},
            {"id": "empty-title", "date": "2026-12-29", "title": "  "},
            {"id": "welcome", "date": "2026-12-30", "title": "Duplicate id"},
            "not an object",
            {"id": "minimal", "date": "2026-12-01", "title": "Only a title"}
        ]"#;
        let items = parse(json).unwrap();
        let ids: Vec<_> = items.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, ["welcome", "minimal"]);
        assert_eq!(items[0].translations["cs"].title.as_deref(), Some("Ahoj"));
        assert_eq!(items[0].min_version.as_deref(), Some("26.12.1"));
        assert_eq!(items[1].body, "");
    }

    #[test]
    fn not_a_list_is_an_error() {
        assert!(parse(br#"{"id": "x"}"#).is_err());
        assert!(parse(b"[]").unwrap().is_empty());
    }

    #[test]
    fn long_text_is_refused() {
        let body = "a".repeat(MAX_BODY + 1);
        let json = format!(r#"[{{"id":"long","date":"2026-12-29","title":"x","body":"{body}"}}]"#);
        assert!(parse(json.as_bytes()).unwrap().is_empty());
    }

    #[test]
    fn platform_is_a_known_name() {
        assert!(PLATFORMS.contains(&platform()));
    }
}
