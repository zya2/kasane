//! Collect files: copy a project and all its assets into one
//! folder with relative asset paths, so the folder can be moved
//! or handed over as-is (AE's "Collect Files").
//!
//! Layout:
//! ```text
//! dest_dir/
//!   <project name>.kasane   (sanitised; "project.kasane" if empty)
//!   assets/
//!     <asset files...>      (name collisions get _2, _3, ...)
//! ```
//! Missing asset files are not an error: they are skipped, the
//! saved project keeps their original path, and they are listed
//! in [`CollectReport::missing`] (use
//! [`collect_files_report`] to see them).

use crate::MediaError;
use kasane_core::Project;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct CollectReport {
    /// Path of the saved project file inside the destination.
    pub project_path: PathBuf,
    /// Asset files copied into `assets/` (destination paths).
    pub copied: Vec<PathBuf>,
    /// Assets whose source file did not exist, as
    /// `"name (path)"`; their paths are left unchanged in the
    /// saved project.
    pub missing: Vec<String>,
}

/// Collect `project` into `dest_dir` and return the saved
/// project file path. See the module docs for the layout and
/// the missing-asset policy.
pub fn collect_files(project: &Project, dest_dir: &Path) -> Result<PathBuf, MediaError> {
    Ok(collect_files_report(project, dest_dir)?.project_path)
}

/// [`collect_files`] with a full report (copied / missing).
pub fn collect_files_report(
    project: &Project,
    dest_dir: &Path,
) -> Result<CollectReport, MediaError> {
    let assets_dir = dest_dir.join("assets");
    std::fs::create_dir_all(&assets_dir)
        .map_err(|e| MediaError::Io(format!("{} を作成できません: {e}", assets_dir.display())))?;
    // Absolute destination so save_project relativises asset
    // paths against the project folder.
    let dest_abs = std::fs::canonicalize(dest_dir).unwrap_or_else(|_| dest_dir.to_path_buf());
    let assets_abs = dest_abs.join("assets");

    let mut stored = project.clone();
    let mut used_names: HashSet<String> = HashSet::new();
    let mut copied = Vec::new();
    let mut missing = Vec::new();
    for asset in &mut stored.assets {
        let src = Path::new(&asset.path);
        if !src.is_file() {
            missing.push(format!("{} ({})", asset.name, asset.path));
            continue;
        }
        let file_name = src
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| format!("asset-{}", asset.id));
        let unique = unique_name(&file_name, &mut used_names);
        let dest = assets_abs.join(&unique);
        // Collecting an already-collected project: source and
        // destination may be the same file.
        let same_file = match (std::fs::canonicalize(src), std::fs::canonicalize(&dest)) {
            (Ok(a), Ok(b)) => a == b,
            _ => false,
        };
        if !same_file {
            std::fs::copy(src, &dest).map_err(|e| {
                MediaError::Io(format!(
                    "{} を {} へコピーできません: {e}",
                    src.display(),
                    dest.display()
                ))
            })?;
        }
        copied.push(dest.clone());
        // Absolute path inside the destination folder:
        // save_project stores it relative ("assets/<name>").
        asset.path = dest.to_string_lossy().to_string();
    }

    let project_path = dest_abs.join(format!("{}.kasane", sanitise_name(&project.name)));
    kasane_core::io::save_project(&stored, &project_path)
        .map_err(|e| MediaError::Io(e.to_string()))?;
    Ok(CollectReport {
        project_path,
        copied,
        missing,
    })
}

/// `name.ext` → `name.ext`, then `name_2.ext`, `name_3.ext`, ...
/// (case-insensitive, for Windows filesystems).
fn unique_name(file_name: &str, used: &mut HashSet<String>) -> String {
    if used.insert(file_name.to_lowercase()) {
        return file_name.to_string();
    }
    let (stem, ext) = match file_name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem.to_string(), format!(".{ext}")),
        _ => (file_name.to_string(), String::new()),
    };
    for n in 2.. {
        let candidate = format!("{stem}_{n}{ext}");
        if used.insert(candidate.to_lowercase()) {
            return candidate;
        }
    }
    unreachable!()
}

/// Project name → safe file stem (path separators and other
/// filesystem-hostile characters become `_`).
fn sanitise_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.').trim();
    if trimmed.is_empty() {
        "project".to_string()
    } else {
        trimmed.to_string()
    }
}
