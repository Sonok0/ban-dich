//! Lệnh Tauri mà giao diện React gọi qua `invoke`.

use std::path::PathBuf;
use std::sync::Arc;

use tauri::{AppHandle, State};

use crate::location::{self, Resolved};

use crate::engine::Engine;
use crate::error::{AppError, Result};
use crate::model::*;

type Eng<'a> = State<'a, Arc<Engine>>;

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| AppError::Other(e.to_string()))?
}

#[tauri::command]
pub async fn health(engine: Eng<'_>) -> Result<Health> {
    Ok(engine.health().await)
}

#[tauri::command]
pub async fn python_status(engine: Eng<'_>) -> Result<std::result::Result<String, String>> {
    Ok(engine.python_status().await)
}

#[tauri::command]
pub async fn get_settings(engine: Eng<'_>) -> Result<Settings> {
    Ok(engine.settings())
}

#[tauri::command]
pub async fn save_settings(engine: Eng<'_>, settings: Settings) -> Result<Settings> {
    engine.save_settings(settings).await
}

#[tauri::command]
pub async fn has_api_key(engine: Eng<'_>) -> Result<bool> {
    Ok(engine.has_api_key())
}

/// Lưu API key vào Windows Credential Manager (chuỗi rỗng: xóa khóa).
#[tauri::command]
pub async fn save_api_key(engine: Eng<'_>, key: String) -> Result<()> {
    let engine = engine.inner().clone();
    blocking(move || engine.save_api_key(&key)).await
}

#[tauri::command]
pub async fn data_dir(engine: Eng<'_>) -> Result<String> {
    Ok(engine.db.dir().display().to_string())
}

/// Thư mục dữ liệu đang dùng, thư mục mặc định và nguồn của lựa chọn.
#[tauri::command]
pub async fn data_location(location: State<'_, Resolved>) -> Result<Resolved> {
    Ok(location.inner().clone())
}

/// Đổi thư mục dữ liệu (có hiệu lực sau khi khởi động lại app).
/// mode: "copy" chép dữ liệu hiện có sang; "use" dùng thư mục đó như đang có; "default" về mặc định.
#[tauri::command]
pub async fn change_data_dir(
    engine: Eng<'_>,
    location: State<'_, Resolved>,
    path: Option<String>,
    mode: String,
) -> Result<String> {
    if matches!(location.source, location::Source::Argument | location::Source::Environment) {
        return Err(AppError::Conflict("Thư mục dữ liệu đang được đặt bằng tham số/biến môi trường BANDICH_DATA; hãy đổi ở đó.".into()));
    }
    if engine.db.list_jobs(None)?.iter().any(|j| is_active(&j.status)) {
        return Err(AppError::Conflict("Hãy đợi các tài liệu đang dịch hoàn tất rồi đổi thư mục dữ liệu.".into()));
    }
    let engine = engine.inner().clone();
    let current = location.dir.clone();
    let config = location.config_dir.clone();
    let default_dir = location.default_dir.clone();
    blocking(move || {
        let target = match mode.as_str() {
            "default" => {
                location::save_choice(&config, None)?;
                return Ok(default_dir.display().to_string());
            }
            _ => PathBuf::from(path.ok_or_else(|| AppError::Invalid("Chưa chọn thư mục.".into()))?),
        };
        match mode.as_str() {
            "copy" => {
                engine.db.checkpoint()?;
                location::copy_store(&current, &target)?;
            }
            "use" => {
                if !location::has_store(&target) {
                    return Err(AppError::Invalid(
                        "Thư mục này chưa có dữ liệu Bản Dịch (không thấy ban-dich.sqlite3). Hãy chọn đúng thư mục, hoặc dùng \"Chuyển dữ liệu sang thư mục khác…\" để mang dữ liệu hiện tại sang.".into(),
                    ));
                }
                location::check_writable(&target)?
            }
            _ => return Err(AppError::Invalid("Cách đổi thư mục không hợp lệ.".into())),
        }
        let choice = (target != default_dir).then_some(target.as_path());
        location::save_choice(&config, choice)?;
        Ok(target.display().to_string())
    })
    .await
}

/// Khởi động lại app (sau khi đổi thư mục dữ liệu).
#[tauri::command]
pub async fn restart_app(app: AppHandle, engine: Eng<'_>) -> Result<()> {
    engine.shutdown();
    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    app.restart();
}

#[tauri::command]
pub async fn export_project(engine: Eng<'_>, project_id: String, path: String) -> Result<usize> {
    let engine = engine.inner().clone();
    blocking(move || crate::bundle::export_project(&engine.db, &project_id, &PathBuf::from(path))).await
}

#[tauri::command]
pub async fn import_project(engine: Eng<'_>, path: String) -> Result<Project> {
    let engine = engine.inner().clone();
    blocking(move || crate::bundle::import_project(&engine.db, &PathBuf::from(path))).await
}

