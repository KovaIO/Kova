use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension, Result};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct ContentHit {
    pub name: String,
    pub path: String,
    pub snippet: String,
}

// shortcut: 5 MB — raise if users report missing large files
const MAX_INDEX_SIZE: u64 = 5 * 1024 * 1024;
// shortcut: 200k chars — bounds index growth on pathological documents
const MAX_CONTENT_CHARS: usize = 200_000;
// trigram: SQLite rejects queries shorter than this
const MIN_QUERY_LEN: usize = 3;

// Plain-text formats read directly; pdf/docx/xlsx go through their parsers.
const TEXT_EXTS: &[&str] = &[
    "txt", "md", "markdown", "csv", "tsv", "json", "jsonl", "yaml", "yml", "toml", "ini",
    "cfg", "conf", "log", "xml", "html", "htm", "css", "scss", "less", "rs", "ts", "tsx",
    "js", "jsx", "mjs", "cjs", "py", "go", "java", "c", "h", "cpp", "hpp", "cc", "cs",
    "php", "rb", "sh", "zsh", "ps1", "bat", "sql", "svelte", "vue", "dart", "kt", "swift",
    "scala", "lua", "pl", "ex", "exs", "erl", "hs", "ml", "clj", "zig", "nim", "v", "fs",
    "vb", "tex", "rst", "adoc", "r",
];

/// Reconciles the index with the current scan: extract new/changed, drop
/// vanished. Opens its own connection, for background-thread use.
pub fn refresh(db_path: &Path, paths: &[String]) {
    let Ok(mut conn) = open_db(db_path) else {
        return;
    };
    let _ = refresh_with(&mut conn, paths);
}

/// Full scan + reindex, for when the setting turns back on.
pub fn rebuild(db_path: &Path) {
    let entries = crate::launcher::get_launcher_entries();
    refresh(db_path, &crate::launcher::file_paths(&entries));
}

/// Empties the index — called the moment the setting is turned off.
pub fn clear(db_path: &Path) {
    let Ok(conn) = open_db(db_path) else {
        return;
    };
    let _ = clear_rows(&conn);
}

pub fn search(db_path: &Path, query: &str) -> Vec<ContentHit> {
    let q = query.trim();
    if q.chars().count() < MIN_QUERY_LEN {
        return Vec::new();
    }
    let Ok(conn) = open_db(db_path) else {
        return Vec::new();
    };
    search_with(&conn, q).unwrap_or_default()
}

fn open_db(db_path: &Path) -> Result<Connection> {
    let conn = Connection::open(db_path)?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    // WAL so searches stay fast while a background refresh writes
    conn.query_row("PRAGMA journal_mode = WAL", [], |row| row.get::<_, String>(0))?;
    Ok(conn)
}

// Missing column (unmigrated db) falls back to enabled
fn enabled(conn: &Connection) -> bool {
    conn.query_row(
        "SELECT content_search FROM general_preferences LIMIT 1",
        [],
        |row| row.get(0),
    )
    .unwrap_or(true)
}

fn clear_rows(conn: &Connection) -> Result<()> {
    conn.execute("DELETE FROM content_fts", [])?;
    conn.execute("DELETE FROM content_meta", [])?;
    Ok(())
}

pub fn refresh_with(conn: &mut Connection, paths: &[String]) -> Result<()> {
    if !enabled(conn) {
        return clear_rows(conn);
    }
    let existing: HashMap<String, (i64, i64)> = {
        let mut stmt = conn.prepare("SELECT path, mtime, size FROM content_meta")?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                (row.get::<_, i64>(1)?, row.get::<_, i64>(2)?),
            ))
        })?;
        rows.filter_map(|row| row.ok()).collect()
    };

    let current: HashSet<&str> = paths.iter().map(String::as_str).collect();
    for path in existing.keys().filter(|p| !current.contains(p.as_str())) {
        remove(conn, path)?;
    }

    for path in paths {
        let file = Path::new(path);
        let Ok(meta) = std::fs::metadata(file) else {
            // vanished since the scan
            if existing.contains_key(path) {
                remove(conn, path)?;
            }
            continue;
        };
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let size = meta.len() as i64;
        if existing.get(path) == Some(&(mtime, size)) {
            continue;
        }
        match extract(file, meta.len()) {
            Some(text) => store(conn, path, mtime, size, &text)?,
            None => {
                // no longer extractable: evict any stale row
                if existing.contains_key(path) {
                    remove(conn, path)?;
                }
            }
        }
    }
    // a disable that landed mid-build must not leave its rows behind
    if !enabled(conn) {
        clear_rows(conn)?;
    }
    Ok(())
}

