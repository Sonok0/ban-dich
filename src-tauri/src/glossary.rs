//! Hướng dẫn dịch của dự án và các bộ thuật ngữ mặc định.
//!
//! Thuật ngữ nằm trong kho thuật ngữ (xem `termbase`). `Term` ở đây là dạng cũ của bản 0.4,
//! chỉ còn dùng để chuyển dữ liệu cũ và đọc tệp .bandich cũ.

use serde::{Deserialize, Serialize};

use crate::error::{AppError, Result};

pub const MAX_TERMS: usize = 20_000;
pub const MAX_TERM_CHARS: usize = 200;
pub const MAX_INSTRUCTIONS: usize = 2000;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Term {
    pub en: String,
    pub vi: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Guide {
    /// Bối cảnh, văn phong… do người dùng viết; được thêm vào prompt hệ thống.
    pub instructions: String,
    /// Bộ thuật ngữ mặc định của dự án (tài liệu mới được chọn sẵn các bộ này), theo thứ tự ưu tiên.
    pub glossaries: Vec<String>,
    /// Chỉ còn để đọc tệp .bandich của bản 0.4 (thuật ngữ nằm thẳng trong dự án).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub terms: Vec<Term>,
}

/// Chuẩn hóa và kiểm tra trước khi lưu: bỏ dòng trống, gộp thuật ngữ trùng (giữ dòng sau cùng).
pub fn normalize(guide: Guide) -> Result<Guide> {
    let instructions = guide.instructions.trim().to_string();
    if instructions.chars().count() > MAX_INSTRUCTIONS {
        return Err(AppError::Invalid(format!("Hướng dẫn dịch tối đa {MAX_INSTRUCTIONS} ký tự.")));
    }
    let mut terms: Vec<Term> = Vec::new();
    for term in guide.terms {
        let (en, vi) = (term.en.trim().to_string(), term.vi.trim().to_string());
        if en.is_empty() && vi.is_empty() {
            continue;
        }
        if en.is_empty() || vi.is_empty() {
            return Err(AppError::Invalid(format!("Thuật ngữ \"{}{}\" thiếu một trong hai cột.", en, vi)));
        }
        if en.chars().count() > MAX_TERM_CHARS || vi.chars().count() > MAX_TERM_CHARS {
            return Err(AppError::Invalid(format!("Mỗi thuật ngữ tối đa {MAX_TERM_CHARS} ký tự.")));
        }
        terms.retain(|t| t.en.to_lowercase() != en.to_lowercase());
        terms.push(Term { en, vi });
    }
    if terms.len() > MAX_TERMS {
        return Err(AppError::Invalid(format!("Bảng thuật ngữ tối đa {MAX_TERMS} mục.")));
    }
    Ok(Guide { instructions, glossaries: guide.glossaries, terms })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_trims_skips_blank_and_dedupes() {
        let guide = Guide {
            instructions: "  Văn phong hành chính.  ".into(),
            glossaries: vec!["g1".into()],
            terms: vec![
                Term { en: "seal".into(), vi: "gioăng".into() },
                Term { en: "Air filter".into(), vi: "bộ lọc gió".into() },
                Term { en: " ".into(), vi: "".into() },
                Term { en: "SEAL".into(), vi: "gioăng cao su".into() },
            ],
        };
        let g = normalize(guide).unwrap();
        assert_eq!(g.instructions, "Văn phong hành chính.");
        assert_eq!(g.glossaries, vec!["g1".to_string()]);
        assert_eq!(g.terms, vec![Term { en: "Air filter".into(), vi: "bộ lọc gió".into() }, Term { en: "SEAL".into(), vi: "gioăng cao su".into() }]);
        assert!(normalize(Guide { terms: vec![Term { en: "x".into(), vi: "".into() }], ..Default::default() }).is_err());
    }
}
