//! Tệp dự án `.bandich`: một tệp zip chứa `project.json` (dự án, hướng dẫn dịch, thuật ngữ,
//! tài liệu, từng câu, bản dịch, chỉnh sửa, chi phí) và các PDF gốc trong thư mục `pdf/`.
//! Dùng để sao lưu, chuyển giữa Windows và macOS, hoặc gửi người khác hiệu đính.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use uuid::Uuid;
use zip::write::SimpleFileOptions;

use crate::db::{Db, MAX_PDF};
use crate::error::{AppError, Result};
use crate::glossary::Guide;
use crate::model::{is_active, Job, Project};

pub const FORMAT: &str = "ban-dich-project";
/// 2: thêm các bộ thuật ngữ (bản 0.5). Vẫn đọc được tệp bản 1.
pub const VERSION: u32 = 2;
/// Giới hạn đọc project.json, chống tệp nén "bom".
const MAX_MANIFEST: u64 = 256 * 1024 * 1024;
const MAX_JOBS: usize = 2000;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    format: String,
    version: u32,
    app_version: String,
    exported: String,
    project: ProjectInfo,
    guide: Guide,
    jobs: Vec<Entry>,
    /// Các bộ thuật ngữ dự án và tài liệu dùng (mã gốc để nối với `guide.glossaries`, `Entry::glossaries`).
    #[serde(default)]
    glossaries: Vec<BundleGlossary>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BundleGlossary {
    id: String,
    name: String,
    #[serde(default)]
    group: String,
    terms: Vec<crate::termbase::Term>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProjectInfo {
    name: String,
    created: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    file: String,
    job: Job,
    #[serde(default)]
    glossaries: Vec<String>,
}

fn bad_file() -> AppError {
    AppError::Invalid("Tệp này không phải tệp dự án Bản Dịch hợp lệ (.bandich).".into())
}

fn zip_error(error: zip::result::ZipError) -> AppError {
    match error {
        zip::result::ZipError::Io(e) => AppError::Io(e),
        _ => bad_file(),
    }
}

/// Xuất một dự án ra `path`. Trả về số tài liệu đã xuất.
pub fn export_project(db: &Db, project_id: &str, path: &Path) -> Result<usize> {
    let project: Project = db.project(project_id)?;
    let jobs = db.project_jobs(project_id)?;
    if jobs.iter().any(|j| is_active(&j.status)) {
        return Err(AppError::Conflict("Hãy đợi các tài liệu đang dịch trong dự án hoàn tất rồi xuất.".into()));
    }
    let guide = db.guide(project_id)?;
    let mut entries = Vec::new();
    let mut used: Vec<String> = guide.glossaries.clone();
    for (i, job) in jobs.into_iter().enumerate() {
        let glossaries = db.job_glossaries(&job.id)?;
        for id in &glossaries {
            if !used.contains(id) {
                used.push(id.clone());
            }
        }
        entries.push(Entry { file: format!("pdf/{:04}.pdf", i + 1), job, glossaries });
    }
    let mut glossaries = Vec::new();
    for id in used {
        let info = db.glossary(&id)?;
        let terms = db.all_terms(&id)?.into_iter().map(|t| crate::termbase::Term { id: 0, glossary_id: String::new(), ..t }).collect();
        glossaries.push(BundleGlossary { id, name: info.name, group: info.group, terms });
    }
    let manifest = Manifest {
        format: FORMAT.into(),
        version: VERSION,
        app_version: env!("CARGO_PKG_VERSION").into(),
        exported: crate::db::now(),
        project: ProjectInfo { name: project.name.clone(), created: project.created.clone() },
        guide,
        jobs: entries,
        glossaries,
    };

    // Ghi vào tệp tạm cùng thư mục rồi đổi tên: tệp đích không bao giờ bị ghi dở.
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let temporary = parent.join(format!(".ban-dich-{}.tmp", Uuid::new_v4().simple()));
    let result = (|| -> Result<()> {
        let mut writer = zip::ZipWriter::new(std::fs::File::create(&temporary)?);
        let deflated = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        let stored = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        writer.start_file("project.json", deflated).map_err(zip_error)?;
        writer.write_all(&serde_json::to_vec(&manifest).map_err(|e| AppError::Other(e.to_string()))?)?;
        for entry in &manifest.jobs {
            // PDF vốn đã nén: lưu nguyên để xuất nhanh.
            writer.start_file(entry.file.as_str(), stored).map_err(zip_error)?;
            writer.write_all(&std::fs::read(db.source_path(&entry.job.id))?)?;
        }
        writer.finish().map_err(zip_error)?.sync_all()?;
        std::fs::rename(&temporary, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result.map(|_| manifest.jobs.len())
}

/// Nhập tệp `.bandich` thành một dự án mới (không ghi đè dữ liệu đang có).
pub fn import_project(db: &Db, path: &Path) -> Result<Project> {
    let mut archive = zip::ZipArchive::new(std::fs::File::open(path)?).map_err(zip_error)?;
    let manifest: Manifest = {
        let entry = archive.by_name("project.json").map_err(|_| bad_file())?;
        if entry.size() > MAX_MANIFEST {
            return Err(bad_file());
        }
        let mut data = Vec::new();
        entry.take(MAX_MANIFEST + 1).read_to_end(&mut data)?;
        serde_json::from_slice(&data).map_err(|_| bad_file())?
    };
    if manifest.format != FORMAT {
        return Err(bad_file());
    }
    if manifest.version > VERSION {
        return Err(AppError::Invalid("Tệp dự án được tạo bởi phiên bản Bản Dịch mới hơn. Hãy cập nhật app rồi nhập lại.".into()));
    }
    if manifest.jobs.len() > MAX_JOBS {
        return Err(bad_file());
    }
    let mut jobs = Vec::with_capacity(manifest.jobs.len());
    for entry in manifest.jobs {
        let file = archive.by_name(&entry.file).map_err(|_| bad_file())?;
        if file.size() > MAX_PDF as u64 {
            return Err(AppError::Invalid(format!("Tài liệu {} trong tệp dự án vượt quá 40 MB.", entry.job.name)));
        }
        let mut pdf = Vec::new();
        file.take(MAX_PDF as u64 + 1).read_to_end(&mut pdf)?;
        if pdf.len() > MAX_PDF || !pdf[..pdf.len().min(1024)].windows(5).any(|w| w == b"%PDF-") {
            return Err(bad_file());
        }
        jobs.push((entry.job, pdf, entry.glossaries));
    }
    // Bộ thuật ngữ: dùng lại bộ đang có nếu trùng tên và trùng nội dung, nếu không thì tạo bộ mới.
    let existing = db.list_glossaries()?;
    let mut mapping: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for glossary in &manifest.glossaries {
        let signature = |terms: &[crate::termbase::Term]| {
            let mut pairs: Vec<(String, String)> = terms.iter().map(|t| (t.source.to_lowercase(), t.target.clone())).collect();
            pairs.sort();
            pairs
        };
        let wanted = signature(&glossary.terms);
        let mut reused = None;
        for candidate in existing.iter().filter(|g| g.name == glossary.name) {
            if signature(&db.all_terms(&candidate.id)?) == wanted {
                reused = Some(candidate.id.clone());
                break;
            }
        }
        let id = match reused {
            Some(id) => id,
            None => db.create_glossary_with_terms(&glossary.name, &glossary.group, &glossary.terms)?,
        };
        mapping.insert(glossary.id.clone(), id);
    }
    let remap = |ids: &[String]| -> Vec<String> { ids.iter().filter_map(|id| mapping.get(id).cloned()).collect() };
    let mut guide = manifest.guide;
    guide.glossaries = remap(&guide.glossaries);
    let jobs = jobs.into_iter().map(|(job, pdf, ids)| (job, pdf, remap(&ids))).collect();
    db.insert_imported(&manifest.project.name, guide, jobs)
}

/// Tệp `.bandich` trong danh sách tham số dòng lệnh (khi mở app bằng cách nhấp đúp tệp).
pub fn paths_in_args(args: &[String]) -> Vec<PathBuf> {
    args.iter()
        .skip(1)
        .filter(|a| a.to_lowercase().ends_with(".bandich"))
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::*;

    fn seeded(dir: &Path) -> (Db, String, String) {
        let db = Db::open(dir).unwrap();
        let project = db.create_project("Hồ sơ nhà cung cấp").unwrap();
        let term = crate::termbase::Term { source: "seal".into(), target: "gioăng".into(), ..Default::default() };
        let glossary = db.create_glossary_with_terms("Cơ khí", "Kỹ thuật", &[term]).unwrap();
        db.save_guide(&project.id, Guide { instructions: "Văn phong hành chính.".into(), glossaries: vec![glossary], terms: vec![] }).unwrap();
        let job = db.create_job("quy-trinh.pdf", "en", "vi", b"%PDF-1.7 test", &project.id).unwrap();
        let block = Block {
            id: 1, page: 1, kind: "paragraph".into(), source: "Keep it.".into(), group: 1, state: "translated".into(),
            machine: Some("Giữ lại.".into()), edited: Some("Hãy giữ lại.".into()), revision: 3,
            spans: Some(vec![[0, 12]]),
            layout: Layout { level: 2, sentences: vec![Sentence { start: 0, end: 8, rects: vec![[1.0, 2.0, 3.0, 4.0]] }], ..Default::default() },
            ..Default::default()
        };
        db.set_extracted(&job.id, 1, &[block]).unwrap();
        db.set_status(&job.id, READY, "").unwrap();
        (db, project.id, job.id)
    }

    #[test]
    fn export_then_import_round_trips_everything_without_overwriting() {
        let dir = tempfile::tempdir().unwrap();
        let (db, project_id, job_id) = seeded(&dir.path().join("a"));
        let file = dir.path().join("du-an.bandich");
        assert_eq!(export_project(&db, &project_id, &file).unwrap(), 1);

        // Nhập vào một kho khác (máy khác).
        let other = Db::open(&dir.path().join("b")).unwrap();
        let imported = import_project(&other, &file).unwrap();
        assert_eq!(imported.name, "Hồ sơ nhà cung cấp");
        let guide = other.guide(&imported.id).unwrap();
        assert_eq!(guide.instructions, "Văn phong hành chính.");
        assert_eq!(other.all_terms(&guide.glossaries[0]).unwrap()[0].target, "gioăng");
        assert_eq!(other.glossary(&guide.glossaries[0]).unwrap().name, "Cơ khí");
        let job = other.project_jobs(&imported.id).unwrap().remove(0);
        assert_ne!(job.id, job_id, "tài liệu nhập có mã mới");
        assert_eq!(job.status, READY);
        assert_eq!(job.blocks[0].current_text(), "Hãy giữ lại.");
        assert_eq!(other.job_glossaries(&job.id).unwrap(), guide.glossaries, "tài liệu giữ bộ thuật ngữ đã chọn");
        assert_eq!(job.blocks[0].revision, 3);
        assert_eq!(job.blocks[0].layout.sentences[0].rects, vec![[1.0, 2.0, 3.0, 4.0]]);
        assert_eq!(std::fs::read(other.source_path(&job.id)).unwrap(), b"%PDF-1.7 test");

        // Nhập lại vào chính kho cũ: tạo dự án mới, tên có hậu tố, dự án cũ giữ nguyên.
        let again = import_project(&db, &file).unwrap();
        assert_eq!(again.name, "Hồ sơ nhà cung cấp (nhập)");
        assert_eq!(db.project_jobs(&project_id).unwrap()[0].id, job_id);
        assert_eq!(import_project(&db, &file).unwrap().name, "Hồ sơ nhà cung cấp (nhập 2)");
        assert_eq!(db.list_glossaries().unwrap().len(), 1, "bộ trùng tên và nội dung được dùng lại");
    }

    #[test]
    fn active_jobs_block_export_and_broken_files_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let (db, project_id, job_id) = seeded(dir.path());
        db.set_status(&job_id, TRANSLATING, "").unwrap();
        assert!(matches!(export_project(&db, &project_id, &dir.path().join("x.bandich")), Err(AppError::Conflict(_))));
        assert!(!dir.path().join("x.bandich").exists());

        let fake = dir.path().join("fake.bandich");
        std::fs::write(&fake, b"not a zip").unwrap();
        assert!(matches!(import_project(&db, &fake), Err(AppError::Invalid(_))));

        // Zip hợp lệ nhưng sai định dạng bên trong.
        let wrong = dir.path().join("wrong.bandich");
        let mut writer = zip::ZipWriter::new(std::fs::File::create(&wrong).unwrap());
        writer.start_file("project.json", SimpleFileOptions::default()).unwrap();
        writer.write_all(br#"{"format":"other"}"#).unwrap();
        writer.finish().unwrap();
        assert!(matches!(import_project(&db, &wrong), Err(AppError::Invalid(_))));
    }

    #[test]
    fn interrupted_jobs_come_back_as_resumable() {
        let dir = tempfile::tempdir().unwrap();
        let (db, project_id, job_id) = seeded(&dir.path().join("a"));
        let file = dir.path().join("p.bandich");
        export_project(&db, &project_id, &file).unwrap();
        // Sửa tay tệp: giả lập tài liệu đang dịch dở lúc xuất (bản cũ hơn có thể cho phép).
        let mut archive = zip::ZipArchive::new(std::fs::File::open(&file).unwrap()).unwrap();
        let mut manifest: serde_json::Value = {
            let mut text = String::new();
            archive.by_name("project.json").unwrap().read_to_string(&mut text).unwrap();
            serde_json::from_str(&text).unwrap()
        };
        manifest["jobs"][0]["job"]["status"] = "translating".into();
        let edited = dir.path().join("q.bandich");
        let mut writer = zip::ZipWriter::new(std::fs::File::create(&edited).unwrap());
        writer.start_file("project.json", SimpleFileOptions::default()).unwrap();
        writer.write_all(manifest.to_string().as_bytes()).unwrap();
        writer.start_file("pdf/0001.pdf", SimpleFileOptions::default()).unwrap();
        writer.write_all(&std::fs::read(db.source_path(&job_id)).unwrap()).unwrap();
        writer.finish().unwrap();
        let other = Db::open(&dir.path().join("b")).unwrap();
        let project = import_project(&other, &edited).unwrap();
        let job = other.project_jobs(&project.id).unwrap().remove(0);
        assert_eq!(job.status, ERROR);
        assert!(other.recover().unwrap().is_empty(), "không tự chạy lại khi mở app");
    }

    #[test]
    fn finds_project_files_in_command_line() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Dự án.BANDICH");
        std::fs::write(&file, b"x").unwrap();
        let args = vec!["ban-dich".to_string(), "--flag".into(), file.display().to_string(), "/khong/co.bandich".into()];
        assert_eq!(paths_in_args(&args), vec![file]);
    }
}
