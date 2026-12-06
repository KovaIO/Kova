use crate::workspaces::{WorkspaceApp, WorkspaceProfile};
use rusqlite::{params, Connection, Result};
use std::path::PathBuf;

pub struct WorkspaceStorage {
    conn: Connection,
}

impl WorkspaceStorage {
    pub fn new(db_path: PathBuf) -> Result<Self> {
        let conn = Connection::open(db_path)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        Ok(Self { conn })
    }

    pub fn load_profiles(&self) -> Result<Vec<WorkspaceProfile>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, name, gap FROM workspace_profiles ORDER BY name")?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, u32>(2)?,
            ))
        })?;

        let mut profiles = Vec::new();
        for row in rows {
            let (id, name, gap) = row?;
            profiles.push(WorkspaceProfile {
                apps: self.load_apps(&id)?,
                id,
                name,
                gap,
            });
        }
        Ok(profiles)
    }

    pub fn load_profile(&self, profile_id: &str) -> Result<Option<WorkspaceProfile>> {
        let result = self.conn.query_row(
            "SELECT id, name, gap FROM workspace_profiles WHERE id = ?1",
            [profile_id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, u32>(2)?,
                ))
            },
        );

        match result {
            Ok((id, name, gap)) => Ok(Some(WorkspaceProfile {
                apps: self.load_apps(&id)?,
                id,
                name,
                gap,
            })),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn load_apps(&self, profile_id: &str) -> Result<Vec<WorkspaceApp>> {
        let mut stmt = self.conn.prepare(
            "SELECT name, path, exe_path, icon, x, y, width, height, urls
             FROM workspace_apps
             WHERE profile_id = ?1
             ORDER BY rowid",
        )?;
        let rows = stmt.query_map([profile_id], |row| {
            let urls_json: String = row.get(8)?;
            let urls: Vec<String> = serde_json::from_str(&urls_json).unwrap_or_default();
            Ok(WorkspaceApp {
                name: row.get(0)?,
                path: row.get(1)?,
                exe_path: row.get(2)?,
                icon: row.get(3)?,
                x: row.get(4)?,
                y: row.get(5)?,
                width: row.get(6)?,
                height: row.get(7)?,
                urls,
            })
        })?;

        rows.collect::<Result<Vec<_>>>()
    }

    pub fn save_profile(&self, profile: &WorkspaceProfile) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;

        tx.execute(
            "INSERT OR REPLACE INTO workspace_profiles (id, name, gap)
             VALUES (?1, ?2, ?3)",
            params![profile.id, profile.name, profile.gap],
        )?;

        tx.execute(
            "DELETE FROM workspace_apps WHERE profile_id = ?1",
            [profile.id.as_str()],
        )?;

        {
            let mut stmt = tx.prepare(
                "INSERT INTO workspace_apps
                    (profile_id, name, path, exe_path, icon, x, y, width, height, urls)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            )?;
            for app in &profile.apps {
                let urls_json = serde_json::to_string(&app.urls).unwrap_or_else(|_| "[]".into());
                stmt.execute(params![
                    profile.id,
                    app.name,
                    app.path,
                    app.exe_path,
                    app.icon,
                    app.x,
                    app.y,
                    app.width,
                    app.height,
                    urls_json,
                ])?;
            }
        }

        tx.commit()
    }

    pub fn delete_profile(&self, profile_id: &str) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "DELETE FROM workspace_apps WHERE profile_id = ?1",
            [profile_id],
        )?;
        tx.execute("DELETE FROM workspace_profiles WHERE id = ?1", [profile_id])?;
        tx.commit()
    }
}
