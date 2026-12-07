//! Compare deployed Docker images with registry metadata from the engine host.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use bollard::models::{OciDescriptor, OciPlatform};
use bollard::query_parameters as q;
use futures_util::{stream, StreamExt};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::{Mutex, OnceCell};

use super::{Engine, Host};

#[derive(Debug, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum ImageUpdate {
    Available,
    Current,
    Pinned,
    NoRegistryDigest,
    Unavailable { error: String },
}

#[derive(Deserialize)]
struct Manifest {
    config: Option<OciDescriptor>,
    manifests: Option<Vec<OciDescriptor>>,
}

struct RegistryImage {
    digest: String,
    manifest: Manifest,
}

type Lookup = Result<Arc<RegistryImage>, String>;
type RegistryCache = Mutex<HashMap<String, Arc<OnceCell<Lookup>>>>;

impl Host {
    pub async fn image_updates(&self) -> Result<HashMap<String, ImageUpdate>, String> {
        if self.engine != Engine::Docker {
            return Err("Image update checks require Docker".into());
        }
        let containers = self.containers().await?;
        if containers.is_empty() {
            return Ok(HashMap::new());
        }
        let buildx = self.shell.run("docker buildx version", 10).await?;
        if !buildx.ok() {
            return Err(buildx.failure("Docker Buildx is required on this host"));
        }

        // Compose replicas and containers sharing a tag use the same registry result.
        let cache = RegistryCache::default();
        Ok(stream::iter(containers)
            .map(|row| async {
                let update = self
                    .image_update(&row.id, &cache)
                    .await
                    .unwrap_or_else(|error| ImageUpdate::Unavailable { error });
                (row.id, update)
            })
            .buffer_unordered(4)
            .collect()
            .await)
    }

    async fn image_update(
        &self,
        container: &str,
        cache: &RegistryCache,
    ) -> Result<ImageUpdate, String> {
        // Config.Image retains the original reference even after its tag moves.
        let inspect = tokio::time::timeout(
            Duration::from_secs(10),
            self.docker
                .inspect_container(container, None::<q::InspectContainerOptions>),
        )
        .await
        .map_err(|_| "Timed out inspecting the container")?
        .map_err(|e| e.to_string())?;
        let config = inspect.config.ok_or("Missing container config")?;
        let reference = config.image.ok_or("Missing container image reference")?;
        let deployed = inspect.image.ok_or("Missing deployed image ID")?;
        if reference.contains('@')
            || valid_digest(&reference)
            || (is_hex(&reference)
                && deployed
                    .strip_prefix("sha256:")
                    .is_some_and(|id| id.starts_with(&reference)))
        {
            return Ok(ImageUpdate::Pinned);
        }

        let (repository, tag) =
            tagged_repository(&reference).ok_or("Unsupported Docker image reference")?;
        let local = tokio::time::timeout(
            Duration::from_secs(10),
            self.docker.inspect_image(&deployed, None::<q::InspectImageOptions>),
        )
        .await
        .map_err(|_| "Timed out inspecting the deployed image")?
        .map_err(|e| e.to_string())?;
        let repo_digests = local.repo_digests.as_deref().unwrap_or_default();
        let has_repo_digest =
            |digest: &str| matching_repo_digests(repo_digests, &repository).any(|d| d == digest);
        let compose_name = config.labels.as_ref().and_then(|labels| {
            labels
                .get("com.docker.compose.project")
                .zip(labels.get("com.docker.compose.service"))
        });
        // Compose gives services built without an image field a local name.
        if tag == "latest"
            && compose_name.is_some_and(|(project, service)| {
                [
                    format!("{project}-{service}"),
                    format!("{project}_{service}"),
                ]
                .iter()
                .any(|name| repository == canonical_repository(name))
            })
        {
            return Ok(ImageUpdate::NoRegistryDigest);
        }
        if matching_repo_digests(repo_digests, &repository)
            .next()
            .is_none()
        {
            // Docker can remove the old image's repo digest when a pull moves the tag.
            // The tag's new local image can still establish the registry reference.
            let tagged = tokio::time::timeout(
                Duration::from_secs(10),
                self.docker.inspect_image(&reference, None::<q::InspectImageOptions>),
            )
            .await
            .map_err(|_| "Timed out inspecting the local image tag")?;
            let registry_tag = tagged
                .ok()
                .and_then(|image| image.repo_digests)
                .is_some_and(|digests| {
                    matching_repo_digests(&digests, &repository)
                        .next()
                        .is_some()
                });
            if !registry_tag {
                return Ok(ImageUpdate::NoRegistryDigest);
            }
        }

        let latest = self
            .registry_image(cache, format!("{repository}:{tag}"))
            .await?;
        if deployed == latest.digest || has_repo_digest(&latest.digest) {
            return Ok(ImageUpdate::Current);
        }

        let descriptor = inspect.image_manifest_descriptor;
        let platform = descriptor
            .as_ref()
            .and_then(|d| d.platform.clone())
            .unwrap_or(OciPlatform {
                os: local.os,
                architecture: local.architecture,
                variant: local.variant,
                os_version: local.os_version,
                ..Default::default()
            });
        let target = match &latest.manifest.manifests {
            Some(manifests) => platform_manifest(manifests, &platform)?,
            None => &latest.digest,
        };

        // The containerd store reports the deployed platform manifest digest.
        // The classic store uses the digest of the image config as the image ID.
        if let Some(digest) = descriptor.and_then(|d| d.digest) {
            return Ok(compare(&digest, target));
        }
        if local.descriptor.is_some() || has_repo_digest(&deployed) {
            return Err("Docker did not report the deployed platform manifest".into());
        }

        let image = if latest.manifest.manifests.is_some() {
            self.registry_image(cache, format!("{repository}@{target}"))
                .await?
        } else {
            latest
        };
        let config = image
            .manifest
            .config
            .as_ref()
            .and_then(|d| d.digest.as_deref())
            .filter(|d| valid_digest(d))
            .ok_or("Registry did not return an image config digest")?;
        Ok(compare(&deployed, config))
    }

