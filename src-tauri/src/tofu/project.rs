use std::path::Path;

/// Scaffold a new project directory with a starter main.tf.
pub fn scaffold_project(path: &str, name: &str) -> Result<(), String> {
    let dir = Path::new(path);
    std::fs::create_dir_all(dir).map_err(|e| format!("Failed to create directory: {}", e))?;

    let main_tf = dir.join("main.tf");
    if !main_tf.exists() {
        let content = format!(
            r#"# OpenTofu / Terraform project: {}
#
# Add your provider and resource configurations below.

terraform {{
  required_version = ">= 1.6.0"
}}
"#,
            name
        );
        std::fs::write(&main_tf, content).map_err(|e| format!("Failed to write main.tf: {}", e))?;
    }

    Ok(())
}

/// Which program an existing configuration was made for: its provider
/// lock file names the registry `init` used, and a version pin file names
/// the tool. Neither: automatic.
pub fn detect_engine(dir: &Path) -> crate::tofu::types::TofuEngine {
    use crate::tofu::types::TofuEngine;
    if let Ok(lock) = std::fs::read_to_string(dir.join(".terraform.lock.hcl")) {
        if lock.contains("registry.opentofu.org") {
            return TofuEngine::Opentofu;
        }
        if lock.contains("registry.terraform.io") {
            return TofuEngine::Terraform;
        }
    }
    if dir.join(".opentofu-version").is_file() || std::fs::read_dir(dir).map(|rd| rd.flatten().any(|e| e.path().extension().is_some_and(|x| x == "tofu"))).unwrap_or(false) {
        return TofuEngine::Opentofu;
    }
    if dir.join(".terraform-version").is_file() {
        return TofuEngine::Terraform;
    }
    TofuEngine::Auto
}

/// Folders that are never part of a project's own files: providers and
/// modules `init` downloads, and other tools' caches.
const SKIP_DIRS: &[&str] = &["node_modules", "__pycache__", "venv"];

/// Text files a project is made of. State (`*.tfstate*`) and the saved
/// plan are left out on purpose: they are outputs, may hold every secret
/// the resources have, and belong in a backend, not in the vault.
const EXTS: &[&str] = &[
    "tf", "tofu", "tfvars", "hcl", "tftpl", "tpl", "tftest", "json", "yml", "yaml", "md", "txt", "sh", "ps1", "py", "cfg", "conf", "ini", "toml",
];

/// Dotfiles that belong to a project: version pins, the provider lock
/// file and linter settings.
const DOTFILES: &[&str] = &[".terraform-version", ".opentofu-version", ".terraform.lock.hcl", ".tflint.hcl", ".terraform-docs.yml", ".gitignore"];

fn is_project_file(name: &str) -> bool {
    if name.starts_with('.') {
        return DOTFILES.contains(&name);
    }
    let lower = name.to_ascii_lowercase();
    if lower.contains(".tfstate") || lower == "crash.log" || lower.ends_with(".tfplan") {
        return false;
    }
    let ext = Path::new(&lower).extension().and_then(|e| e.to_str()).unwrap_or("");
    EXTS.contains(&ext)
}

/// The project's files, relative paths with `/`, subfolders included
/// (modules live there). `.terraform/` and other hidden folders are skipped.
pub fn list_project_files(dir: &Path) -> Vec<String> {
    const MAX_FILES: usize = 5000;
    const MAX_DEPTH: usize = 8;
    let mut files = Vec::new();
    let mut stack = vec![(dir.to_path_buf(), 0usize)];
    while let Some((d, depth)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else { continue };
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else { continue };
            let name = entry.file_name().to_string_lossy().to_string();
            let path = entry.path();
            if ft.is_dir() {
                if depth < MAX_DEPTH && !name.starts_with('.') && !SKIP_DIRS.contains(&name.as_str()) {
                    stack.push((path, depth + 1));
                }
                continue;
            }
            if !ft.is_file() || !is_project_file(&name) {
                continue;
            }
            let Ok(rel) = path.strip_prefix(dir) else { continue };
            files.push(rel.to_string_lossy().replace('\\', "/"));
            if files.len() >= MAX_FILES {
                files.sort();
                return files;
            }
        }
    }
    files.sort();
    files
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tofu::types::TofuEngine;

    #[test]
    fn guesses_the_engine_from_lock_file_and_pins() {
        let dir = std::env::temp_dir().join(format!("reach-tofu-engine-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(detect_engine(&dir), TofuEngine::Auto);
        std::fs::write(dir.join(".terraform-version"), "1.9.5\n").unwrap();
        assert_eq!(detect_engine(&dir), TofuEngine::Terraform);
        std::fs::write(dir.join(".terraform.lock.hcl"), "provider \"registry.opentofu.org/hashicorp/aws\" {}\n").unwrap();
        assert_eq!(detect_engine(&dir), TofuEngine::Opentofu);
        std::fs::write(dir.join(".terraform.lock.hcl"), "provider \"registry.terraform.io/hashicorp/aws\" {}\n").unwrap();
        assert_eq!(detect_engine(&dir), TofuEngine::Terraform);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn lists_project_files_and_leaves_out_state_and_caches() {
        let dir = std::env::temp_dir().join(format!("reach-tofu-files-{}", uuid::Uuid::new_v4()));
        let w = |rel: &str| {
            let p = dir.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "x").unwrap();
        };
        for f in [
            "main.tf",
            "prod.tfvars",
            "modules/vm/main.tf",
            "templates/cloud-init.yaml.tftpl",
            ".terraform-version",
            ".terraform.lock.hcl",
            "terraform.tfstate",
            "terraform.tfstate.backup",
            ".terraform/providers/x.tf",
            ".reach-plan",
            ".env",
            "image.png",
        ] {
            w(f);
        }
        let got = list_project_files(&dir);
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(
            got,
            vec![".terraform-version", ".terraform.lock.hcl", "main.tf", "modules/vm/main.tf", "prod.tfvars", "templates/cloud-init.yaml.tftpl"]
        );
    }
}