/// Lấy (và xóa) danh sách tệp .bandich đang chờ nhập.
#[tauri::command]
pub async fn take_pending_opens(pending: State<'_, crate::PendingOpens>) -> Result<Vec<String>> {
    Ok(std::mem::take(&mut *pending.0.lock().unwrap_or_else(|e| e.into_inner())))
}

#[tauri::command]
pub async fn list_projects(engine: Eng<'_>) -> Result<Vec<Project>> {
    engine.db.projects()
}

#[tauri::command]
pub async fn create_project(engine: Eng<'_>, name: String) -> Result<Project> {
    engine.db.create_project(&name)
}

#[tauri::command]
pub async fn rename_project(engine: Eng<'_>, project_id: String, name: String) -> Result<Project> {
    engine.db.rename_project(&project_id, &name)
}

#[tauri::command]
pub async fn delete_project(engine: Eng<'_>, project_id: String) -> Result<()> {
    engine.db.delete_project(&project_id)
}

#[tauri::command]
pub async fn get_guide(engine: Eng<'_>, project_id: String) -> Result<crate::glossary::Guide> {
    engine.guide(&project_id)
}

#[tauri::command]
pub async fn save_guide(engine: Eng<'_>, project_id: String, guide: crate::glossary::Guide) -> Result<crate::glossary::Guide> {
    engine.save_guide(&project_id, guide)
}

#[tauri::command]
pub async fn list_jobs(engine: Eng<'_>, project_id: String) -> Result<Vec<JobSummary>> {
    engine.db.list_jobs(Some(&project_id))
}

#[tauri::command]
pub async fn get_job(engine: Eng<'_>, job_id: String) -> Result<Job> {
    engine.db.get_job(&job_id)
}

#[tauri::command]
pub async fn import_pdf(engine: Eng<'_>, path: String, source: String, target: String, project_id: String) -> Result<JobSummary> {
    let engine = engine.inner().clone();
    blocking(move || engine.import_pdf(&PathBuf::from(path), &source, &target, &project_id)).await
}

#[tauri::command]
pub async fn move_job(engine: Eng<'_>, job_id: String, project_id: String) -> Result<()> {
    engine.db.move_job(&job_id, &project_id)
}

#[tauri::command]
pub async fn delete_job(engine: Eng<'_>, job_id: String) -> Result<()> {
    engine.delete_job(&job_id)
}

#[tauri::command]
pub async fn edit_block(
    engine: Eng<'_>,
    job_id: String,
    block_id: i64,
    value: String,
    revision: i64,
    spans: Option<Vec<Span>>,
) -> Result<Block> {
    engine.edit(&job_id, block_id, &value, revision, spans)
}

#[tauri::command]
pub async fn retry_block(engine: Eng<'_>, job_id: String, block_id: i64) -> Result<Block> {
    engine.retry(&job_id, block_id)
}

#[tauri::command]
pub async fn resolve_candidate(engine: Eng<'_>, job_id: String, block_id: i64, revision: i64, apply: bool) -> Result<Block> {
    engine.resolve_candidate(&job_id, block_id, revision, apply)
}

#[tauri::command]
pub async fn set_ignored(engine: Eng<'_>, job_id: String, block_id: i64, ignored: bool) -> Result<Block> {
    engine.set_ignored(&job_id, block_id, ignored)
}

#[tauri::command]
pub async fn resume_job(engine: Eng<'_>, job_id: String) -> Result<()> {
    engine.resume(&job_id)
}

#[tauri::command]
pub async fn export_job(
    engine: Eng<'_>,
    job_id: String,
    path: String,
    format: String,
    partial: bool,
) -> Result<crate::engine::ExportReport> {
    engine.export(&job_id, &PathBuf::from(path), &format, partial).await
}

/// Đọc lại PDF để cập nhật cấu trúc và định dạng; `apply = false` chỉ trả kế hoạch để xác nhận.
#[tauri::command]
pub async fn reread_job(engine: Eng<'_>, job_id: String, apply: bool) -> Result<crate::engine::RereadPlan> {
    engine.reread(&job_id, apply).await
}

/// Trả nguyên tệp PDF cho pdf.js (nhị phân, không mã hóa JSON).
#[tauri::command]
pub async fn pdf_bytes(engine: Eng<'_>, job_id: String) -> Result<tauri::ipc::Response> {
    engine.db.get_job(&job_id)?;
    let path = engine.db.source_path(&job_id);
    let data = tauri::async_runtime::spawn_blocking(move || std::fs::read(path))
        .await
        .map_err(|e| AppError::Other(e.to_string()))??;
    Ok(tauri::ipc::Response::new(data))
}

