use std::{
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    time::Duration,
};

use arboard::{Clipboard, ImageData};
use image::ImageEncoder;
use tauri::{AppHandle, Emitter};

use crate::{
    app_state::AppState,
    clipboard::{
        models::{image_content_hash, ClipboardContentType, SourceApp},
        source::{get_foreground_app, is_app_ignored},
    },
};

static WATCHER_STARTED: AtomicBool = AtomicBool::new(false);

static LAST_CAPTURE: Mutex<LastCapture> = Mutex::new(LastCapture {
    text: None,
    image_hash: None,
});

#[derive(Default)]
struct LastCapture {
    text: Option<String>,
    image_hash: Option<String>,
}

pub fn remember_text(text: String) {
    if let Ok(mut g) = LAST_CAPTURE.lock() {
        g.text = Some(text);
        g.image_hash = None;
    }
}

pub fn remember_image_signature(sig: String) {
    if let Ok(mut g) = LAST_CAPTURE.lock() {
        g.image_hash = Some(sig);
        g.text = None;
    }
}

pub fn start(app: AppHandle, state: AppState) {
    if WATCHER_STARTED.swap(true, Ordering::SeqCst) {
        return;
    }

    #[cfg(target_os = "windows")]
    start_windows(app, state);

    #[cfg(not(target_os = "windows"))]
    start_polling(app, state);
}

#[cfg(target_os = "windows")]
fn start_windows(app: AppHandle, state: AppState) {
    // Shared between the message-loop thread and the worker thread
    struct PendingCapture {
        source: Option<SourceApp>,
    }

    static PENDING: Mutex<Option<PendingCapture>> = Mutex::new(None);

    // Worker thread: processes captures off the message loop
    let app_worker = app.clone();
    let state_worker = state.clone();
    std::thread::Builder::new()
        .name("clipboard-worker".into())
        .spawn(move || {
            // Retry instead of exiting: a dead worker is never restarted.
            let mut clipboard = loop {
                match Clipboard::new() {
                    Ok(c) => break c,
                    Err(e) => {
                        eprintln!("clipboard worker: {e}");
                        std::thread::sleep(Duration::from_secs(1));
                    }
                }
            };

            loop {
                // Check for pending capture
                let pending = PENDING
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .take();

                if let Some(capture) = pending {
                    let prefs = match state_worker.preferences.get_preferences() {
                        Ok(p) => p,
                        Err(_) => {
                            std::thread::sleep(Duration::from_millis(50));
                            continue;
                        }
                    };
                    if prefs.clipboard.enabled {
                        // One bad capture must not kill the worker.
                        let result = std::panic::catch_unwind(
                            std::panic::AssertUnwindSafe(|| {
                                process_clipboard(
                                    &app_worker,
                                    &state_worker,
                                    &mut clipboard,
                                    capture.source,
                                    &prefs,
                                )
                            }),
                        );
                        match result {
                            Ok(Ok(())) => {}
                            Ok(Err(e)) => eprintln!("clipboard worker: {e}"),
                            Err(_) => eprintln!("clipboard worker: capture panicked, continuing"),
                        }
                    }
                } else {
                    std::thread::sleep(Duration::from_millis(30));
                }
            }
        })
        .expect("failed to spawn clipboard-worker");

    // Message-loop thread: owns the hidden window, receives WM_CLIPBOARDUPDATE
    std::thread::Builder::new()
        .name("clipboard-listener".into())
        .spawn(move || unsafe {
            use windows::core::PCWSTR;
            use windows::Win32::System::DataExchange::AddClipboardFormatListener;
            use windows::Win32::UI::WindowsAndMessaging::{
                CreateWindowExW, DispatchMessageW, GetMessageW, RegisterClassW, TranslateMessage,
                CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, MSG, WNDCLASSW, WS_OVERLAPPED,
            };

            unsafe extern "system" fn wnd_proc(
                hwnd: windows::Win32::Foundation::HWND,
                msg: u32,
                wparam: windows::Win32::Foundation::WPARAM,
                lparam: windows::Win32::Foundation::LPARAM,
            ) -> windows::Win32::Foundation::LRESULT {
                use windows::Win32::UI::WindowsAndMessaging::{DefWindowProcW, WM_CLIPBOARDUPDATE};

                if msg == WM_CLIPBOARDUPDATE {
                    // Snapshot foreground app immediately — this fires the
                    // instant the clipboard changes, before any app switch
                    let source = get_foreground_app();

                    if let Ok(mut guard) = PENDING.lock() {
                        *guard = Some(PendingCapture { source });
                    }
                }

                DefWindowProcW(hwnd, msg, wparam, lparam)
            }

            let class_name: Vec<u16> = "KovaWatcher\0".encode_utf16().collect();
            let wc = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(wnd_proc),
                lpszClassName: PCWSTR(class_name.as_ptr()),
                ..Default::default()
            };
            RegisterClassW(&wc);

            let hwnd = match CreateWindowExW(
                Default::default(),
                PCWSTR(class_name.as_ptr()),
                PCWSTR::null(),
                WS_OVERLAPPED,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                0,
                0,
                None,
                None,
                None,
                None,
            ) {
                Ok(h) => h,
                Err(e) => {
                    eprintln!("clipboard listener: CreateWindowExW: {e}");
                    return;
                }
            };

            if let Err(e) = AddClipboardFormatListener(hwnd) {
                eprintln!("clipboard listener: AddClipboardFormatListener: {e}");
                return;
            }

            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        })
        .expect("failed to spawn clipboard-listener");
}

