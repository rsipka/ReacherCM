//! Selects the update feed. Native desktop packages use Tauri's signed updater.
//! Flatpak, Android and iOS offer downloads for installation outside the app.

use semver::Version;
use serde::{Deserialize, Serialize};

const FEEDS: &str = "https://raw.githubusercontent.com/rsipka/ReacherCM/update-feed";
const RELEASES: &str = "https://github.com/rsipka/ReacherCM/releases";

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UpdateChannel {
    Release,
    Prerelease,
    Nightly,
}

impl UpdateChannel {
    fn endpoints(self) -> Vec<String> {
        // During rollout, the most recent stable release already has its own
        // GitHub URL. The legacy feed can also cover the current dev series.
        match self {
            Self::Release => vec![
                format!("{FEEDS}/release.json"),
                format!("{RELEASES}/latest/download/latest.json"),
            ],
            Self::Prerelease => vec![
                format!("{FEEDS}/prerelease.json"),
                format!("{FEEDS}/latest.json"),
            ],
            Self::Nightly => vec![format!("{FEEDS}/nightly.json")],
        }
    }

    fn offers(self, current: &Version, latest: &Version) -> bool {
        if !latest.cmp_precedence(current).is_gt() {
            return false;
        }
        let prerelease = latest.pre.as_str();
        match self {
            Self::Release => prerelease.is_empty(),
            Self::Prerelease => prerelease.starts_with("dev.") && !prerelease.ends_with(".nightly"),
            Self::Nightly => prerelease.starts_with("dev.") && prerelease.ends_with(".nightly"),
        }
    }
}

#[cfg(desktop)]
#[derive(Serialize)]
#[serde(untagged)]
pub enum DesktopUpdate {
    Signed(SignedUpdate),
    #[cfg(target_os = "linux")]
    Download(AppUpdate),
}

#[cfg(desktop)]
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SignedUpdate {
    rid: tauri::ResourceId,
    current_version: String,
    version: String,
    body: Option<String>,
    raw_json: serde_json::Value,
}

#[cfg(desktop)]
#[tauri::command]
pub async fn app_update_check(
    webview: tauri::Webview,
    channel: UpdateChannel,
) -> Result<Option<DesktopUpdate>, String> {
    use tauri::Manager;
    use tauri_plugin_updater::{Error, UpdaterExt};

    #[cfg(target_os = "linux")]
    if std::path::Path::new("/.flatpak-info").is_file() {
        return check_download_update(
            channel,
            &webview.package_info().version.to_string(),
            DownloadTarget::Flatpak,
        )
        .await
        .map(|update| update.map(DesktopUpdate::Download));
    }

    let endpoints = channel
        .endpoints()
        .iter()
        .map(|url| url.parse())
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e: url::ParseError| e.to_string())?;
    let updater = webview
        .updater_builder()
        .endpoints(endpoints.clone())
        .and_then(|builder| {
            builder
                .version_comparator(move |current, release| {
                    channel.offers(&current, &release.version)
                })
                .build()
        })
        .map_err(|e| e.to_string())?;

    match updater.check().await {
        Ok(Some(update)) => Ok(Some(DesktopUpdate::Signed(SignedUpdate {
            current_version: update.current_version.clone(),
            version: update.version.clone(),
            body: update.body.clone(),
            raw_json: update.raw_json.clone(),
            rid: webview.resources_table().add(update),
        }))),
        Ok(None) => Ok(None),
        Err(Error::ReleaseNotFound) => {
            confirm_missing_desktop_feeds(&endpoints).await?;
            Ok(None)
        }
        Err(e) => Err(e.to_string()),
    }
}

/// Tauri returns ReleaseNotFound for both missing manifests and HTTP outages.
/// Check the status only on that error so ordinary checks make a single request
/// to each feed and the signed installer still uses Tauri's normal download.
#[cfg(desktop)]
async fn confirm_missing_desktop_feeds(endpoints: &[url::Url]) -> Result<(), String> {
    let client = crate::http::client_builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|e| e.to_string())?;
    for endpoint in endpoints {
        let status = client
            .get(endpoint.clone())
            .header(reqwest::header::ACCEPT, "application/json")
            .send()
            .await
            .map_err(|e| e.to_string())?
            .status();
        if status != reqwest::StatusCode::NOT_FOUND {
            return Err(format!(
                "No update manifest received. Feed returned HTTP {status}."
            ));
        }
    }
    Ok(())
}