    async fn registry_image(&self, cache: &RegistryCache, reference: String) -> Lookup {
        let entry = cache
            .lock()
            .await
            .entry(reference.clone())
            .or_default()
            .clone();
        entry
            .get_or_init(|| async {
                let output = self
                    .shell
                    .run(
                        &format!("docker buildx imagetools inspect --raw -- \"{reference}\""),
                        20,
                    )
                    .await?;
                if !output.ok() {
                    return Err(output.failure("Registry lookup"));
                }

                // Buildx writes the original bytes without adding a trailing newline.
                let digest: String = Sha256::digest(output.stdout.as_bytes())
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect();
                let digest = format!("sha256:{digest}");
                let manifest: Manifest = serde_json::from_str(&output.stdout)
                    .map_err(|e| format!("Could not read the registry manifest: {e}"))?;
                if manifest.manifests.is_none() && manifest.config.is_none() {
                    return Err("Registry did not return an image manifest".into());
                }
                Ok(Arc::new(RegistryImage { digest, manifest }))
            })
            .await
            .clone()
    }
}

fn compare(deployed: &str, latest: &str) -> ImageUpdate {
    if deployed == latest {
        ImageUpdate::Current
    } else {
        ImageUpdate::Available
    }
}

fn valid_digest(s: &str) -> bool {
    s.strip_prefix("sha256:")
        .is_some_and(|hex| hex.len() == 64 && is_hex(hex))
}

