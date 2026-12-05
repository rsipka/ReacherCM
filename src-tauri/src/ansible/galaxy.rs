//! Search Ansible Galaxy (galaxy.ansible.com) for roles and collections.
//!
//! Roles come from the v1 API, which sorts by downloads. Collections come
//! from the v3 search, which has no download count and no useful order, so
//! the first matches are looked up in the collection index for their
//! download counts and sorted by them.

use futures_util::stream::{self, StreamExt};
use serde::{Deserialize, Serialize};

const GALAXY: &str = "https://galaxy.ansible.com";
/// Collections looked up for download counts per search.
const COLLECTION_CANDIDATES: usize = 40;
pub const RESULTS: usize = 25;

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct GalaxyItem {
    /// `namespace.name`, as `ansible-galaxy` installs it.
    pub fqn: String,
    pub description: String,
    pub version: Option<String>,
    pub downloads: Option<u64>,
    /// Collections only: in Galaxy's signed/certified set.
    pub signed: bool,
    pub url: String,
}

#[derive(Deserialize)]
struct RolePage {
    results: Vec<RoleJson>,
}

#[derive(Deserialize)]
struct RoleJson {
    #[serde(default)]
    username: String,
    name: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    download_count: Option<u64>,
    #[serde(default)]
    summary_fields: Option<RoleSummary>,
}

#[derive(Deserialize)]
struct RoleSummary {
    #[serde(default)]
    versions: Vec<RoleVersion>,
}

#[derive(Deserialize)]
struct RoleVersion {
    name: String,
}

#[derive(Deserialize)]
struct SearchPage {
    data: Vec<SearchHit>,
}

#[derive(Deserialize)]
struct SearchHit {
    collection_version: CollectionVersion,
    #[serde(default)]
    is_signed: bool,
}

#[derive(Deserialize)]
struct CollectionVersion {
    namespace: String,
    name: String,
    version: String,
    #[serde(default)]
    description: Option<String>,
}

#[derive(Deserialize)]
struct IndexEntry {
    #[serde(default)]
    download_count: Option<u64>,
}

fn url(path: &str, params: &[(&str, &str)]) -> Result<reqwest::Url, String> {
    reqwest::Url::parse_with_params(&format!("{}{}", GALAXY, path), params).map_err(|e| e.to_string())
}

fn clean(s: Option<String>) -> String {
    s.unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Roles matching `query`, most downloaded first.
pub async fn search_roles(client: &reqwest::Client, query: &str) -> Result<Vec<GalaxyItem>, String> {
    let page: RolePage = client
        .get(url(
            "/api/v1/roles/",
            &[("keywords", query), ("order_by", "-download_count"), ("page_size", &RESULTS.to_string())],
        )?)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Galaxy: {}", e))?
        .json()
        .await
        .map_err(|e| format!("Galaxy: {}", e))?;
    Ok(page
        .results
        .into_iter()
        .map(|r| GalaxyItem {
            fqn: format!("{}.{}", r.username, r.name),
            url: format!("{}/ui/standalone/roles/{}/{}/", GALAXY, r.username, r.name),
            description: clean(r.description),
            version: r.summary_fields.and_then(|s| s.versions.into_iter().next()).map(|v| v.name),
            downloads: r.download_count,
            signed: false,
        })
        .collect())
}

/// Collections matching `query`, most downloaded first.
pub async fn search_collections(client: &reqwest::Client, query: &str) -> Result<Vec<GalaxyItem>, String> {
    let page: SearchPage = client
        .get(url(
            "/api/v3/plugin/ansible/search/collection-versions/",
            &[
                ("keywords", query),
                ("is_highest", "true"),
                ("is_deprecated", "false"),
                ("repository_name", "published"),
                ("limit", &COLLECTION_CANDIDATES.to_string()),
            ],
        )?)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Galaxy: {}", e))?
        .json()
        .await
        .map_err(|e| format!("Galaxy: {}", e))?;
    let mut items: Vec<GalaxyItem> = stream::iter(page.data)
        .map(|hit| async move {
            let v = hit.collection_version;
            let downloads = client
                .get(format!(
                    "{}/api/v3/plugin/ansible/content/published/collections/index/{}/{}/",
                    GALAXY, v.namespace, v.name
                ))
                .send()
                .await
                .ok()
                .filter(|r| r.status().is_success())
                .map(|r| r.json::<IndexEntry>());
            let downloads = match downloads {
                Some(f) => f.await.ok().and_then(|e| e.download_count),
                None => None,
            };
            GalaxyItem {
                fqn: format!("{}.{}", v.namespace, v.name),
                url: format!("{}/ui/repo/published/{}/{}/", GALAXY, v.namespace, v.name),
                description: clean(v.description),
                version: Some(v.version),
                downloads,
                signed: hit.is_signed,
            }
        })
        .buffer_unordered(8)
        .collect()
        .await;
    rank(&mut items, query);
    items.truncate(RESULTS);
    Ok(items)
}

/// An exact name match first, then by downloads.
pub fn rank(items: &mut [GalaxyItem], query: &str) {
    let q = query.trim().to_lowercase();
    items.sort_by(|a, b| {
        let exact = |i: &GalaxyItem| i.fqn.rsplit('.').next().is_some_and(|n| n.eq_ignore_ascii_case(&q)) || i.fqn.eq_ignore_ascii_case(&q);
        exact(b)
            .cmp(&exact(a))
            .then(b.downloads.unwrap_or(0).cmp(&a.downloads.unwrap_or(0)))
            .then(a.fqn.cmp(&b.fqn))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(fqn: &str, downloads: u64) -> GalaxyItem {
        GalaxyItem { fqn: fqn.into(), description: String::new(), version: None, downloads: Some(downloads), signed: false, url: String::new() }
    }

    #[test]
    fn exact_names_then_downloads() {
        let mut items = vec![item("a.general", 900), item("b.nginx", 10), item("c.tools", 5000)];
        rank(&mut items, "nginx");
        assert_eq!(items.iter().map(|i| i.fqn.as_str()).collect::<Vec<_>>(), ["b.nginx", "c.tools", "a.general"]);
    }

    #[test]
    #[ignore = "needs the network"]
    fn live_search() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let client = crate::http::client();
        let roles = rt.block_on(search_roles(&client, "docker")).unwrap();
        assert!(!roles.is_empty());
        let cols = rt.block_on(search_collections(&client, "docker")).unwrap();
        println!("{:#?}", &cols[..3.min(cols.len())]);
        assert!(!cols.is_empty());
    }
}