#[cfg(target_os = "windows")]
fn process_clipboard(
    app: &AppHandle,
    state: &AppState,
    clipboard: &mut Clipboard,
    source: Option<SourceApp>,
    prefs: &crate::preferences::models::Preferences,
) -> Result<(), String> {
    // Filter our own process before doing any clipboard reads
    if let Some(ref s) = source {
        if is_own_process(s) || is_app_ignored(s, &prefs.clipboard.ignored_apps) {
            return Ok(());
        }
    }

    if let Ok(image) = clipboard.get_image() {
        let signature =
            image_content_hash(&image.bytes, image.width as u32, image.height as u32);
        let is_known = {
            let g = LAST_CAPTURE.lock().map_err(|e| e.to_string())?;
            g.image_hash.as_ref() == Some(&signature)
        };
        if !is_known {
            try_capture_image(app, state, &image, &signature, &source, prefs)?;
        }
        return Ok(());
    }

    if let Ok(text) = clipboard.get_text() {
        let trimmed = text.trim().to_string();
        if !trimmed.is_empty() {
            try_capture_text(app, state, trimmed, &source, prefs)?;
        }
    }

    if let Some(paths) = read_file_drop() {
        try_capture_files(app, state, paths, &source, prefs)?;
    }

    Ok(())
}

#[cfg(target_os = "windows")]
fn read_file_drop() -> Option<Vec<String>> {
    use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
    use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};

    const CF_HDROP: u32 = 15;

    unsafe {
        OpenClipboard(None).ok()?;

        let files = GetClipboardData(CF_HDROP).ok().map(|handle| {
            let hdrop = HDROP(handle.0);
            let count = DragQueryFileW(hdrop, u32::MAX, None);
            (0..count)
                .filter_map(|i| {
                    let needed = DragQueryFileW(hdrop, i, None);
                    if needed == 0 {
                        return None;
                    }
                    let mut buf = vec![0u16; needed as usize + 1];
                    let len = DragQueryFileW(hdrop, i, Some(&mut buf));
                    if len == 0 {
                        return None;
                    }
                    Some(String::from_utf16_lossy(&buf[..len as usize]))
                })
                .collect::<Vec<_>>()
        });

        let _ = CloseClipboard();
        files.filter(|v| !v.is_empty())
    }
}

#[cfg(not(target_os = "windows"))]
fn start_polling(app: AppHandle, state: AppState) {
    std::thread::spawn(move || {
        let mut clipboard = match Clipboard::new() {
            Ok(c) => c,
            Err(e) => {
                eprintln!("clipboard watcher: {e}");
                return;
            }
        };

        loop {
            std::thread::sleep(Duration::from_millis(450));

            let prefs = match state.preferences.get_preferences() {
                Ok(p) => p,
                Err(_) => continue,
            };
            if !prefs.clipboard.enabled {
                continue;
            }

            // Snapshot source immediately at poll time
            let source = get_foreground_app();

            if let Err(e) = process_clipboard_poll(&app, &state, &mut clipboard, source, &prefs) {
                eprintln!("clipboard watcher: {e}");
            }
        }
    });
}

