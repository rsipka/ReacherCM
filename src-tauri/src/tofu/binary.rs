//! OpenTofu binaries that Reach owns.
//!
//! OpenTofu is one static binary per platform, so the honest way to run it
//! is the way tenv does: download the release for this OS and CPU into a
//! directory Reach controls, verify it against the publisher-signed checksum
//! manifest, and run it by absolute path. No "restart the app",
//! and the version that ran is a fact, not a guess.
//!
//! Which version runs is the project's decision. A `.opentofu-version` file
//! (tenv's convention) pins it exactly; an exact `required_version` in the
//! HCL does the same. Without a pin the newest managed version is used, and
//! only when nothing is managed at all does a `tofu` on PATH get a turn.
//!
//! Terraform is the other engine a project can choose. Its licence (BSL)
//! does not allow passing it on, so the app never downloads or ships it:
//! a project set to Terraform runs the `terraform` already installed on
//! this computer. "Automatic" keeps the old order and ends with a
//! `terraform` on PATH when there is no OpenTofu at all.

use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::tofu::types::TofuEngine;

const RELEASES: &str = "https://github.com/opentofu/opentofu/releases/download";
const LATEST_API: &str = "https://api.github.com/repos/opentofu/opentofu/releases/latest";
const PIN_FILE: &str = ".opentofu-version";
/// tfenv's pin file. Terraform is never downloaded here, so this pin is
/// only compared with the installed version and reported.
const TERRAFORM_PIN_FILE: &str = ".terraform-version";
const SIGNING_WORKFLOW: &str = "https://github.com/opentofu/opentofu/.github/workflows/release.yml@refs/heads";
const SIGNING_ISSUER: &str = "https://token.actions.githubusercontent.com";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum BinarySource {
    /// Downloaded and verified by Reach, under the tools directory.
    Managed,
    /// Whatever `tofu` (or `terraform`) the PATH offers.
    Path,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedBinary {
    pub path: PathBuf,
    /// Known exactly for a managed binary; read from `--version` for PATH.
    pub version: Option<String>,
    pub source: BinarySource,
    /// Which program this is: OpenTofu or Terraform (never Auto).
    pub engine: TofuEngine,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BinaryStatus {
    pub resolved: Option<ResolvedBinary>,
    /// Managed versions on disk, newest first.
    pub installed: Vec<String>,
    /// What the project asked for, and where it said so.
    pub pinned: Option<String>,
    pub pin_source: Option<String>,
    /// A `tofu` on PATH exists, so "use system" is a real choice.
    pub path_available: bool,
    /// The engine the project chose.
    pub engine: TofuEngine,
    /// The `terraform` installed on this computer, if any.
    pub terraform: Option<ResolvedBinary>,
    /// The version `.terraform-version` asks for.
    pub terraform_pin: Option<String>,
}

#[derive(Debug)]
pub enum ResolveError {
    /// The project pins a version Reach has not downloaded yet.
    PinnedNotInstalled(String),
    NotFound,
    /// The project is set to Terraform and none is installed.
    TerraformNotFound,
}

impl ResolveError {
    pub fn message(&self) -> String {
        match self {
            ResolveError::PinnedNotInstalled(v) => format!(
                "This project pins OpenTofu {}, which is not installed yet. Run Plan or install it from the version menu.",
                v
            ),
            ResolveError::NotFound => "Neither OpenTofu nor Terraform was found on this computer.".to_string(),
            ResolveError::TerraformNotFound => {
                "This project is set to Terraform, but no terraform program was found on this computer. Install Terraform, or switch the project to OpenTofu.".to_string()
            }
        }
    }
}

pub fn managed_root() -> PathBuf {
    crate::app_data_dir().join("tools").join("opentofu")
}

fn exe_name() -> &'static str {
    if cfg!(windows) {
        "tofu.exe"
    } else {
        "tofu"
    }
}

fn managed_binary(version: &str) -> PathBuf {
    managed_root().join(version).join(exe_name())
}

fn parse_version(version: &str) -> Result<semver::Version, String> {
    let version = version.trim();
    version.strip_prefix('v').unwrap_or(version).parse().map_err(|_| "Invalid OpenTofu release version".into())
}

fn signing_identity(version: &semver::Version) -> String {
    let prerelease = version.pre.as_str();
    let branch = if prerelease.starts_with("alpha") || prerelease.starts_with("beta") {
        "main".to_string()
    } else {
        format!("v{}.{}", version.major, version.minor)
    };
    format!("{SIGNING_WORKFLOW}/{branch}")
}

/// `1.11.4` → `[1, 11, 4]`, for ordering. Pre-release suffixes sort last.
fn version_key(v: &str) -> (Vec<u64>, bool) {
    let (core, pre) = match v.split_once('-') {
        Some((c, _)) => (c, true),
        None => (v, false),
    };
    let nums = core.split('.').map(|p| p.parse::<u64>().unwrap_or(0)).collect();
    (nums, !pre)
}

pub fn installed_versions() -> Vec<String> {
    let mut out: Vec<String> = match std::fs::read_dir(managed_root()) {
        Ok(rd) => rd
            .filter_map(|e| e.ok())
            .filter(|e| e.path().join(exe_name()).is_file())
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|v| v.parse::<semver::Version>().is_ok())
            .collect(),
        Err(_) => Vec::new(),
    };
    out.sort_by_cached_key(|v| std::cmp::Reverse(version_key(v)));
    out
}

