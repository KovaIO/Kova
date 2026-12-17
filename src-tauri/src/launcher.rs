use std::collections::HashSet;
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

    let mut seen: HashSet<String> = entries.iter().map(|e| e.path.clone()).collect();
    for root in search_roots() {
        scan_depth(&root, MAX_ENTRIES_PER_ROOT, &mut entries, &mut seen);
    }
    entries
}

/// File entries only — what the content index cares about.
pub fn file_paths(entries: &[LauncherEntry]) -> Vec<String> {
    entries
        .iter()
        .filter(|e| e.kind == EntryKind::File)
        .map(|e| e.path.clone())
        .collect()
}

// Depth and per-root budget keep the first load fast without an index;
// truncation within a root is DFS-arbitrary.
// shortcut: depth 4, 4000/root — index if users report missing deep files
const MAX_DEPTH: usize = 4;
const MAX_ENTRIES_PER_ROOT: usize = 4000;

/// User dirs first (full depth where searches usually land), then every
/// existing drive letter/volume — other partitions and mapped network drives.
/// The home root reaches cloud sync folders (Dropbox, OneDrive, Google Drive).
fn search_roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = [
        dirs::download_dir(),
        dirs::document_dir(),
        dirs::desktop_dir(),
        dirs::home_dir(),
    ]
    .into_iter()
    .flatten()
    .collect();

    roots.extend(drive_roots());
    roots
}

fn scan_depth(
    root: &Path,
    budget: usize,
    entries: &mut Vec<LauncherEntry>,
    seen: &mut HashSet<String>,
) {
    let start = entries.len();
    for result in WalkDir::new(root)
        .min_depth(1)
        .max_depth(MAX_DEPTH)
        .into_iter()
        .filter_entry(is_searchable)
    {
        if entries.len() - start >= budget {
            break;
        }
        let Ok(entry) = result else {
            continue;
        };
        let Some(kind) = kind_of(&entry) else {
            continue; // symlinks are skipped, never followed
        };
        let path = entry.path().to_string_lossy().to_string();
        if !seen.insert(path.clone()) {
            continue; // home and drive roots overlap (C:\Users\...)
        }
        entries.push(LauncherEntry {
            name: entry.file_name().to_string_lossy().to_string(),
            path,
            kind,
            icon: None,
        });
    }
}

// Pruned by name at any depth — pure noise that would burn the budget.
// shortcut: name-based, so a user folder called e.g. "Recovery" stays invisible
#[cfg(target_os = "windows")]
const SYSTEM_DIRS: &[&str] = &[
    "Windows",
    "Program Files",
    "Program Files (x86)",
    "ProgramData",
    "$Recycle.Bin",
    "System Volume Information",
    "Recovery",
    "AppData",
];

// "Users" too: the volume walk would duplicate the home root under a
// different path root (/Volumes/X/Users vs /Users)
#[cfg(target_os = "macos")]
const SYSTEM_DIRS: &[&str] = &["System", "Library", "Applications", "private", "Users"];

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
const SYSTEM_DIRS: &[&str] = &[];

fn is_searchable(entry: &walkdir::DirEntry) -> bool {
    let name = entry.file_name().to_string_lossy();
    if name.starts_with('.') {
        return false;
    }
    // build output and system dirs drown the per-root budget
    !matches!(name.as_ref(), "node_modules" | "target") && !SYSTEM_DIRS.contains(&name.as_ref())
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
        scan_depth(&root, usize::MAX, &mut entries, &mut HashSet::new());
        let paths: Vec<&str> = entries.iter().map(|e| e.path.as_str()).collect();

        // single-component joins only: join("sub/inner") keeps the '/' and
        // wouldn't match walkdir's native separators
        assert!(paths.contains(&root.join("top.txt").to_str().unwrap()));
        assert!(paths.contains(&root.join("sub").to_str().unwrap()));
        assert!(paths.contains(&root.join("sub").join("inner.txt").to_str().unwrap()));
        assert!(paths.contains(
            &root
                .join("a")
                .join("b")
                .join("c")
                .join("deep.txt")
                .to_str()
                .unwrap()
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
    fn per_root_budget_caps_a_walk() {
        let base = std::env::temp_dir().join(format!("kova_launch_budget_{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        for i in 0..5 {
            std::fs::write(base.join(format!("f{i}.txt")), "x").unwrap();
        }

        let mut entries = Vec::new();
        scan_depth(&base, 2, &mut entries, &mut HashSet::new());

        assert_eq!(entries.len(), 2);

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn rescanning_a_root_adds_no_duplicates() {
        let base = std::env::temp_dir().join(format!("kova_launch_dedup_{}", std::process::id()));
        std::fs::create_dir_all(base.join("sub")).unwrap();
        std::fs::write(base.join("sub").join("file.txt"), "x").unwrap();

        let mut entries = Vec::new();
        let mut seen = HashSet::new();
        scan_depth(&base, usize::MAX, &mut entries, &mut seen);
        let first = entries.len();
        scan_depth(&base, usize::MAX, &mut entries, &mut seen);

        assert!(first > 0);
        assert_eq!(entries.len(), first);

        let _ = std::fs::remove_dir_all(&base);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn system_dirs_are_pruned() {
        let base = std::env::temp_dir().join(format!("kova_launch_sys_{}", std::process::id()));
        std::fs::create_dir_all(base.join("Windows").join("System32")).unwrap();
        std::fs::write(
            base.join("Windows").join("System32").join("kernel32.dll"),
            "x",
        )
        .unwrap();
        std::fs::create_dir_all(base.join("Program Files").join("App")).unwrap();
        std::fs::write(base.join("Program Files").join("App").join("app.exe"), "x").unwrap();
        std::fs::create_dir_all(base.join("ok")).unwrap();

        let mut entries = Vec::new();
        scan_depth(&base, usize::MAX, &mut entries, &mut HashSet::new());
        let paths: Vec<&str> = entries.iter().map(|e| e.path.as_str()).collect();

        assert!(paths.iter().any(|p| p.ends_with("ok")));
        assert!(!paths.iter().any(|p| p.contains("Windows")));
        assert!(!paths.iter().any(|p| p.contains("Program Files")));

        let _ = std::fs::remove_dir_all(&base);
    }
}