pub fn search_with(conn: &Connection, query: &str) -> Result<Vec<ContentHit>> {
    if !enabled(conn) {
        return Ok(Vec::new());
    }
    // quoted phrase + trigram = substring match; bm25 weights rank name > path > content.
    // snippet tokens are ~1 char each under trigram, so 100 ≈ a sentence of context
    let phrase = format!("\"{}\"", query.replace('"', "\"\""));
    let mut stmt = conn.prepare(
        "SELECT content_fts.name, content_fts.path,
                snippet(content_fts, 2, '', '', '…', 100)
         FROM content_fts
         JOIN content_meta ON content_meta.rowid = content_fts.rowid
         WHERE content_fts MATCH ?1
         ORDER BY bm25(content_fts, 8.0, 4.0, 1.0)
         LIMIT 15",
    )?;
    let rows = stmt.query_map(params![phrase], |row| {
        Ok(ContentHit {
            name: row.get(0)?,
            path: row.get(1)?,
            snippet: row.get(2)?,
        })
    })?;
    rows.collect()
}

fn store(conn: &mut Connection, path: &str, mtime: i64, size: i64, content: &str) -> Result<()> {
    let name = Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string());
    let tx = conn.transaction()?;
    // meta rowid is the fts join key; the upsert keeps it stable
    let rowid: i64 = tx.query_row(
        "INSERT INTO content_meta (path, mtime, size) VALUES (?1, ?2, ?3)
         ON CONFLICT(path) DO UPDATE SET mtime = excluded.mtime, size = excluded.size
         RETURNING rowid",
        params![path, mtime, size],
        |row| row.get(0),
    )?;
    tx.execute("DELETE FROM content_fts WHERE rowid = ?1", params![rowid])?;
    tx.execute(
        "INSERT INTO content_fts (rowid, name, path, content) VALUES (?1, ?2, ?3, ?4)",
        params![rowid, name, path, content],
    )?;
    tx.commit()
}

fn remove(conn: &mut Connection, path: &str) -> Result<()> {
    let tx = conn.transaction()?;
    let rowid: Option<i64> = tx
        .query_row(
            "SELECT rowid FROM content_meta WHERE path = ?1",
            params![path],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(rowid) = rowid {
        tx.execute("DELETE FROM content_fts WHERE rowid = ?1", params![rowid])?;
        tx.execute("DELETE FROM content_meta WHERE path = ?1", params![path])?;
    }
    tx.commit()
}

fn extract(path: &Path, size: u64) -> Option<String> {
    if size > MAX_INDEX_SIZE {
        return None;
    }
    let ext = path.extension()?.to_str()?.to_lowercase();
    let raw = match ext.as_str() {
        "pdf" => pdf_extract::extract_text(path).ok()?,
        "docx" | "xlsx" => office_text(path)?,
        e if TEXT_EXTS.contains(&e) => {
            String::from_utf8_lossy(&std::fs::read(path).ok()?).into_owned()
        }
        _ => return None,
    };
    Some(normalize(&raw))
}

// docx/xlsx are zip containers of XML: take the text-bearing parts, strip tags
fn office_text(path: &Path) -> Option<String> {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(path).ok()?).ok()?;
    let mut out = String::new();
    for i in 0..zip.len() {
        let Ok(mut entry) = zip.by_index(i) else {
            continue;
        };
        let name = entry.name().to_string();
        let wanted = (name.starts_with("word/") && name.ends_with(".xml"))
            || name == "xl/sharedStrings.xml"
            || (name.starts_with("xl/worksheets/") && name.ends_with(".xml"));
        if !wanted {
            continue;
        }
        let mut xml = String::new();
        if entry.read_to_string(&mut xml).is_ok() {
            out.push_str(&strip_xml(&xml));
            out.push(' ');
        }
    }
    Some(out)
}