#[tauri::command]
pub async fn import_legacy(engine: Eng<'_>, folder: String) -> Result<usize> {
    let engine = engine.inner().clone();
    blocking(move || engine.db.import_legacy(&PathBuf::from(folder))).await
}

// ---------- Kho thuật ngữ ----------

#[tauri::command]
pub async fn list_glossaries(engine: Eng<'_>) -> Result<Vec<crate::termbase::Glossary>> {
    engine.db.list_glossaries()
}

#[tauri::command]
pub async fn create_glossary(engine: Eng<'_>, name: String, group: String) -> Result<crate::termbase::Glossary> {
    let id = engine.db.create_glossary(&name, &group)?;
    engine.db.glossary(&id)
}

#[tauri::command]
pub async fn update_glossary(engine: Eng<'_>, id: String, name: String, group: String) -> Result<()> {
    engine.db.update_glossary(&id, &name, &group)
}

#[tauri::command]
pub async fn delete_glossary(engine: Eng<'_>, id: String) -> Result<()> {
    engine.db.delete_glossary(&id)
}

#[tauri::command]
pub async fn query_terms(engine: Eng<'_>, glossary_id: String, query: crate::db_terms::TermQuery) -> Result<crate::db_terms::TermPage> {
    engine.db.query_terms(&glossary_id, &query)
}

#[tauri::command]
pub async fn save_term(engine: Eng<'_>, term: crate::termbase::Term) -> Result<crate::termbase::Term> {
    engine.db.save_term(term)
}

#[tauri::command]
pub async fn delete_terms(engine: Eng<'_>, glossary_id: String, ids: Vec<i64>) -> Result<usize> {
    engine.db.delete_terms(&glossary_id, &ids)
}

#[tauri::command]
pub async fn update_terms(engine: Eng<'_>, glossary_id: String, ids: Vec<i64>, status: Option<String>, reviewed: bool) -> Result<usize> {
    engine.db.update_terms(&glossary_id, &ids, status.as_deref(), reviewed)
}

#[tauri::command]
pub async fn preview_term_import(engine: Eng<'_>, path: String) -> Result<crate::engine::ImportSummary> {
    let engine = engine.inner().clone();
    tauri::async_runtime::spawn_blocking(move || engine.preview_import(std::path::Path::new(&path)))
        .await
        .map_err(|e| crate::error::AppError::Other(e.to_string()))?
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppliedImport {
    glossary_id: String,
    result: crate::db_terms::ImportResult,
}

#[tauri::command]
pub async fn apply_term_import(engine: Eng<'_>, glossary_id: Option<String>, name: Option<String>, overwrite: bool) -> Result<AppliedImport> {
    let engine = engine.inner().clone();
    let (glossary_id, result) = tauri::async_runtime::spawn_blocking(move || engine.apply_import(glossary_id, name, overwrite))
        .await
        .map_err(|e| crate::error::AppError::Other(e.to_string()))??;
    Ok(AppliedImport { glossary_id, result })
}

#[tauri::command]
pub async fn export_glossary(engine: Eng<'_>, id: String, path: String) -> Result<usize> {
    engine.export_glossary(&id, std::path::Path::new(&path))
}

#[tauri::command]
pub async fn job_glossaries(engine: Eng<'_>, job_id: String) -> Result<Vec<String>> {
    engine.db.job_glossaries(&job_id)
}

#[tauri::command]
pub async fn set_job_glossaries(engine: Eng<'_>, job_id: String, ids: Vec<String>) -> Result<crate::engine::TermCheck> {
    engine.set_job_glossaries(&job_id, &ids)
}

#[tauri::command]
pub async fn check_terms(engine: Eng<'_>, job_id: String) -> Result<crate::engine::TermCheck> {
    engine.check_terms(&job_id)
}

#[tauri::command]
pub async fn retranslate_terms(engine: Eng<'_>, job_id: String) -> Result<usize> {
    engine.retranslate_terms(&job_id)
}

/// Dịch lại gọn hơn các khối không vừa khung khi xuất PDF giữ bố cục.
#[tauri::command]
pub async fn retranslate_concise(engine: Eng<'_>, job_id: String, ids: Vec<i64>) -> Result<usize> {
    engine.retranslate_concise(&job_id, &ids)
}

#[tauri::command]
pub async fn skip_regions(engine: Eng<'_>, job_id: String) -> Result<Vec<crate::model::SkipRegion>> {
    engine.skip_regions(&job_id)
}

/// Thay danh sách vùng bỏ qua (đầu trang, chân trang…) của tài liệu.
#[tauri::command]
pub async fn set_skip_regions(engine: Eng<'_>, job_id: String, regions: Vec<crate::model::SkipRegion>) -> Result<crate::engine::SkipResult> {
    engine.set_skip_regions(&job_id, regions)
}
