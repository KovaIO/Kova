use std::path::{Path, PathBuf};

use rusqlite::{params, Connection, Result};

use crate::{
    apps::get_process_icon,
    clipboard::models::{ClipboardContentType, ClipboardItem},
};

pub struct ClipboardStorage {
    conn: Connection,
}

impl ClipboardStorage {
    pub fn new(db_path: PathBuf) -> Result<Self> {
        let conn = Connection::open(db_path)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        Ok(Self { conn })
    }

    pub fn list_history(&self, limit: i32, search: Option<&str>) -> Result<Vec<ClipboardItem>> {
        if let Some(term) = search.filter(|s| !s.trim().is_empty()) {
            let pattern = format!("%{}%", term.trim());
            let mut stmt = self.conn.prepare(
                "SELECT id, content_type, text_content, image_path, source_app, source_app_path, created_at, pinned
                 FROM clipboard_history
                 WHERE text_content LIKE ?1 OR source_app LIKE ?1
                 ORDER BY pinned DESC, created_at DESC, id DESC
                 LIMIT ?2",
            )?;
            let rows = stmt.query_map(params![pattern, limit], map_row)?;
            return rows.collect();
        }

        let mut stmt = self.conn.prepare(
            "SELECT id, content_type, text_content, image_path, source_app, source_app_path, created_at, pinned
             FROM clipboard_history
             ORDER BY pinned DESC, created_at DESC, id DESC
             LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit], map_row)?;
        rows.collect()
    }

    pub fn get_item(&self, id: i64) -> Result<Option<ClipboardItem>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, content_type, text_content, image_path, source_app, source_app_path, created_at, pinned
             FROM clipboard_history
             WHERE id = ?1",
        )?;

        let mut rows = stmt.query_map(params![id], map_row)?;

        match rows.next() {
            Some(row) => Ok(Some(row?)),
            None => Ok(None),
        }
    }

    pub fn insert_item(
        &self,
        content_type: ClipboardContentType,
        text_content: Option<&str>,
        image_path: Option<&str>,
        source_app: Option<&str>,
        source_app_path: Option<&str>,
        created_at: i64,
        content_hash: Option<&str>,
    ) -> Result<i64> {
        let type_str = content_type.as_str();

        self.conn.execute(
            "INSERT INTO clipboard_history (content_type, text_content, image_path, source_app, source_app_path, created_at, content_hash)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                type_str,
                text_content,
                image_path,
                source_app,
                source_app_path,
                created_at,
                content_hash
            ],
        )?;

        Ok(self.conn.last_insert_rowid())
    }

    pub fn set_pinned(&self, id: i64, pinned: bool) -> Result<()> {
        self.conn.execute(
            "UPDATE clipboard_history SET pinned = ?2 WHERE id = ?1",
            params![id, pinned as i32],
        )?;
        Ok(())
    }

    pub fn delete_item(&self, id: i64) -> Result<Option<String>> {
        let image_path: Option<String> = self
            .conn
            .query_row(
                "SELECT image_path FROM clipboard_history WHERE id = ?1",
                params![id],
                |row| row.get(0),
            )
            .ok();

        self.conn
            .execute("DELETE FROM clipboard_history WHERE id = ?1", params![id])?;

        Ok(image_path)
    }

    pub fn clear_history(&self) -> Result<Vec<String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT image_path FROM clipboard_history WHERE image_path IS NOT NULL")?;
        let paths = stmt
            .query_map([], |row| row.get::<_, Option<String>>(0))?
            .filter_map(|row| row.ok().flatten())
            .collect::<Vec<_>>();

        self.conn.execute("DELETE FROM clipboard_history", [])?;

        Ok(paths)
    }

    pub fn trim_to_limit(&self, max_items: i32) -> Result<Vec<String>> {
        if max_items <= 0 {
            return Ok(vec![]);
        }

        // Pinned rows never count and are never deleted.
        let count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM clipboard_history WHERE pinned = 0",
            [],
            |row| row.get(0),
        )?;

        if count <= max_items as i64 {
            return Ok(vec![]);
        }

        let mut stmt = self.conn.prepare(
            "SELECT image_path FROM clipboard_history
             WHERE id IN (
                 SELECT id FROM clipboard_history
                 WHERE pinned = 0
                 ORDER BY created_at ASC, id ASC
                 LIMIT ?1
             )
             AND image_path IS NOT NULL",
        )?;

        let excess = (count - max_items as i64) as i32;
        let removed_images = stmt
            .query_map(params![excess], |row| row.get::<_, Option<String>>(0))?
            .filter_map(|row| row.ok().flatten())
            .collect::<Vec<_>>();

        self.conn.execute(
            "DELETE FROM clipboard_history
             WHERE id IN (
                 SELECT id FROM clipboard_history
                 WHERE pinned = 0
                 ORDER BY created_at ASC, id ASC
                 LIMIT ?1
             )",
            params![excess],
        )?;

        Ok(removed_images)
    }

    pub fn latest_matches(
        &self,
        content_type: ClipboardContentType,
        text_content: Option<&str>,
        image_hash: Option<&str>,
    ) -> Result<bool> {
        let mut stmt = self.conn.prepare(
            "SELECT content_type, text_content, content_hash
             FROM clipboard_history
             ORDER BY created_at DESC, id DESC
             LIMIT 1",
        )?;

        let mut rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<String>>(2)?,
            ))
        })?;

        let Some(Ok((latest_type, latest_text, latest_hash))) = rows.next() else {
            return Ok(false);
        };

        if latest_type != content_type.as_str() {
            return Ok(false);
        }

        Ok(match content_type {
            ClipboardContentType::Text | ClipboardContentType::Files => {
                latest_text.as_deref() == text_content
            }
            ClipboardContentType::Image => {
                image_hash.is_some() && latest_hash.as_deref() == image_hash
            }
        })
    }
}