#[cfg(not(target_os = "windows"))]
fn process_clipboard_poll(
    app: &AppHandle,
    state: &AppState,
    clipboard: &mut Clipboard,
    source: Option<SourceApp>,
    prefs: &crate::preferences::models::Preferences,
) -> Result<(), String> {
    if let Some(ref s) = source {
        if is_own_process(s) || is_app_ignored(s, &prefs.clipboard.ignored_apps) {
            return Ok(());
        }
    }

    if let Ok(image) = clipboard.get_image() {
        let signature =
            image_content_hash(&image.bytes, image.width as u32, image.height as u32);
        let is_known = {
            let g = LAST_CAPTURE.lock().map_err(|e| e.to_string())?;
            g.image_hash.as_ref() == Some(&signature)
        };
        if !is_known {
            try_capture_image(app, state, &image, &signature, &source, prefs)?;
        }
        return Ok(());
    }

    if let Ok(text) = clipboard.get_text() {
        let trimmed = text.trim().to_string();
        if !trimmed.is_empty() {
            try_capture_text(app, state, trimmed, &source, prefs)?;
        }
    }

    Ok(())
}

fn try_capture_text(
    app: &AppHandle,
    state: &AppState,
    text: String,
    source: &Option<SourceApp>,
    prefs: &crate::preferences::models::Preferences,
) -> Result<bool, String> {
    {
        let g = LAST_CAPTURE.lock().map_err(|e| e.to_string())?;
        if g.text.as_ref() == Some(&text) {
            return Ok(false);
        }
    }

    // shortcut: 1 MB cap, raise if users report missing large copies
    if text.len() > 1_000_000 {
        return Ok(false);
    }

    if prefs.clipboard.ignore_passwords && looks_like_password(&text) {
        return Ok(false);
    }

    if state
        .clipboard
        .latest_matches(ClipboardContentType::Text, Some(&text), None)?
    {
        return Ok(false);
    }

    let created_at = chrono_timestamp();
    state.clipboard.insert_item(
        ClipboardContentType::Text,
        Some(&text),
        None,
        source.as_ref().map(|s| s.name.as_str()),
        source
            .as_ref()
            .map(|s| s.path.as_str())
            .filter(|p| !p.is_empty()),
        created_at,
        None,
    )?;
    let removed = state
        .clipboard
        .trim_to_limit(prefs.clipboard.history_limit)?;
    cleanup_image_files(&removed);
    remember_text(text);
    emit_updated(app);
    Ok(true)
}

// Trailing separator marks a folder so the UI can show a folder icon.
fn mark_folders(paths: Vec<String>) -> Vec<String> {
    paths
        .into_iter()
        .map(|p| {
            if Path::new(&p).is_dir() && !p.ends_with('\\') && !p.ends_with('/') {
                format!("{p}\\")
            } else {
                p
            }
        })
        .collect()
}

fn try_capture_files(
    app: &AppHandle,
    state: &AppState,
    paths: Vec<String>,
    source: &Option<SourceApp>,
    prefs: &crate::preferences::models::Preferences,
) -> Result<bool, String> {
    let json = serde_json::to_string(&mark_folders(paths)).map_err(|e| e.to_string())?;
    {
        let g = LAST_CAPTURE.lock().map_err(|e| e.to_string())?;
        if g.text.as_ref() == Some(&json) {
            return Ok(false);
        }
    }

    if state
        .clipboard
        .latest_matches(ClipboardContentType::Files, Some(&json), None)?
    {
        return Ok(false);
    }

    let created_at = chrono_timestamp();
    state.clipboard.insert_item(
        ClipboardContentType::Files,
        Some(&json),
        None,
        source.as_ref().map(|s| s.name.as_str()),
        source
            .as_ref()
            .map(|s| s.path.as_str())
            .filter(|p| !p.is_empty()),
        created_at,
        None,
    )?;
    let removed = state
        .clipboard
        .trim_to_limit(prefs.clipboard.history_limit)?;
    cleanup_image_files(&removed);
    remember_text(json);
    emit_updated(app);
    Ok(true)
}

fn try_capture_image(
    app: &AppHandle,
    state: &AppState,
    image: &ImageData,
    signature: &str,
    source: &Option<SourceApp>,
    prefs: &crate::preferences::models::Preferences,
) -> Result<bool, String> {
    let path = save_image(state, image)?;

    if state
        .clipboard
        .latest_matches(ClipboardContentType::Image, None, Some(signature))?
    {
        cleanup_image_files(&[path]);
        remember_image_signature(signature.to_string());
        return Ok(false);
    }

    let created_at = chrono_timestamp();
    state.clipboard.insert_item(
        ClipboardContentType::Image,
        None,
        Some(&path),
        source.as_ref().map(|s| s.name.as_str()),
        source
            .as_ref()
            .map(|s| s.path.as_str())
            .filter(|p| !p.is_empty()),
        created_at,
        Some(signature),
    )?;
    let removed = state
        .clipboard
        .trim_to_limit(prefs.clipboard.history_limit)?;
    cleanup_image_files(&removed);
    remember_image_signature(signature.to_string());
    emit_updated(app);
    Ok(true)
}

