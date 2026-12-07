use serde::{Serialize, Serializer};

/// Lỗi trả về cho giao diện. `kind` giúp giao diện phân biệt xung đột (cần tải lại)
/// với lỗi thường.
#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("{0}")]
    Missing(String),
    #[error("{0}")]
    Conflict(String),
    #[error("{0}")]
    Invalid(String),
    #[error("Lỗi cơ sở dữ liệu: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("Lỗi đọc/ghi tệp: {0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Other(String),
}

impl AppError {
    pub fn kind(&self) -> &'static str {
        match self {
            AppError::Missing(_) => "missing",
            AppError::Conflict(_) => "conflict",
            AppError::Invalid(_) => "invalid",
            AppError::Db(_) => "db",
            AppError::Io(_) => "io",
            AppError::Other(_) => "other",
        }
    }
}

impl Serialize for AppError {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut s = serializer.serialize_struct("AppError", 2)?;
        s.serialize_field("kind", self.kind())?;
        s.serialize_field("message", &self.to_string())?;
        s.end()
    }
}

pub type Result<T> = std::result::Result<T, AppError>;

pub fn missing_job() -> AppError {
    AppError::Missing("Không tìm thấy tài liệu.".into())
}

pub fn missing_project() -> AppError {
    AppError::Missing("Không tìm thấy dự án.".into())
}

pub fn missing_block() -> AppError {
    AppError::Missing("Không tìm thấy đoạn này.".into())
}