fn is_hex(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn tagged_repository(reference: &str) -> Option<(String, &str)> {
    // Allow Docker name and tag characters, including registry ports and IPv6.
    // Keep shell metacharacters out on both POSIX and Windows.
    if reference.is_empty()
        || reference.starts_with('-')
        || !reference
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-/:[]".contains(&b))
    {
        return None;
    }
    let last = reference.rfind('/').map_or(0, |pos| pos + 1);
    let (repo, tag) = reference[last..]
        .find(':')
        .map_or((reference, "latest"), |pos| {
            (&reference[..last + pos], &reference[last + pos + 1..])
        });
    (!repo.is_empty() && !tag.is_empty()).then(|| (canonical_repository(repo), tag))
}

fn canonical_repository(repo: &str) -> String {
    let (registry, path) = match repo.split_once('/') {
        Some((first, rest))
            if first.contains(['.', ':'])
                || first == "localhost"
                || first.bytes().any(|byte| byte.is_ascii_uppercase()) =>
        {
            (first, rest)
        }
        _ => ("docker.io", repo),
    };
    let registry = registry.to_ascii_lowercase();
    match registry.as_str() {
        "docker.io" | "index.docker.io" if !path.contains('/') => {
            format!("docker.io/library/{path}")
        }
        "index.docker.io" => format!("docker.io/{path}"),
        _ => format!("{registry}/{path}"),
    }
}

fn matching_repo_digests<'a>(
    digests: &'a [String],
    repository: &'a str,
) -> impl Iterator<Item = &'a str> {
    digests.iter().filter_map(move |entry| {
        let (repo, digest) = entry.split_once('@')?;
        (canonical_repository(repo) == repository && valid_digest(digest)).then_some(digest)
    })
}

fn platform_manifest<'a>(
    manifests: &'a [OciDescriptor],
    local: &OciPlatform,
) -> Result<&'a str, String> {
    if local.os.is_none() || local.architecture.is_none() {
        return Err("Docker did not report the deployed image platform".into());
    }
    let mut matches = manifests.iter().filter_map(|d| {
        let remote = d.platform.as_ref()?;
        if remote.os != local.os
            || remote.architecture != local.architecture
            || variant(remote) != variant(local)
            || os_build(remote) != os_build(local)
        {
            return None;
        }
        d.digest.as_deref().filter(|digest| valid_digest(digest))
    });
    let digest = matches
        .next()
        .ok_or("Registry has no matching image platform")?;
    if matches.any(|other| other != digest) {
        return Err("Registry has more than one manifest for the deployed platform".into());
    }
    Ok(digest)
}

fn variant(platform: &OciPlatform) -> &str {
    platform
        .variant
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(match platform.architecture.as_deref() {
            Some("arm64") => "v8",
            Some("arm") => "v7",
            Some("amd64") => "v1",
            _ => "",
        })
}

fn os_build(platform: &OciPlatform) -> Option<&str> {
    let version = platform.os_version.as_deref().filter(|s| !s.is_empty())?;
    if platform.os.as_deref() == Some("windows") {
        // Windows image revisions can change while the OS build stays compatible.
        Some(
            version
                .match_indices('.')
                .nth(2)
                .map_or(version, |(end, _)| &version[..end]),
        )
    } else {
        Some(version)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_the_configured_tag_and_registry_port() {
        assert_eq!(
            tagged_repository("alpine"),
            Some(("docker.io/library/alpine".into(), "latest"))
        );
        assert_eq!(
            tagged_repository("registry.example.com:5000/team/app:stable"),
            Some(("registry.example.com:5000/team/app".into(), "stable"))
        );
        assert_eq!(
            canonical_repository("index.docker.io/alpine"),
            "docker.io/library/alpine"
        );
        assert!(tagged_repository("app:%PATH%").is_none());
    }

    fn manifest(os: &str, arch: &str, variant: Option<&str>, hex: char) -> OciDescriptor {
        OciDescriptor {
            digest: Some(format!("sha256:{}", hex.to_string().repeat(64))),
            platform: Some(OciPlatform {
                os: Some(os.into()),
                architecture: Some(arch.into()),
                variant: variant.map(str::to_string),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    #[test]
    fn selects_the_deployed_platform_and_ignores_attestations() {
        let arm = manifest("linux", "arm64", Some("v8"), 'a');
        let amd = manifest("linux", "amd64", None, 'b');
        let attestation = manifest("unknown", "unknown", None, 'c');
        let local = OciPlatform {
            variant: None,
            ..arm.platform.clone().unwrap()
        };
        let manifests = [amd, attestation, arm.clone()];
        assert_eq!(
            platform_manifest(&manifests, &local).ok(),
            arm.digest.as_deref()
        );
        assert!(platform_manifest(&manifests[..2], &local).is_err());

        let ambiguous = [arm, manifest("linux", "arm64", None, 'd')];
        assert!(platform_manifest(&ambiguous, &local).is_err());
    }
}