#[cfg(any(mobile, target_os = "linux", test))]
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct AppUpdate {
    pub version: String,
    /// The package download or release page.
    pub url: String,
    pub notes: Option<String>,
}

#[cfg(any(mobile, target_os = "linux", test))]
#[derive(Deserialize)]
struct Feed {
    version: String,
    #[serde(default)]
    notes: Option<String>,
}

#[cfg(any(mobile, target_os = "linux", test))]
enum DownloadTarget {
    #[cfg(any(mobile, test))]
    Android(&'static str),
    #[cfg(any(mobile, test))]
    Ios,
    #[cfg(any(target_os = "linux", test))]
    Flatpak,
}

/// The release's APK name for this CPU, as the release workflow names them.
#[cfg(any(mobile, test))]
fn apk_arch(arch: &str) -> Option<&'static str> {
    match arch {
        "aarch64" => Some("arm64"),
        "arm" => Some("armv7"),
        _ => None,
    }
}

/// Choose the package URL for this release and installation type.
#[cfg(any(mobile, target_os = "linux", test))]
fn decide(
    channel: UpdateChannel,
    current: &str,
    feed: &str,
    target: DownloadTarget,
) -> Option<AppUpdate> {
    let feed: Feed = serde_json::from_str(feed).ok()?;
    let latest = semver::Version::parse(feed.version.trim().trim_start_matches('v')).ok()?;
    let current = semver::Version::parse(current.trim().trim_start_matches('v')).ok()?;
    if !channel.offers(&current, &latest) {
        return None;
    }
    let url = match target {
        #[cfg(any(mobile, test))]
        DownloadTarget::Ios => {
            format!("{RELEASES}/download/v{latest}/ReacherCM_{latest}_ios_arm64_unsigned.ipa")
        }
        #[cfg(any(mobile, test))]
        DownloadTarget::Android(arch) => match apk_arch(arch) {
            Some(a) => format!("{RELEASES}/download/v{latest}/ReacherCM_{latest}_android_{a}.apk"),
            None => format!("{RELEASES}/tag/v{latest}"),
        },
        #[cfg(any(target_os = "linux", test))]
        DownloadTarget::Flatpak => {
            format!("{RELEASES}/download/v{latest}/ReacherCM_{latest}_amd64.flatpak")
        }
    };
    Some(AppUpdate {
        version: latest.to_string(),
        url,
        notes: feed.notes,
    })
}

#[cfg(mobile)]
#[tauri::command]
pub async fn app_update_check(
    app: tauri::AppHandle,
    channel: UpdateChannel,
) -> Result<Option<AppUpdate>, String> {
    let (target, current) = if cfg!(target_os = "ios") {
        // The iOS bundle config uses a numeric marketing version. The crate
        // version retains the Dev or Nightly suffix stamped before packaging.
        (DownloadTarget::Ios, env!("CARGO_PKG_VERSION").to_owned())
    } else {
        (
            DownloadTarget::Android(std::env::consts::ARCH),
            app.package_info().version.to_string(),
        )
    };
    check_download_update(channel, &current, target).await
}

#[cfg(any(mobile, target_os = "linux"))]
async fn check_download_update(
    channel: UpdateChannel,
    current: &str,
    target: DownloadTarget,
) -> Result<Option<AppUpdate>, String> {
    let client = crate::http::client_builder()
        .timeout(std::time::Duration::from_secs(20))
        .build()
        .map_err(|e| e.to_string())?;
    for endpoint in channel.endpoints() {
        let response = client
            .get(endpoint)
            .send()
            .await
            .map_err(|e| e.to_string())?;
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            continue;
        }
        let body = response
            .error_for_status()
            .map_err(|e| e.to_string())?
            .text()
            .await
            .map_err(|e| e.to_string())?;
        #[cfg(target_os = "linux")]
        let is_flatpak = matches!(target, DownloadTarget::Flatpak);
        let update = decide(channel, current, &body, target);
        // Some historical releases and channels have no Flatpak asset.
        #[cfg(target_os = "linux")]
        if let Some(update) = &update {
            if is_flatpak && !flatpak_asset_available(&client, &update.url).await? {
                return Ok(None);
            }
        }
        return Ok(update);
    }
    Ok(None)
}

