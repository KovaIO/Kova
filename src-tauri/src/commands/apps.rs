use tauri::AppHandle;
use tauri_plugin_opener::OpenerExt;

use crate::apps::{get_installed_apps, InstalledApp};
use crate::calc;

#[tauri::command]
pub fn get_apps() -> Vec<InstalledApp> {
    get_installed_apps()
}

#[tauri::command]
pub fn launch_app(app: AppHandle, path: String) -> Result<(), String> {
    app.opener()
        .open_path(path, None::<&str>)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn reveal_path(app: AppHandle, path: String) -> Result<(), String> {
    app.opener().reveal_item_in_dir(path).map_err(|e| {
        eprintln!("reveal_path failed: {e}");
        e.to_string()
    })
}

#[tauri::command]
pub fn evaluate_expression(expr: String) -> Option<String> {
    calc::evaluate(&expr)
}