/// A version the project pins, and the file that says so.
///
/// `.opentofu-version` wins. Failing that, an *exact* `required_version`
/// (`= 1.9.0` or plain `1.9.0`) counts; a range like `>= 1.6` is a
/// constraint, not a choice, and is left to the default.
pub fn pinned_version(project_dir: &Path) -> Option<(String, &'static str)> {
    if let Ok(text) = std::fs::read_to_string(project_dir.join(PIN_FILE)) {
        let v = text.trim().trim_start_matches('v').to_string();
        if !v.is_empty() {
            return Some((v, PIN_FILE));
        }
    }
    let entries = std::fs::read_dir(project_dir).ok()?;
    for entry in entries.filter_map(|e| e.ok()) {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("tf") {
            continue;
        }
        if let Ok(text) = std::fs::read_to_string(&path) {
            if let Some(v) = exact_required_version(&text) {
                return Some((v, "required_version"));
            }
        }
    }
    None
}

/// The version out of `required_version = "..."` when it is exact.
pub fn exact_required_version(hcl: &str) -> Option<String> {
    for line in hcl.lines() {
        let l = line.trim();
        let Some(rest) = l.strip_prefix("required_version") else { continue };
        let rest = rest.trim_start().strip_prefix('=')?.trim();
        let quoted = rest.trim_matches('"').trim();
        let v = quoted.strip_prefix('=').map(str::trim).unwrap_or(quoted);
        if v.is_empty() || v.starts_with(['>', '<', '~', '!']) {
            return None;
        }
        if v.chars().all(|c| c.is_ascii_digit() || c == '.') {
            return Some(v.to_string());
        }
        return None;
    }
    None
}

/// Folders programs are often installed in that a desktop app's PATH can
/// miss (a macOS app gets no shell PATH; tfenv and asdf use shims).
fn extra_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(home) = dirs_home() {
        for d in [".tfenv/bin", ".tofuenv/bin", ".asdf/shims", ".local/bin", "bin", ".tenv/bin"] {
            dirs.push(home.join(d));
        }
    }
    for d in ["/usr/local/bin", "/opt/homebrew/bin", "/home/linuxbrew/.linuxbrew/bin", "/usr/bin", "/snap/bin"] {
        dirs.push(PathBuf::from(d));
    }
    dirs
}

fn dirs_home() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
}

/// A program by name: on PATH first, then in the usual install folders.
pub fn find_program(name: &str) -> Option<PathBuf> {
    if let Ok(p) = which::which(name) {
        return Some(p);
    }
    let file = if cfg!(windows) { format!("{}.exe", name) } else { name.to_string() };
    extra_dirs().into_iter().map(|d| d.join(&file)).find(|p| p.is_file())
}

/// `tofu version` / `terraform version` → "1.9.5".
fn program_version(bin: &Path) -> Option<String> {
    let o = std::process::Command::new(bin).arg("version").output().ok()?;
    let s = String::from_utf8_lossy(&o.stdout);
    s.lines()
        .next()
        .and_then(|l| l.split_whitespace().last())
        .map(|v| v.trim_start_matches('v').to_string())
}

fn path_tofu() -> Option<ResolvedBinary> {
    let bin = find_program("tofu")?;
    let version = program_version(&bin);
    Some(ResolvedBinary { path: bin, version, source: BinarySource::Path, engine: TofuEngine::Opentofu })
}

