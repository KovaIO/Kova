use std::path::{Path, PathBuf};

use serde::Serialize;
use walkdir::WalkDir;

use crate::apps::get_installed_apps;

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    App,
    Dir,
    File,
}

#[derive(Debug, Clone, Serialize)]
pub struct LauncherEntry {
    pub name: String,
    pub path: String,
    pub kind: EntryKind,
    pub icon: Option<String>,
}

/// Everything the launcher can open: installed apps first, then files and
/// folders from the scan roots below. Built once per load; the frontend filters.
pub fn get_launcher_entries() -> Vec<LauncherEntry> {
    let mut entries: Vec<LauncherEntry> = get_installed_apps()
        .into_iter()
        .map(|app| LauncherEntry {
            name: app.name,
            path: app.exe_path.unwrap_or(app.path),
            kind: EntryKind::App,
            icon: app.icon,
        })
        .collect();

    entries.extend(scan_user_dirs());
    entries.extend(scan_drive_roots());
    entries
}

// Caps keep the first load fast without an index.
// shortcut: depth 4, 6000 entries — index if users report missing deep files
const MAX_DEPTH: usize = 4;
const MAX_ENTRIES: usize = 6000;

fn scan_user_dirs() -> Vec<LauncherEntry> {
    let roots: Vec<PathBuf> = [
        dirs::download_dir(),
        dirs::document_dir(),
        dirs::desktop_dir(),
    ]
    .into_iter()
    .flatten()
    .collect();

    let mut seen = std::collections::HashSet::new();
    let mut entries = Vec::new();

    for root in roots {
        if seen.insert(root.clone()) {
            scan_depth(&root, &mut entries);
        }
    }

    entries
}

fn scan_depth(root: &Path, entries: &mut Vec<LauncherEntry>) {
    for result in WalkDir::new(root)
        .min_depth(1)
        .max_depth(MAX_DEPTH)
        .into_iter()
        .filter_entry(is_searchable)
    {
        if entries.len() >= MAX_ENTRIES {
            break;
        }
        let Ok(entry) = result else {
            continue;
        };
        let Some(kind) = kind_of(&entry) else {
            continue; // symlinks are skipped, never followed
        };
        entries.push(LauncherEntry {
            name: entry.file_name().to_string_lossy().to_string(),
            path: entry.path().to_string_lossy().to_string(),
            kind,
            icon: None,
        });
    }
}

/// Top level of every fixed drive — reaches folders outside the user profile
/// without walking whole disks. Dirs only: drive roots are otherwise noise.
fn scan_drive_roots() -> Vec<LauncherEntry> {
    let mut entries = Vec::new();
    for root in drive_roots() {
        scan_shallow(&root, &mut entries);
    }
    entries
}

fn scan_shallow(root: &Path, entries: &mut Vec<LauncherEntry>) {
    let Ok(read) = std::fs::read_dir(root) else {
        return;
    };

    for entry in read.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_dir() {
            continue;
        }
        entries.push(LauncherEntry {
            name: entry.file_name().to_string_lossy().to_string(),
            path: entry.path().to_string_lossy().to_string(),
            kind: EntryKind::Dir,
            icon: None,
        });
    }
}

fn is_searchable(entry: &walkdir::DirEntry) -> bool {
    let name = entry.file_name().to_string_lossy();
    if name.starts_with('.') {
        return false;
    }
    // build output dirs drown the entry cap
    !matches!(name.as_ref(), "node_modules" | "target")
}

fn kind_of(entry: &walkdir::DirEntry) -> Option<EntryKind> {
    let file_type = entry.file_type();
    if file_type.is_dir() {
        Some(EntryKind::Dir)
    } else if file_type.is_file() {
        Some(EntryKind::File)
    } else {
        None
    }
}

#[cfg(target_os = "windows")]
fn drive_roots() -> Vec<PathBuf> {
    (b'A'..=b'Z')
        .map(|c| PathBuf::from(format!("{}:\\", c as char)))
        .filter(|p| p.is_dir())
        .collect()
}

#[cfg(target_os = "macos")]
fn drive_roots() -> Vec<PathBuf> {
    std::fs::read_dir("/Volumes")
        .map(|read| read.flatten().map(|e| e.path()).collect())
        .unwrap_or_default()
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn drive_roots() -> Vec<PathBuf> {
    vec![PathBuf::from("/")]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn depth_scan_respects_depth_hidden_and_denylist_rules() {
        let base = std::env::temp_dir().join(format!("kova_launch_{}", std::process::id()));
        let root = base.join("root");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::create_dir_all(root.join(".hidden")).unwrap();
        std::fs::create_dir_all(root.join("a/b/c")).unwrap();
        std::fs::create_dir_all(root.join("a/b/c/d")).unwrap();
        std::fs::create_dir_all(root.join("node_modules/pkg")).unwrap();
        std::fs::write(root.join("top.txt"), "x").unwrap();
        std::fs::write(root.join("sub/inner.txt"), "x").unwrap();
        std::fs::write(root.join(".hidden/secret.txt"), "x").unwrap();
        std::fs::write(root.join("a/b/c/deep.txt"), "x").unwrap();
        std::fs::write(root.join("a/b/c/d/toodeep.txt"), "x").unwrap();
        std::fs::write(root.join("node_modules/pkg/index.js"), "x").unwrap();

        let mut entries = Vec::new();
        scan_depth(&root, &mut entries);
        let paths: Vec<&str> = entries.iter().map(|e| e.path.as_str()).collect();

        // single-component joins only: join("sub/inner") keeps the '/' and
        // wouldn't match walkdir's native separators
        assert!(paths.contains(&root.join("top.txt").to_str().unwrap()));
        assert!(paths.contains(&root.join("sub").to_str().unwrap()));
        assert!(paths.contains(&root.join("sub").join("inner.txt").to_str().unwrap()));
        assert!(paths.contains(
            &root.join("a").join("b").join("c").join("deep.txt").to_str().unwrap()
        ));
        assert!(!paths.iter().any(|p| p.contains(".hidden")));
        assert!(!paths.iter().any(|p| p.contains("toodeep")));
        assert!(!paths.iter().any(|p| p.contains("node_modules")));

        let sub = entries.iter().find(|e| e.name == "sub").unwrap();
        assert_eq!(sub.kind, EntryKind::Dir);
        let top = entries.iter().find(|e| e.name == "top.txt").unwrap();
        assert_eq!(top.kind, EntryKind::File);

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn shallow_scan_lists_top_level_directories_only() {
        let base = std::env::temp_dir().join(format!("kova_launch_shallow_{}", std::process::id()));
        std::fs::create_dir_all(base.join("folder/inner")).unwrap();
        std::fs::write(base.join("file.txt"), "x").unwrap();

        let mut entries = Vec::new();
        scan_shallow(&base, &mut entries);

        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "folder");
        assert_eq!(entries[0].kind, EntryKind::Dir);

        let _ = std::fs::remove_dir_all(&base);
    }
}
