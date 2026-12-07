//! Nơi đặt thư mục dữ liệu. Lựa chọn của người dùng lưu trong `location.json` ở thư mục
//! cấu hình của app (nằm ngoài thư mục dữ liệu, để vẫn đọc được khi dữ liệu đã chuyển đi).
//!
//! Thứ tự ưu tiên: tham số `--data` → biến môi trường BANDICH_DATA → thư mục người dùng
//! chọn trong Cài đặt → thư mục mặc định của hệ điều hành.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{AppError, Result};

pub const STORE_FILE: &str = "ban-dich.sqlite3";
const LOCATION_FILE: &str = "location.json";

#[derive(Serialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Argument,
    Environment,
    Chosen,
    Default,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Resolved {
    pub dir: PathBuf,
    pub source: Source,
    pub default_dir: PathBuf,
    #[serde(skip)]
    pub config_dir: PathBuf,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct LocationFile {
    data_dir: Option<String>,
}

pub fn resolve(args: &[String], env: Option<String>, config_dir: &Path, default_dir: &Path) -> Resolved {
    let make = |dir: PathBuf, source| Resolved { dir, source, default_dir: default_dir.to_path_buf(), config_dir: config_dir.to_path_buf() };
    if let Some(i) = args.iter().position(|a| a == "--data") {
        if let Some(value) = args.get(i + 1) {
            return make(PathBuf::from(value), Source::Argument);
        }
    }
    if let Some(value) = env.filter(|v| !v.trim().is_empty()) {
        return make(PathBuf::from(value), Source::Environment);
    }
    let chosen = std::fs::read(config_dir.join(LOCATION_FILE))
        .ok()
        .and_then(|data| serde_json::from_slice::<LocationFile>(&data).ok())
        .and_then(|l| l.data_dir)
        .filter(|d| !d.trim().is_empty());
    match chosen {
        Some(dir) => make(PathBuf::from(dir), Source::Chosen),
        None => make(default_dir.to_path_buf(), Source::Default),
    }
}

/// Ghi lựa chọn (None: quay về thư mục mặc định).
pub fn save_choice(config_dir: &Path, dir: Option<&Path>) -> Result<()> {
    std::fs::create_dir_all(config_dir)?;
    let file = config_dir.join(LOCATION_FILE);
    match dir {
        None => match std::fs::remove_file(&file) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        },
        Some(dir) => {
            let data = serde_json::to_vec_pretty(&LocationFile { data_dir: Some(dir.display().to_string()) })
                .map_err(|e| AppError::Other(e.to_string()))?;
            crate::engine::write_atomic(&file, &data)
        }
    }
}

pub fn has_store(dir: &Path) -> bool {
    dir.join(STORE_FILE).is_file()
}

/// Tạo thư mục nếu chưa có và thử ghi một tệp.
pub fn check_writable(dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let probe = dir.join(format!(".ban-dich-probe-{}", uuid::Uuid::new_v4().simple()));
    std::fs::write(&probe, b"ok").map_err(|e| AppError::Invalid(format!("Không ghi được vào thư mục này: {e}")))?;
    let _ = std::fs::remove_file(probe);
    Ok(())
}

/// Chép kho dữ liệu (đã checkpoint WAL) sang thư mục mới. Trả về số tệp đã chép.
/// Thư mục đích không được chứa sẵn dữ liệu Bản Dịch và không được nằm trong thư mục cũ.
pub fn copy_store(from: &Path, to: &Path) -> Result<usize> {
    let from_real = from.canonicalize()?;
    check_writable(to)?;
    let to_real = to.canonicalize()?;
    if to_real == from_real || to_real.starts_with(&from_real) {
        return Err(AppError::Invalid("Hãy chọn một thư mục khác, không nằm trong thư mục dữ liệu hiện tại.".into()));
    }
    if has_store(to) {
        return Err(AppError::Conflict("Thư mục này đã có dữ liệu Bản Dịch. Chọn \"Dùng dữ liệu có sẵn\" hoặc một thư mục trống.".into()));
    }
    let mut copied = 0;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let wanted = name == STORE_FILE || name == "settings.json" || name.to_lowercase().ends_with(".pdf");
        if wanted && entry.file_type()?.is_file() {
            std::fs::copy(entry.path(), to.join(&name))?;
            copied += 1;
        }
    }
    // Kiểm tra bản chép mở được và đủ tài liệu.
    let count = |dir: &Path| -> Result<i64> {
        let conn = rusqlite::Connection::open_with_flags(dir.join(STORE_FILE), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        Ok(conn.query_row("SELECT COUNT(*) FROM jobs", [], |r| r.get(0))?)
    };
    if count(from)? != count(to)? {
        return Err(AppError::Other("Bản chép dữ liệu không khớp với bản gốc; chưa chuyển thư mục.".into()));
    }
    Ok(copied)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;
    use crate::model::DEFAULT_PROJECT;

    #[test]
    fn resolution_order_is_argument_env_choice_default() {
        let dir = tempfile::tempdir().unwrap();
        let (config, default) = (dir.path().join("config"), dir.path().join("default"));
        let args = |extra: &[&str]| -> Vec<String> { std::iter::once("app").chain(extra.iter().copied()).map(String::from).collect() };
        assert_eq!(resolve(&args(&[]), None, &config, &default).source, Source::Default);
        save_choice(&config, Some(&dir.path().join("chosen"))).unwrap();
        let chosen = resolve(&args(&[]), None, &config, &default);
        assert_eq!((chosen.source, chosen.dir), (Source::Chosen, dir.path().join("chosen")));
        assert_eq!(resolve(&args(&[]), Some("/env".into()), &config, &default).source, Source::Environment);
        assert_eq!(resolve(&args(&["--data", "/arg"]), Some("/env".into()), &config, &default).dir, PathBuf::from("/arg"));
        save_choice(&config, None).unwrap();
        assert_eq!(resolve(&args(&[]), None, &config, &default).source, Source::Default);
    }

    #[test]
    fn copy_moves_everything_and_refuses_unsafe_targets() {
        let dir = tempfile::tempdir().unwrap();
        let (old, new) = (dir.path().join("old"), dir.path().join("new"));
        let db = Db::open(&old).unwrap();
        db.create_job("a.pdf", "en", "vi", b"%PDF-a", DEFAULT_PROJECT).unwrap();
        db.set_status(&db.list_jobs(None).unwrap()[0].id, crate::model::READY, "").unwrap();
        std::fs::write(old.join("settings.json"), b"{}").unwrap();
        db.checkpoint().unwrap();

        assert!(copy_store(&old, &old.join("sub")).is_err(), "không chép vào trong thư mục cũ");
        assert_eq!(copy_store(&old, &new).unwrap(), 3);
        let moved = Db::open(&new).unwrap();
        assert_eq!(moved.list_jobs(None).unwrap().len(), 1);
        assert!(matches!(copy_store(&old, &new), Err(AppError::Conflict(_))), "đích đã có dữ liệu");
    }
}
