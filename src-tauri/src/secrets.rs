//! API key lưu trong kho khóa của hệ điều hành (Windows Credential Manager),
//! không nằm trong tệp cài đặt. Có thể đặt qua biến môi trường DEEPSEEK_API_KEY.

use crate::error::{AppError, Result};

const SERVICE: &str = "vn.bandich.app";
const ACCOUNT: &str = "api-key";

fn entry() -> Result<keyring::Entry> {
    keyring::Entry::new(SERVICE, ACCOUNT).map_err(|e| AppError::Other(format!("Không mở được kho khóa của hệ điều hành: {e}")))
}

pub fn load() -> Option<String> {
    let stored = entry().ok().and_then(|e| e.get_password().ok()).filter(|k| !k.trim().is_empty());
    stored.or_else(|| std::env::var("DEEPSEEK_API_KEY").ok().filter(|k| !k.trim().is_empty()))
}

/// Lưu khóa mới; chuỗi rỗng nghĩa là xóa khóa.
pub fn save(key: &str) -> Result<()> {
    let entry = entry()?;
    let key = key.trim();
    if key.is_empty() {
        return match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(AppError::Other(format!("Không xóa được API key: {e}"))),
        };
    }
    entry.set_password(key).map_err(|e| AppError::Other(format!("Không lưu được API key vào kho khóa: {e}")))
}