pub fn effective_history_limit(limit: i32) -> i32 {
    if limit <= 0 {
        i32::MAX / 2
    } else {
        limit
    }
}

impl ClipboardContentType {
    fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Image => "image",
            Self::Files => "files",
        }
    }

    fn from_db(value: &str) -> Option<Self> {
        match value {
            "text" => Some(Self::Text),
            "image" => Some(Self::Image),
            "files" => Some(Self::Files),
            _ => None,
        }
    }
}

fn map_row(row: &rusqlite::Row<'_>) -> Result<ClipboardItem> {
    let content_type =
        ClipboardContentType::from_db(&row.get::<_, String>(1)?).ok_or_else(|| {
            rusqlite::Error::InvalidColumnType(
                1,
                "content_type".into(),
                rusqlite::types::Type::Text,
            )
        })?;

    let text_content: Option<String> = row.get(2)?;
    let image_path: Option<String> = row.get(3)?;
    let source_app: Option<String> = row.get(4)?;
    let source_app_path: Option<String> = row.get(5)?;
    let created_at: i64 = row.get(6)?;
    let pinned: i64 = row.get(7)?;

    let source_app_icon = source_app
        .as_deref()
        .map(|name| {
            get_process_icon(
                name,
                source_app_path.as_deref().filter(|path| !path.is_empty()),
            )
        })
        .flatten();

    let (image_width, image_height, image_size, image_filename) =
        image_metadata(image_path.as_deref());

    Ok(ClipboardItem {
        id: row.get(0)?,
        content_type,
        text_content,
        image_path,
        source_app,
        source_app_icon,
        source_app_path,
        image_width,
        image_height,
        image_size,
        image_filename,
        created_at,
        pinned: pinned != 0,
    })
}

fn image_metadata(path: Option<&str>) -> (Option<u32>, Option<u32>, Option<u64>, Option<String>) {
    let Some(path) = path else {
        return (None, None, None, None);
    };

    let file_path = Path::new(path);
    let image_filename = file_path
        .file_name()
        .map(|name| name.to_string_lossy().to_string());

    let image_size = std::fs::metadata(path).ok().map(|meta| meta.len());

    if let Ok(reader) = image::ImageReader::open(path) {
        if let Ok((width, height)) = reader.into_dimensions() {
            return (Some(width), Some(height), image_size, image_filename);
        }
    }

    (None, None, image_size, image_filename)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mem_storage() -> ClipboardStorage {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE clipboard_history (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                content_type TEXT NOT NULL,
                text_content TEXT,
                image_path TEXT,
                source_app TEXT,
                source_app_path TEXT,
                created_at INTEGER NOT NULL,
                content_hash TEXT,
                pinned INTEGER NOT NULL DEFAULT 0
            );",
        )
        .unwrap();
        ClipboardStorage { conn }
    }

    #[test]
    fn image_dedupe_compares_latest_content_hash() {
        let s = mem_storage();
        s.insert_item(
            ClipboardContentType::Image,
            None,
            Some("C:\\img\\a.png"),
            None,
            None,
            100,
            Some("hash-a"),
        )
        .unwrap();

        assert!(s
            .latest_matches(ClipboardContentType::Image, None, Some("hash-a"))
            .unwrap());
        // different image, same dimensions: must NOT dedupe
        assert!(!s
            .latest_matches(ClipboardContentType::Image, None, Some("hash-b"))
            .unwrap());
        assert!(!s
            .latest_matches(ClipboardContentType::Image, None, None)
            .unwrap());

        // a newer item on top replaces the comparison basis
        s.insert_item(
            ClipboardContentType::Text,
            Some("hello"),
            None,
            None,
            None,
            101,
            None,
        )
        .unwrap();
        assert!(!s
            .latest_matches(ClipboardContentType::Image, None, Some("hash-a"))
            .unwrap());
        assert!(s
            .latest_matches(ClipboardContentType::Text, Some("hello"), None)
            .unwrap());
    }

    #[test]
    fn trim_keeps_pinned_items() {
        let s = mem_storage();
        for i in 100i64..104 {
            s.insert_item(
                ClipboardContentType::Text,
                Some(&format!("t{i}")),
                None,
                None,
                None,
                i,
                None,
            )
            .unwrap();
        }
        s.set_pinned(1, true).unwrap(); // oldest row (id 1) is pinned

        let removed = s.trim_to_limit(2).unwrap();
        assert!(removed.is_empty()); // text items have no image files

        let remaining: Vec<String> = s
            .list_history(10, None)
            .unwrap()
            .iter()
            .map(|i| i.text_content.clone().unwrap_or_default())
            .collect();
        // pinned oldest first, then the two newest unpinned
        assert_eq!(remaining, vec!["t100", "t103", "t102"]);
    }
}