/// The `terraform` installed on this computer.
pub fn path_terraform() -> Option<ResolvedBinary> {
    let bin = find_program("terraform")?;
    let version = program_version(&bin);
    Some(ResolvedBinary { path: bin, version, source: BinarySource::Path, engine: TofuEngine::Terraform })
}

fn path_binary() -> Option<ResolvedBinary> {
    path_tofu().or_else(path_terraform)
}

/// What `.terraform-version` asks for.
pub fn terraform_pin(project_dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(project_dir.join(TERRAFORM_PIN_FILE)).ok()?;
    let v = text.trim().trim_start_matches('v').to_string();
    (!v.is_empty()).then_some(v)
}

/// The binary a project should run, with the old automatic choice.
pub fn resolve(project_dir: Option<&Path>) -> Result<ResolvedBinary, ResolveError> {
    resolve_opentofu(project_dir, true)
}

/// The binary for a project's chosen engine.
pub fn resolve_engine(project_dir: Option<&Path>, engine: TofuEngine) -> Result<ResolvedBinary, ResolveError> {
    match engine {
        TofuEngine::Auto => resolve_opentofu(project_dir, true),
        TofuEngine::Opentofu => resolve_opentofu(project_dir, false),
        TofuEngine::Terraform => path_terraform().ok_or(ResolveError::TerraformNotFound),
    }
}

fn resolve_opentofu(project_dir: Option<&Path>, terraform_last: bool) -> Result<ResolvedBinary, ResolveError> {
    if let Some((v, _)) = project_dir.and_then(pinned_version) {
        if v.parse::<semver::Version>().is_err() {
            return Err(ResolveError::PinnedNotInstalled(v));
        }
        let p = managed_binary(&v);
        if p.is_file() {
            return Ok(ResolvedBinary { path: p, version: Some(v), source: BinarySource::Managed, engine: TofuEngine::Opentofu });
        }
        // A PATH tofu of exactly that version honours the pin too.
        if let Some(pb) = path_tofu() {
            if pb.version.as_deref() == Some(v.as_str()) {
                return Ok(pb);
            }
        }
        return Err(ResolveError::PinnedNotInstalled(v));
    }
    if let Some(v) = installed_versions().into_iter().next() {
        return Ok(ResolvedBinary {
            path: managed_binary(&v),
            version: Some(v),
            source: BinarySource::Managed,
            engine: TofuEngine::Opentofu,
        });
    }
    let found = if terraform_last { path_binary() } else { path_tofu() };
    found.ok_or(ResolveError::NotFound)
}

pub fn status(project_dir: Option<&Path>) -> BinaryStatus {
    status_for(project_dir, TofuEngine::Auto)
}

pub fn status_for(project_dir: Option<&Path>, engine: TofuEngine) -> BinaryStatus {
    let (pinned, pin_source) = match project_dir.and_then(pinned_version) {
        Some((v, s)) => (Some(v), Some(s.to_string())),
        None => (None, None),
    };
    BinaryStatus {
        resolved: resolve_engine(project_dir, engine).ok(),
        installed: installed_versions(),
        pinned,
        pin_source,
        path_available: path_tofu().is_some(),
        engine,
        terraform: path_terraform(),
        terraform_pin: project_dir.and_then(terraform_pin),
    }
}

pub fn write_pin(project_dir: &Path, version: Option<&str>) -> Result<(), String> {
    let file = project_dir.join(PIN_FILE);
    match version {
        Some(v) => std::fs::write(&file, format!("{}\n", parse_version(v)?)).map_err(|e| e.to_string()),
        None => match std::fs::remove_file(&file) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.to_string()),
        },
    }
}

pub fn remove(version: &str) -> Result<(), String> {
    let version = parse_version(version)?.to_string();
    let dir = managed_root().join(&version);
    if !dir.join(exe_name()).is_file() {
        return Err(format!("OpenTofu {} is not installed", version));
    }
    std::fs::remove_dir_all(dir).map_err(|e| e.to_string())
}