fn save_image(state: &AppState, image: &ImageData) -> Result<String, String> {
    let file_name = format!("{}.png", uuid_simple());
    let path = state.clipboard_images_dir.join(&file_name);
    let img = image::RgbaImage::from_raw(
        image.width as u32,
        image.height as u32,
        image.bytes.to_vec(),
    )
    .ok_or_else(|| "invalid image dimensions".to_string())?;
    let mut buffer = Vec::with_capacity(img.len());
    image::codecs::png::PngEncoder::new_with_quality(
        &mut buffer,
        image::codecs::png::CompressionType::Fast,
        image::codecs::png::FilterType::NoFilter,
    )
    .write_image(
        img.as_raw(),
        img.width(),
        img.height(),
        image::ExtendedColorType::Rgba8,
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(&path, &buffer).map_err(|e| e.to_string())?;

    write_thumbnail(&img, &path);

    Ok(path.to_string_lossy().into_owned())
}

/// Small sidecar so the list doesn't decode full-size images.
fn write_thumbnail(img: &image::RgbaImage, full_path: &std::path::Path) {
    let (w, h) = fit_within(img.width(), img.height(), 160);
    if (w, h) == (img.width(), img.height()) {
        return; // small enough — list uses the full file
    }

    let thumb = image::imageops::resize(img, w, h, image::imageops::FilterType::Triangle);
    let mut buf = Vec::new();
    let encoded = image::codecs::png::PngEncoder::new_with_quality(
        &mut buf,
        image::codecs::png::CompressionType::Fast,
        image::codecs::png::FilterType::NoFilter,
    )
    .write_image(thumb.as_raw(), w, h, image::ExtendedColorType::Rgba8);

    if let Err(e) = encoded {
        eprintln!("clipboard thumb encode: {e}");
        return;
    }
    let thumb_path = thumb_path_for(&full_path.to_string_lossy());
    if let Err(e) = std::fs::write(thumb_path, buf) {
        eprintln!("clipboard thumb write: {e}");
    }
}

fn fit_within(w: u32, h: u32, max: u32) -> (u32, u32) {
    if w <= max && h <= max {
        return (w, h);
    }
    let scale = (max as f64 / w.max(h) as f64).min(1.0);
    (((w as f64 * scale) as u32).max(1), ((h as f64 * scale) as u32).max(1))
}

pub fn thumb_path_for(image_path: &str) -> String {
    format!("{image_path}.thumb.png")
}

fn is_own_process(source: &SourceApp) -> bool {
    if let Ok(exe) = std::env::current_exe() {
        let own = exe.to_string_lossy().to_lowercase();
        let cur = source.path.to_lowercase();
        if !cur.is_empty() && cur == own {
            return true;
        }
    }
    source.name.eq_ignore_ascii_case("kova") || source.name.eq_ignore_ascii_case("app")
}

fn looks_like_password(text: &str) -> bool {
    if text.len() > 128 {
        return false;
    }
    text.len() >= 12
        && text.chars().any(|c| c.is_uppercase())
        && text.chars().any(|c| c.is_lowercase())
        && text.chars().any(|c| c.is_ascii_digit())
        && text
            .chars()
            .any(|c| !c.is_alphanumeric() && !c.is_whitespace())
}

fn chrono_timestamp() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn uuid_simple() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{:x}", nanos)
}

fn emit_updated(app: &AppHandle) {
    let _ = app.emit("clipboard-history-updated", ());
}

pub fn cleanup_image_files(paths: &[String]) {
    for p in paths {
        let _ = std::fs::remove_file(p);
        let _ = std::fs::remove_file(thumb_path_for(p));
    }
}

pub fn clear_history_files(state: &AppState) -> Result<(), String> {
    cleanup_image_files(&state.clipboard.clear_history()?);
    Ok(())
}

pub fn delete_item_files(state: &AppState, id: i64) -> Result<(), String> {
    if let Some(path) = state.clipboard.delete_item(id)? {
        cleanup_image_files(&[path]);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::mark_folders;

    #[test]
    fn marks_directories_with_trailing_separator() {
        let dir = std::env::temp_dir().join("kova_mark_folders_test");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.txt");
        std::fs::write(&file, "x").unwrap();

        let out = mark_folders(vec![
            dir.to_string_lossy().to_string(),
            file.to_string_lossy().to_string(),
        ]);

        assert!(out[0].ends_with('\\'), "folder should end with separator");
        assert!(!out[1].ends_with('\\'), "file should not");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