#[cfg(any(target_os = "linux", test))]
async fn flatpak_asset_available(client: &reqwest::Client, url: &str) -> Result<bool, String> {
    let response = client.head(url).send().await.map_err(|e| e.to_string())?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(false);
    }
    response.error_for_status().map_err(|e| e.to_string())?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANDROID_ARM64: DownloadTarget = DownloadTarget::Android("aarch64");
    const FEED_073: &str = r#"{"version":"0.7.3","notes":"VNC and logs","platforms":{}}"#;

    #[cfg(desktop)]
    #[tokio::test]
    async fn missing_desktop_feeds_are_distinct_from_outages() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let _ = rustls::crypto::ring::default_provider().install_default();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint: url::Url = format!("http://{}/feed", listener.local_addr().unwrap())
            .parse()
            .unwrap();
        let server = tokio::spawn(async move {
            for status in ["404 Not Found", "404 Not Found", "503 Service Unavailable"] {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut request = [0; 1024];
                assert_ne!(stream.read(&mut request).await.unwrap(), 0);
                stream
                    .write_all(
                        format!(
                            "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        )
                        .as_bytes(),
                    )
                    .await
                    .unwrap();
            }
        });

        confirm_missing_desktop_feeds(std::slice::from_ref(&endpoint))
            .await
            .unwrap();
        let error = confirm_missing_desktop_feeds(&[endpoint.clone(), endpoint])
            .await
            .unwrap_err();
        assert!(error.contains("503"), "{error}");
        server.await.unwrap();
    }

    #[test]
    fn channels_offer_only_their_own_newer_builds() {
        let current = Version::parse("26.11.1-dev.12").unwrap();
        let candidates = ["26.11.1", "26.11.1-dev.13", "26.11.1-dev.13.nightly"];
        let channels = [
            UpdateChannel::Release,
            UpdateChannel::Prerelease,
            UpdateChannel::Nightly,
        ];
        for (chosen, channel) in channels.into_iter().enumerate() {
            for (index, candidate) in candidates.into_iter().enumerate() {
                let candidate = Version::parse(candidate).unwrap();
                assert_eq!(channel.offers(&current, &candidate), chosen == index);
                assert!(!channel.offers(&candidate, &candidate));
            }
        }
        let nightly = Version::parse(candidates[2]).unwrap();
        let older_dev = Version::parse(candidates[1]).unwrap();
        let next_dev = Version::parse("26.11.1-dev.14").unwrap();
        assert!(!UpdateChannel::Prerelease.offers(&nightly, &older_dev));
        assert!(UpdateChannel::Prerelease.offers(&nightly, &next_dev));
    }

    #[test]
    fn offers_a_newer_version_with_the_phones_apk() {
        let u = decide(UpdateChannel::Release, "0.7.2", FEED_073, ANDROID_ARM64).unwrap();
        assert_eq!(u.version, "0.7.3");
        assert_eq!(u.url, "https://github.com/rsipka/ReacherCM/releases/download/v0.7.3/ReacherCM_0.7.3_android_arm64.apk");
        assert_eq!(u.notes.as_deref(), Some("VNC and logs"));
        assert!(decide(
            UpdateChannel::Release,
            "0.7.2",
            FEED_073,
            DownloadTarget::Android("arm")
        )
        .unwrap()
        .url
        .ends_with("ReacherCM_0.7.3_android_armv7.apk"));
    }

    #[test]
    fn flatpak_uses_the_bundle_for_the_selected_channel() {
        let feed = r#"{"version":"v26.11.1-dev.14","notes":"Fixes"}"#;
        let update = decide(
            UpdateChannel::Prerelease,
            "26.11.1-dev.13",
            feed,
            DownloadTarget::Flatpak,
        )
        .unwrap();
        assert_eq!(
            update.url,
            "https://github.com/rsipka/ReacherCM/releases/download/v26.11.1-dev.14/ReacherCM_26.11.1-dev.14_amd64.flatpak"
        );
        assert_eq!(update.notes.as_deref(), Some("Fixes"));
        assert_eq!(
            decide(
                UpdateChannel::Release,
                "26.11.1-dev.13",
                feed,
                DownloadTarget::Flatpak
            ),
            None
        );
        assert_eq!(
            decide(
                UpdateChannel::Prerelease,
                "26.11.1-dev.14",
                feed,
                DownloadTarget::Flatpak
            ),
            None
        );
    }

    #[tokio::test]
    async fn flatpak_checks_for_an_asset_without_downloading_it() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let _ = rustls::crypto::ring::default_provider().install_default();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}/bundle.flatpak", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            for status in ["200 OK", "404 Not Found", "503 Service Unavailable"] {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut request = [0; 1024];
                let bytes = stream.read(&mut request).await.unwrap();
                assert!(request[..bytes].starts_with(b"HEAD /bundle.flatpak "));
                stream
                    .write_all(
                        format!(
                            "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        )
                        .as_bytes(),
                    )
                    .await
                    .unwrap();
            }
        });

        let client = crate::http::client_builder().build().unwrap();
        assert!(flatpak_asset_available(&client, &endpoint).await.unwrap());
        assert!(!flatpak_asset_available(&client, &endpoint).await.unwrap());
        assert!(flatpak_asset_available(&client, &endpoint)
            .await
            .unwrap_err()
            .contains("503"));
        server.await.unwrap();
    }

    #[test]
    fn same_or_older_is_not_an_update() {
        assert_eq!(
            decide(UpdateChannel::Release, "0.7.3", FEED_073, ANDROID_ARM64),
            None
        );
        assert_eq!(
            decide(UpdateChannel::Release, "0.8.0", FEED_073, ANDROID_ARM64),
            None
        );
        // Compared as versions, not text: 0.7.10 is newer than 0.7.9.
        assert!(decide(
            UpdateChannel::Release,
            "0.7.9",
            r#"{"version":"0.7.10"}"#,
            ANDROID_ARM64
        )
        .is_some());
        assert_eq!(
            decide(
                UpdateChannel::Release,
                "0.7.10",
                r#"{"version":"0.7.9"}"#,
                ANDROID_ARM64
            ),
            None
        );
    }

    #[test]
    fn ios_offers_the_ipa_for_the_selected_channel() {
        let current = "26.11.1-dev.13";
        let nightly = r#"{"version":"26.11.1-dev.14.nightly"}"#;
        let offer = decide(
            UpdateChannel::Nightly,
            current,
            nightly,
            DownloadTarget::Ios,
        )
        .unwrap();
        assert_eq!(
            offer.url,
            "https://github.com/rsipka/ReacherCM/releases/download/v26.11.1-dev.14.nightly/ReacherCM_26.11.1-dev.14.nightly_ios_arm64_unsigned.ipa"
        );
        assert!(decide(
            UpdateChannel::Prerelease,
            current,
            nightly,
            DownloadTarget::Ios
        )
        .is_none());
        assert!(decide(
            UpdateChannel::Nightly,
            &offer.version,
            nightly,
            DownloadTarget::Ios
        )
        .is_none());
    }

    #[test]
    fn a_cpu_without_an_apk_gets_the_release_page() {
        let u = decide(
            UpdateChannel::Release,
            "0.7.2",
            FEED_073,
            DownloadTarget::Android("x86_64"),
        )
        .unwrap();
        assert_eq!(
            u.url,
            "https://github.com/rsipka/ReacherCM/releases/tag/v0.7.3"
        );
    }

    /// Whatever the feed says, the link stays on Reach's own releases.
    #[test]
    fn the_feed_cannot_choose_the_link() {
        for v in [
            "0.9.0/../../evil",
            "1.0.0?x=https://evil.example",
            "https://evil.example/x.apk",
            "9.9.9 ",
            "not a version",
            "",
        ] {
            let feed = serde_json::json!({ "version": v }).to_string();
            if let Some(u) = decide(UpdateChannel::Release, "0.7.2", &feed, ANDROID_ARM64) {
                assert!(
                    u.url.starts_with(
                        "https://github.com/rsipka/ReacherCM/releases/download/v9.9.9/"
                    ),
                    "{v}: {}",
                    u.url
                );
            }
        }
        assert_eq!(
            decide(UpdateChannel::Release, "0.7.2", "not json", ANDROID_ARM64),
            None
        );
        assert_eq!(
            decide(
                UpdateChannel::Release,
                "0.7.2",
                r#"{"notes":"no version"}"#,
                ANDROID_ARM64
            ),
            None
        );
    }
}