/// The release asset for a platform, as OpenTofu names them.
pub fn asset_name(version: &str, os: &str, arch: &str) -> Option<String> {
    let os = match os {
        "windows" => "windows",
        "macos" => "darwin",
        "linux" => "linux",
        _ => return None,
    };
    let arch = match arch {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        "x86" => "386",
        "arm" => "arm",
        _ => return None,
    };
    let ext = if os == "windows" { "zip" } else { "tar.gz" };
    Some(format!("tofu_{}_{}_{}.{}", version, os, arch, ext))
}

/// The checksum for one asset out of a `SHA256SUMS` file.
pub fn sum_for(sums: &str, asset: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let mut parts = line.split_whitespace();
        let hash = parts.next()?;
        let name = parts.next()?.trim_start_matches('*');
        (name == asset).then(|| hash.to_ascii_lowercase())
    })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{:02x}", b)).collect()
}

async fn client() -> Result<reqwest::Client, String> {
    crate::http::client_builder()
        .user_agent(crate::USER_AGENT)
        .build()
        .map_err(|e| e.to_string())
}

pub async fn latest_version() -> Result<String, String> {
    let c = client().await?;
    let v: serde_json::Value = c
        .get(LATEST_API)
        .send()
        .await
        .map_err(|e| format!("Could not reach GitHub: {}", e))?
        .error_for_status()
        .map_err(|e| format!("GitHub answered {}", e))?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    let tag = v.get("tag_name")
        .and_then(|t| t.as_str())
        .ok_or_else(|| "GitHub's latest release has no tag".to_string())?;
    Ok(parse_version(tag)?.to_string())
}

async fn download_release(c: &reqwest::Client, version: &str, asset: &str) -> Result<reqwest::Response, String> {
    c.get(format!("{RELEASES}/v{version}/{asset}"))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|e| format!("Could not download {asset}: {e}"))
}

async fn signed_checksums(c: &reqwest::Client, version: &semver::Version) -> Result<String, String> {
    let cosign = which::which(if cfg!(windows) { "cosign.exe" } else { "cosign" }).map_err(|_| {
        "Install Sigstore Cosign and add it to PATH to verify OpenTofu, or use a system OpenTofu installation.".to_string()
    })?;
    let cosign = std::path::absolute(cosign).map_err(|e| e.to_string())?;
    let scratch = crate::private_tmp_dir("opentofu").map_err(|e| e.to_string())?;
    let dir = tempfile::tempdir_in(scratch).map_err(|e| e.to_string())?;
    let release = version.to_string();
    let base = format!("tofu_{version}_SHA256SUMS");
    for suffix in ["", ".sig", ".pem"] {
        let asset = format!("{base}{suffix}");
        let bytes = download_release(c, &release, &asset).await?.bytes().await.map_err(|e| e.to_string())?;
        std::fs::write(dir.path().join(asset), bytes).map_err(|e| e.to_string())?;
    }

    // Match the exact release workflow and GitHub Actions OIDC issuer
    // documented by OpenTofu. Cosign verifies the signature and trust chain.
    let mut verify = super::runner::silent_async_command(cosign);
    verify.current_dir(dir.path()).kill_on_drop(true).args([
        "verify-blob", "--certificate-identity", &signing_identity(version),
        "--certificate-oidc-issuer", SIGNING_ISSUER,
        "--signature", &format!("{base}.sig"), "--certificate", &format!("{base}.pem"), &base,
    ]);
    let result = tokio::time::timeout(Duration::from_secs(60), verify.output())
        .await
        .map_err(|_| "Cosign timed out verifying OpenTofu".to_string())?
        .map_err(|e| format!("Could not run Cosign: {e}"))?;
    if !result.status.success() {
        return Err(format!("OpenTofu signature verification failed: {}", String::from_utf8_lossy(&result.stderr).trim()));
    }
    std::fs::read_to_string(dir.path().join(base)).map_err(|e| e.to_string())
}

