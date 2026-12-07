mod update;

use std::path::PathBuf;

#[tauri::command]
async fn plan_update(zip: String, folder: String) -> Result<update::Plan, String> {
    tauri::async_runtime::spawn_blocking(move || update::plan(&PathBuf::from(zip), &PathBuf::from(folder)))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn apply_update(zip: String, folder: String, delete_old: bool) -> Result<update::Outcome, String> {
    tauri::async_runtime::spawn_blocking(move || update::apply(&PathBuf::from(zip), &PathBuf::from(folder), delete_old))
        .await
        .map_err(|e| e.to_string())?
}

/// Thả vào một đường dẫn: là thư mục hay tệp.
#[tauri::command]
fn path_kind(path: String) -> &'static str {
    let path = PathBuf::from(path);
    if path.is_dir() {
        "dir"
    } else if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")) {
        "zip"
    } else {
        "other"
    }
}

/// Đường dẫn truyền khi mở app (Windows: kéo zip và thư mục thả lên biểu tượng app).
#[tauri::command]
fn startup_paths() -> Vec<String> {
    std::env::args().skip(1).filter(|a| PathBuf::from(a).exists()).collect()
}

/// Mở thư mục bằng File Explorer / Finder.
#[tauri::command]
fn reveal(path: String) -> Result<(), String> {
    let program = if cfg!(windows) { "explorer" } else if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    std::process::Command::new(program).arg(path).spawn().map(|_| ()).map_err(|e| e.to_string())
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![plan_update, apply_update, path_kind, reveal, startup_paths])
        .run(tauri::generate_context!())
        .expect("không khởi động được ứng dụng");
}