fn strip_xml(xml: &str) -> String {
    let mut out = String::with_capacity(xml.len());
    let mut in_tag = false;
    for c in xml.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ => {
                if !in_tag {
                    out.push(c);
                }
            }
        }
    }
    out.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

fn normalize(text: &str) -> String {
    // collapse whitespace for clean snippets; cap bounds index growth
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed.chars().take(MAX_CONTENT_CHARS).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn test_conn() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        // the app's real schema
        crate::migration::run_migrations(&conn).unwrap();
        conn
    }

    #[test]
    fn content_search_finds_substrings_and_follows_changes() {
        let base = std::env::temp_dir().join(format!("kova_content_{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let file = base.join("note.txt");
        std::fs::write(&file, "The quarterly report is important for the board").unwrap();
        let path = file.to_string_lossy().to_string();

        let mut conn = test_conn();
        refresh_with(&mut conn, &[path.clone()]).unwrap();

        // substring match, not just whole words — with context on both sides
        let hits = search_with(&conn, "porta").unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].name, "note.txt");
        assert!(hits[0].snippet.contains("important"));
        assert!(hits[0].snippet.contains("quarterly"));

        // below the trigram minimum
        assert!(search_with(&conn, "po").unwrap().is_empty());

        // edited: old text evicted, new text searchable
        std::fs::write(&file, "fresh zebra content only").unwrap();
        refresh_with(&mut conn, &[path.clone()]).unwrap();
        assert!(search_with(&conn, "porta").unwrap().is_empty());
        assert_eq!(search_with(&conn, "zebra").unwrap().len(), 1);

        // gone from the scan → gone from the index
        refresh_with(&mut conn, &[]).unwrap();
        assert!(search_with(&conn, "zebra").unwrap().is_empty());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn disabling_the_setting_wipes_and_blocks_search() {
        let base = std::env::temp_dir().join(format!("kova_gate_{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let file = base.join("secret.txt");
        std::fs::write(&file, "internal zebra memorandum").unwrap();
        let path = file.to_string_lossy().to_string();

        let mut conn = test_conn();

        // on: indexed and searchable
        refresh_with(&mut conn, &[path.clone()]).unwrap();
        assert_eq!(rows(&conn), 1);
        assert_eq!(search_with(&conn, "zebra").unwrap().len(), 1);

        // off: rows wiped, further refreshes write nothing
        conn.execute("UPDATE general_preferences SET content_search = 0", [])
            .unwrap();
        refresh_with(&mut conn, &[path.clone()]).unwrap();
        assert_eq!(rows(&conn), 0);

        // anything forced in while off stays invisible to search
        store(&mut conn, &path, 0, 0, "stashed zebra content").unwrap();
        assert!(search_with(&conn, "zebra").unwrap().is_empty());

        // on again: the index rebuilds
        conn.execute("UPDATE general_preferences SET content_search = 1", [])
            .unwrap();
        refresh_with(&mut conn, &[path.clone()]).unwrap();
        assert_eq!(rows(&conn), 1);
        assert_eq!(search_with(&conn, "zebra").unwrap().len(), 1);

        let _ = std::fs::remove_dir_all(&base);
    }

    fn rows(conn: &Connection) -> i64 {
        conn.query_row("SELECT count(*) FROM content_meta", [], |row| row.get(0))
            .unwrap()
    }

    #[test]
    fn docx_text_comes_out_of_the_zip_container() {
        let base = std::env::temp_dir().join(format!("kova_docx_{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let file = base.join("sample.docx");
        {
            let mut zip = zip::ZipWriter::new(std::fs::File::create(&file).unwrap());
            zip.start_file(
                "word/document.xml",
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
            zip.write_all(
                b"<w:document><w:p><w:t>contract renewal clause</w:t></w:p></w:document>",
            )
            .unwrap();
            zip.finish().unwrap();
        }
        let size = std::fs::metadata(&file).unwrap().len();
        let text = extract(&file, size).unwrap();
        assert!(text.contains("contract renewal clause"));

        let _ = std::fs::remove_dir_all(&base);
    }
}