/// Download, verify and unpack one version. Says what it is doing through
/// `progress`; returns the version installed.
pub async fn install(
    version: Option<String>,
    progress: impl Fn(&str),
) -> Result<String, String> {
    let release = match version {
        Some(v) => parse_version(&v)?,
        None => {
            progress("Asking GitHub for the latest release…");
            parse_version(&latest_version().await?)?
        }
    };
    let version = release.to_string();
    if managed_binary(&version).is_file() {
        progress(&format!("OpenTofu {} is already installed.", version));
        return Ok(version);
    }
    let asset = asset_name(&version, std::env::consts::OS, std::env::consts::ARCH)
        .ok_or_else(|| format!("No OpenTofu build for {} {}", std::env::consts::OS, std::env::consts::ARCH))?;
    let c = client().await?;

    progress("Verifying OpenTofu's signature on SHA256SUMS…");
    let sums = signed_checksums(&c, &release).await?;
    let want = sum_for(&sums, &asset).ok_or_else(|| format!("{} is not listed in SHA256SUMS", asset))?;
    progress(&format!("Downloading {}…", asset));
    let bytes = download_release(&c, &version, &asset).await?
        .bytes()
        .await
        .map_err(|e| e.to_string())?;
    let got = hex(&Sha256::digest(&bytes));
    if got != want {
        return Err(format!(
            "Checksum mismatch for {}: expected {}, got {}. Nothing was installed.",
            asset, want, got
        ));
    }

    progress("Unpacking…");
    let dir = managed_root().join(&version);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let target = dir.join(exe_name());
    let data = extract_tofu(&bytes, asset.ends_with(".zip"))?;
    let mut staged = tempfile::NamedTempFile::new_in(&dir).map_err(|e| e.to_string())?;
    staged.write_all(&data).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        staged.as_file().set_permissions(std::fs::Permissions::from_mode(0o755))
            .map_err(|e| e.to_string())?;
    }
    match staged.persist_noclobber(&target) {
        Ok(_) => {}
        Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists && target.is_file() => {}
        Err(e) => return Err(e.to_string()),
    }
    progress(&format!("OpenTofu {} installed at {}", version, target.display()));
    Ok(version)
}

