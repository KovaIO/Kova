use tauri::{AppHandle, Manager, State};

use crate::{
    app_state::AppState,
    preferences::{
        models::{ClipboardPreferences, GeneralPreferences, Preferences},
        AppearancePreferences, Shortcut,
    },
    shortcuts::ShortcutMap,
};

fn with_emit<T, F>(state: &State<AppState>, f: F) -> Result<T, String>
where
    F: FnOnce() -> Result<T, String>,
{
    let result = f()?;

    state.emit_preferences_updated();

    Ok(result)
}

#[tauri::command]
pub fn get_preferences(state: State<AppState>) -> Result<Preferences, String> {
    state
        .preferences
        .get_preferences()
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn update_general_preferences(
    prefs: GeneralPreferences,
    state: State<AppState>,
    _app: AppHandle,
) -> Result<(), String> {
    let was_enabled = state
        .preferences
        .get_preferences()
        .map(|p| p.general.content_search)
        .unwrap_or(true);

    with_emit(&state, || {
        state
            .preferences
            .update_general_preferences(prefs.clone())?;

        // off: wipe the index now; on from off: rebuild it in the background
        if let Ok(dir) = _app.path().app_data_dir() {
            let db = dir.join("kova.db");
            if prefs.content_search {
                if !was_enabled {
                    std::thread::spawn(move || crate::content_index::rebuild(&db));
                }
            } else if was_enabled {
                crate::content_index::clear(&db);
            }
        }

        // debug builds skip autostart
        #[cfg(not(debug_assertions))]
        {
            use tauri_plugin_autostart::ManagerExt;
            if prefs.launch_at_startup {
                let _ = _app.autolaunch().enable();
            } else {
                let _ = _app.autolaunch().disable();
            }
        }

        Ok(())
    })
}

#[tauri::command]
pub fn update_clipboard_preferences(
    prefs: ClipboardPreferences,
    state: State<AppState>,
) -> Result<(), String> {
    with_emit(&state, || {
        state
            .preferences
            .update_clipboard_preferences(prefs)
            .map_err(|e| e.to_string())
    })
}

#[tauri::command]
pub fn update_shortcuts(
    shortcuts: Vec<Shortcut>,
    state: State<AppState>,
    _app: tauri::AppHandle,
    map: State<ShortcutMap>,
) -> Result<(), String> {
    with_emit(&state, || {
        state.preferences.update_shortcuts(shortcuts.clone())?;

        #[cfg(target_os = "windows")]
        crate::shortcuts::reload_shortcuts(&_app, &map, &shortcuts)?;

        #[cfg(target_os = "macos")]
        crate::shortcuts::reload_shortcuts(&map, &shortcuts)?;

        Ok(())
    })
}

#[tauri::command]
pub fn get_brightness() -> Result<u8, String> {
    crate::preferences::monitor::get_brightness()
}

#[tauri::command]
pub fn save_monitor_dim(dim: u8, state: State<AppState>) -> Result<(), String> {
    state
        .preferences
        .save_monitor_dim(dim)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn update_appearance_preferences(
    prefs: AppearancePreferences,
    state: State<AppState>,
) -> Result<(), String> {
    with_emit(&state, || {
        state.preferences.update_appearance_preferences(prefs)
    })
}
