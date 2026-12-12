use tauri::{AppHandle, Manager};

#[tauri::command]
pub async fn get_launcher_entries(app: AppHandle) -> Vec<crate::launcher::LauncherEntry> {
    // icon extraction + directory walks are blocking: keep them off the UI thread
    tauri::async_runtime::spawn_blocking(move || {
        let entries = crate::launcher::get_launcher_entries();
        // Index refresh runs on its own thread: the first build extracts text
        // from every file and must not delay name search.
        let files: Vec<String> = entries
            .iter()
            .filter(|e| e.kind == crate::launcher::EntryKind::File)
            .map(|e| e.path.clone())
            .collect();
        if let Ok(dir) = app.path().app_data_dir() {
            std::thread::spawn(move || crate::content_index::refresh(&dir.join("kova.db"), &files));
        }
        entries
    })
    .await
    .unwrap_or_default()
}

#[tauri::command]
pub async fn search_content(
    app: AppHandle,
    query: String,
) -> Vec<crate::content_index::ContentHit> {
    tauri::async_runtime::spawn_blocking(move || {
        let Ok(dir) = app.path().app_data_dir() else {
            return Vec::new();
        };
        crate::content_index::search(&dir.join("kova.db"), &query)
    })
    .await
    .unwrap_or_default()
}
