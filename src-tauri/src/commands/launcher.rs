#[tauri::command]
pub async fn get_launcher_entries() -> Vec<crate::launcher::LauncherEntry> {
    // icon extraction + directory walks are blocking: keep them off the UI thread
    tauri::async_runtime::spawn_blocking(crate::launcher::get_launcher_entries)
        .await
        .unwrap_or_default()
}
