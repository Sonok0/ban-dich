pub mod bundle;
pub mod commands;
pub mod db;
pub mod db_terms;
pub mod engine;
pub mod error;
pub mod export;
pub mod format;
pub mod glossary;
pub mod llm;
pub mod location;
pub mod model;
pub mod secrets;
pub mod segment;
pub mod sidecar;
pub mod termbase;
pub mod termimport;
pub mod text;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use tauri::{AppHandle, Emitter, Manager, RunEvent};

use engine::{Engine, Notify};

struct EventNotify(AppHandle);

impl Notify for EventNotify {
    fn job_changed(&self, job_id: &str) {
        let _ = self.0.emit("job-changed", job_id);
    }
}

/// Tệp `.bandich` người dùng mở bằng app (nhấp đúp, kéo vào biểu tượng) nhưng giao diện
/// chưa xử lý. Giao diện lấy ra khi khởi động và nhận thêm qua sự kiện "open-files".
#[derive(Default)]
pub struct PendingOpens(pub Mutex<Vec<String>>);

fn queue_open(app: &AppHandle, paths: Vec<PathBuf>) {
    if paths.is_empty() {
        return;
    }
    let paths: Vec<String> = paths.iter().map(|p| p.display().to_string()).collect();
    if let Some(pending) = app.try_state::<PendingOpens>() {
        pending.0.lock().unwrap_or_else(|e| e.into_inner()).extend(paths.iter().cloned());
    }
    let _ = app.emit("open-files", paths);
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

fn resolve_location(app: &AppHandle) -> location::Resolved {
    let args: Vec<String> = std::env::args().collect();
    let default_dir = app.path().app_local_data_dir().unwrap_or_else(|_| PathBuf::from("data"));
    let config_dir = app.path().app_config_dir().unwrap_or_else(|_| default_dir.clone());
    location::resolve(&args, std::env::var("BANDICH_DATA").ok(), &config_dir, &default_dir)
}

fn sidecar_script(app: &AppHandle) -> PathBuf {
    let bundled = app
        .path()
        .resolve("sidecar/extract.py", tauri::path::BaseDirectory::Resource)
        .ok()
        .filter(|p| p.is_file());
    bundled.unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../sidecar/extract.py"))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            // App đã mở mà người dùng nhấp đúp thêm một tệp .bandich (Windows/Linux).
            queue_open(app, bundle::paths_in_args(&args));
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .manage(PendingOpens::default())
        .setup(|app| {
            let handle = app.handle().clone();
            let location = resolve_location(&handle);
            let engine = Engine::start(&location.dir, sidecar_script(&handle), Arc::new(EventNotify(handle.clone())), secrets::load())
                .map_err(|e| Box::new(std::io::Error::other(format!("Không mở được thư mục dữ liệu {}: {e}", location.dir.display()))))?;
            app.manage(engine);
            app.manage(location);
            // Mở app bằng cách nhấp đúp tệp .bandich (Windows/Linux truyền đường dẫn qua tham số).
            let args: Vec<String> = std::env::args().collect();
            queue_open(&handle, bundle::paths_in_args(&args));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::health,
            commands::python_status,
            commands::get_settings,
            commands::save_settings,
            commands::has_api_key,
            commands::save_api_key,
            commands::data_dir,
            commands::data_location,
            commands::change_data_dir,
            commands::restart_app,
            commands::list_projects,
            commands::create_project,
            commands::rename_project,
            commands::delete_project,
            commands::get_guide,
            commands::save_guide,
            commands::export_project,
            commands::import_project,
            commands::take_pending_opens,
            commands::list_jobs,
            commands::get_job,
            commands::import_pdf,
            commands::move_job,
            commands::delete_job,
            commands::edit_block,
            commands::retry_block,
            commands::resolve_candidate,
            commands::set_ignored,
            commands::resume_job,
            commands::export_job,
            commands::reread_job,
            commands::list_glossaries,
            commands::create_glossary,
            commands::update_glossary,
            commands::delete_glossary,
            commands::query_terms,
            commands::save_term,
            commands::delete_terms,
            commands::update_terms,
            commands::preview_term_import,
            commands::apply_term_import,
            commands::export_glossary,
            commands::job_glossaries,
            commands::set_job_glossaries,
            commands::check_terms,
            commands::retranslate_terms,
            commands::retranslate_concise,
            commands::skip_regions,
            commands::set_skip_regions,
            commands::pdf_bytes,
            commands::import_legacy,
        ])
        .build(tauri::generate_context!())
        .expect("không khởi động được Bản Dịch");

    app.run(|handle, event| match event {
        RunEvent::Exit => {
            if let Some(engine) = handle.try_state::<Arc<Engine>>() {
                // Hủy lệnh gọi API và tiến trình đọc PDF; tài liệu dở dang sẽ chạy tiếp ở lần mở sau.
                engine.shutdown();
                std::thread::sleep(std::time::Duration::from_millis(150));
            }
        }
        // macOS: mở tệp .bandich từ Finder (nhấp đúp hoặc kéo vào biểu tượng trên Dock).
        #[cfg(target_os = "macos")]
        RunEvent::Opened { urls } => {
            let paths = urls
                .iter()
                .filter_map(|u| u.to_file_path().ok())
                .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("bandich")))
                .collect();
            queue_open(handle, paths);
        }
        _ => {}
    });
}