/// The `tofu` executable out of a release archive.
fn extract_tofu(bytes: &[u8], is_zip: bool) -> Result<Vec<u8>, String> {
    let wanted = exe_name();
    if is_zip {
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
        for i in 0..zip.len() {
            let mut f = zip.by_index(i).map_err(|e| e.to_string())?;
            if f.name().is_ok_and(|n| n == wanted) {
                let mut out = Vec::with_capacity(f.size() as usize);
                f.read_to_end(&mut out).map_err(|e| e.to_string())?;
                return Ok(out);
            }
        }
    } else {
        let gz = flate2::read::GzDecoder::new(bytes);
        let mut tar = tar::Archive::new(gz);
        for entry in tar.entries().map_err(|e| e.to_string())? {
            let mut e = entry.map_err(|e| e.to_string())?;
            let name = e.path().map_err(|e| e.to_string())?.to_string_lossy().to_string();
            if name == wanted || name.ends_with(&format!("/{}", wanted)) {
                let mut out = Vec::new();
                e.read_to_end(&mut out).map_err(|e| e.to_string())?;
                return Ok(out);
            }
        }
    }
    Err(format!("The archive does not contain {}", wanted))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("reach-binary-{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn asset_names_follow_the_release_convention() {
        assert_eq!(asset_name("1.11.4", "windows", "x86_64").unwrap(), "tofu_1.11.4_windows_amd64.zip");
        assert_eq!(asset_name("1.11.4", "macos", "aarch64").unwrap(), "tofu_1.11.4_darwin_arm64.tar.gz");
        assert_eq!(asset_name("1.11.4", "linux", "x86_64").unwrap(), "tofu_1.11.4_linux_amd64.tar.gz");
        assert!(asset_name("1.11.4", "freebsd", "x86_64").is_none());
    }

    #[test]
    fn signing_identity_is_bound_to_the_release_workflow_and_branch() {
        let workflow = "https://github.com/opentofu/opentofu/.github/workflows/release.yml@refs/heads";
        assert_eq!(signing_identity(&parse_version("v1.13.10").unwrap()), format!("{workflow}/v1.13"));
        assert_eq!(signing_identity(&parse_version("1.14.0-beta1").unwrap()), format!("{workflow}/main"));
        assert!(parse_version("../../tofu").is_err());
    }

    #[test]
    fn checksum_lookup_tolerates_binary_mode_markers() {
        let sums = "abc123  tofu_1.11.4_linux_amd64.tar.gz\nDEF456 *tofu_1.11.4_windows_amd64.zip\n";
        assert_eq!(sum_for(sums, "tofu_1.11.4_linux_amd64.tar.gz").as_deref(), Some("abc123"));
        assert_eq!(sum_for(sums, "tofu_1.11.4_windows_amd64.zip").as_deref(), Some("def456"));
        assert!(sum_for(sums, "tofu_1.11.4_darwin_arm64.tar.gz").is_none());
    }

    #[test]
    fn exact_required_version_only() {
        assert_eq!(exact_required_version("terraform {\n  required_version = \"1.9.0\"\n}").as_deref(), Some("1.9.0"));
        assert_eq!(exact_required_version("required_version = \"= 1.9.0\"").as_deref(), Some("1.9.0"));
        assert!(exact_required_version("required_version = \">= 1.6\"").is_none());
        assert!(exact_required_version("required_version = \"~> 1.9\"").is_none());
        assert!(exact_required_version("provider \"aws\" {}").is_none());
    }

    #[test]
    fn the_pin_file_beats_the_hcl() {
        let d = scratch("pin");
        std::fs::write(d.join("main.tf"), "terraform {\n  required_version = \"1.8.0\"\n}\n").unwrap();
        assert_eq!(pinned_version(&d), Some(("1.8.0".into(), "required_version")));
        std::fs::write(d.join(".opentofu-version"), "v1.11.4\n").unwrap();
        assert_eq!(pinned_version(&d), Some(("1.11.4".into(), ".opentofu-version")));
        write_pin(&d, None).unwrap();
        assert_eq!(pinned_version(&d), Some(("1.8.0".into(), "required_version")));
        write_pin(&d, Some("1.10.0")).unwrap();
        assert_eq!(pinned_version(&d).unwrap().0, "1.10.0");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn versions_order_newest_first_and_prereleases_last() {
        let mut v = vec!["1.9.0", "1.11.4", "1.11.0-beta1", "1.10.10", "1.11.10"];
        v.sort_by_cached_key(|v| std::cmp::Reverse(version_key(v)));
        assert_eq!(v, vec!["1.11.10", "1.11.4", "1.11.0-beta1", "1.10.10", "1.9.0"]);
    }

    /// The real thing: GitHub, the release asset, the checksums, the unpack.
    /// Ignored by default because it needs Cosign, the network and ~30 MB; run with
    /// `cargo test -- --ignored downloads_and_verifies`.
    #[tokio::test]
    #[ignore]
    async fn downloads_and_verifies_the_latest_release() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let log = std::sync::Mutex::new(Vec::new());
        let v = install(None, |m| log.lock().unwrap().push(m.to_string())).await.expect("install");
        assert!(managed_binary(&v).is_file(), "binary at {}", managed_binary(&v).display());
        let log = log.into_inner().unwrap();
        assert!(log.iter().any(|l| l.contains("SHA256SUMS")), "verification happened: {:?}", log);
        let r = resolve(None).expect("resolves");
        assert_eq!(r.source, BinarySource::Managed);
        assert_eq!(r.version.as_deref(), Some(v.as_str()));
        let out = std::process::Command::new(&r.path).arg("version").output().expect("runs");
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(text.contains(&v), "tofu version says {} — got {}", v, text);
    }

    #[test]
    fn extracts_tofu_from_a_zip_and_nothing_else() {
        let mut buf = Vec::new();
        {
            let mut w = zip::ZipWriter::new(Cursor::new(&mut buf));
            let o = zip::write::SimpleFileOptions::default();
            w.start_file("LICENSE", o).unwrap();
            std::io::Write::write_all(&mut w, b"mpl").unwrap();
            w.start_file(exe_name(), o).unwrap();
            std::io::Write::write_all(&mut w, b"BINARY").unwrap();
            w.finish().unwrap();
        }
        assert_eq!(extract_tofu(&buf, true).unwrap(), b"BINARY");
    }

    #[test]
    fn extracts_tofu_from_a_tarball() {
        let mut tarbuf = Vec::new();
        {
            let mut t = tar::Builder::new(&mut tarbuf);
            let data = b"BINARY";
            let mut h = tar::Header::new_gnu();
            h.set_size(data.len() as u64);
            h.set_mode(0o755);
            h.set_cksum();
            t.append_data(&mut h, exe_name(), &data[..]).unwrap();
            t.finish().unwrap();
        }
        let mut gz = Vec::new();
        {
            let mut e = flate2::write::GzEncoder::new(&mut gz, flate2::Compression::fast());
            std::io::Write::write_all(&mut e, &tarbuf).unwrap();
            e.finish().unwrap();
        }
        assert_eq!(extract_tofu(&gz, false).unwrap(), b"BINARY");
    }
}
