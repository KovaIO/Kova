use tauri::AppHandle;
use tauri_plugin_opener::OpenerExt;

use crate::calc;
use crate::apps::{get_installed_apps, InstalledApp};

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
pub fn evaluate_expression(expr: String) -> Option<String> {
    calc::evaluate(&expr)
}
