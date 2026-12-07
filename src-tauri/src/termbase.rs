//! Kho thuật ngữ: bộ thuật ngữ, trạng thái từng mục và bộ dò thuật ngữ cho từng lô dịch.
//!
//! Thuật ngữ lưu theo cặp Anh → Việt nên dùng được cho cả hai chiều dịch. Bộ dò dùng
//! Aho-Corasick: quét mỗi đoạn một lượt, không chậm đi khi bộ có hàng chục nghìn mục.

use std::collections::HashSet;

use aho_corasick::{AhoCorasick, AhoCorasickBuilder, MatchKind};
use serde::{Deserialize, Serialize};

use crate::error::{AppError, Result};

pub const MAX_TERM_CHARS: usize = 200;
pub const MAX_NAME_CHARS: usize = 80;

/// Bắt buộc dùng; cảnh báo khi bản dịch không dùng.
pub const PREFERRED: &str = "preferred";
/// Gửi cho mô hình tham khảo; không cảnh báo (từ phổ biến, nhiều nghĩa).
pub const REFERENCE: &str = "reference";
/// Giữ nguyên chữ gốc (tên riêng, nhãn hiệu); cảnh báo khi bản dịch không còn chữ gốc.
pub const KEEP: &str = "keep";
/// Cách dịch không được dùng (cột đích); cảnh báo khi bản dịch có cách dịch này.
pub const FORBIDDEN: &str = "forbidden";
pub const STATUSES: [&str; 4] = [PREFERRED, REFERENCE, KEEP, FORBIDDEN];

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Glossary {
    pub id: String,
    pub name: String,
    /// Nhãn nhóm để xếp gọn danh sách bộ, ví dụ "Sách", "Kỹ thuật".
    pub group: String,
    pub updated: String,
    /// Số mục (chỉ đọc).
    pub count: i64,
    /// Số mục cần xem lại sau khi nhập (chỉ đọc).
    pub review: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Term {
    pub id: i64,
    pub glossary_id: String,
    /// Tiếng Anh.
    pub source: String,
    /// Tiếng Việt.
    pub target: String,
    /// Dạng khác của thuật ngữ gốc: viết tắt, cách viết khác.
    pub variants: Vec<String>,
    pub status: String,
    pub case_sensitive: bool,
    pub note: String,
    /// Cần người dùng xem lại (app tự tách khi nhập, hoặc số vế không khớp).
    pub review: bool,
    pub updated: String,
}

impl Term {
    /// Chuẩn hóa và kiểm tra trước khi lưu.
    pub fn normalized(mut self) -> Result<Term> {
        self.source = clean(&self.source);
        self.target = clean(&self.target);
        self.note = self.note.trim().to_string();
        let mut seen = HashSet::new();
        self.variants = self
            .variants
            .iter()
            .map(|v| clean(v))
            .filter(|v| !v.is_empty() && v.to_lowercase() != self.source.to_lowercase() && seen.insert(v.to_lowercase()))
            .collect();
        if self.status.is_empty() {
            self.status = PREFERRED.into();
        }
        if !STATUSES.contains(&self.status.as_str()) {
            return Err(AppError::Invalid(format!("Trạng thái thuật ngữ không hợp lệ: {}", self.status)));
        }
        if self.status == KEEP && self.target.is_empty() {
            self.target = self.source.clone();
        }
        if self.source.is_empty() || self.target.is_empty() {
            return Err(AppError::Invalid(format!("Thuật ngữ \"{}{}\" thiếu một trong hai vế.", self.source, self.target)));
        }
        if self.source.chars().count() > MAX_TERM_CHARS || self.target.chars().count() > MAX_TERM_CHARS {
            return Err(AppError::Invalid(format!("Mỗi thuật ngữ tối đa {MAX_TERM_CHARS} ký tự.")));
        }
        Ok(self)
    }
}

/// Bỏ khoảng trắng thừa, chuẩn hóa Unicode về dạng dựng sẵn (NFC) cho chữ Việt gõ bằng bộ gõ khác nhau.
pub fn clean(value: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    value.nfc().collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn glossary_name(value: &str) -> Result<String> {
    let name = clean(value);
    if name.is_empty() || name.chars().count() > MAX_NAME_CHARS {
        return Err(AppError::Invalid(format!("Tên bộ thuật ngữ phải có từ 1 đến {MAX_NAME_CHARS} ký tự.")));
    }
    Ok(name)
}

// ---------- Bộ dò thuật ngữ ----------

/// Một mục theo chiều dịch của tài liệu: `from` xuất hiện trong bản gốc, `to` phải (hoặc không được) có trong bản dịch.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub from: String,
    pub to: String,
    pub status: String,
}

pub struct Matcher {
    entries: Vec<Entry>,
    /// Không phân biệt hoa thường: chạy trên văn bản đã viết thường.
    folded: Option<AhoCorasick>,
    folded_ids: Vec<usize>,
    /// Phân biệt hoa thường (viết tắt như "US", "DOF").
    exact: Option<AhoCorasick>,
    exact_ids: Vec<usize>,
    english_source: bool,
}

/// Dạng số nhiều/sở hữu thường gặp của từ cuối trong cụm tiếng Anh.
fn english_forms(term: &str) -> Vec<String> {
    let mut forms = vec![term.to_string()];
    let lower = term.to_lowercase();
    if lower.chars().last().is_some_and(|c| c.is_alphabetic()) {
        forms.push(format!("{term}s"));
        forms.push(format!("{term}'s"));
        forms.push(format!("{term}’s"));
        if lower.ends_with(['s', 'x', 'z']) || lower.ends_with("ch") || lower.ends_with("sh") {
            forms.push(format!("{term}es"));
        }
        if lower.ends_with('y') && !lower.ends_with("ay") && !lower.ends_with("ey") && !lower.ends_with("oy") {
            forms.push(format!("{}ies", &term[..term.len() - 1]));
        }
    }
    forms
}

fn boundary(text: &str, start: usize, end: usize) -> bool {
    let before = text[..start].chars().next_back();
    let after = text[end..].chars().next();
    let ok = |c: Option<char>| c.is_none_or(|c| !(c.is_alphanumeric() || c == '_'));
    ok(before) && ok(after)
}

impl Matcher {
    /// `source`: ngôn ngữ gốc của tài liệu ("en" hoặc "vi"). Thứ tự `terms` là thứ tự ưu tiên:
    /// thuật ngữ trùng ở bộ sau bị bỏ.
    pub fn new(terms: &[Term], source: &str) -> Matcher {
        let english_source = source != "vi";
        let mut entries = Vec::new();
        let (mut folded_patterns, mut folded_ids, mut exact_patterns, mut exact_ids) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let mut taken = HashSet::new();
        for term in terms {
            let (from, to, alternatives): (&str, &str, Vec<&str>) = if english_source {
                (&term.source, &term.target, term.variants.iter().map(String::as_str).collect())
            } else {
                // Dịch Việt → Anh: dò theo cột tiếng Việt; mục "giữ nguyên" thì dò chính chữ gốc.
                if term.status == FORBIDDEN {
                    continue;
                }
                let from = if term.status == KEEP { term.source.as_str() } else { term.target.as_str() };
                (from, &term.source, Vec::new())
            };
            if from.trim().is_empty() || !taken.insert((from.to_lowercase(), term.status == FORBIDDEN)) {
                continue;
            }
            let id = entries.len();
            entries.push(Entry { from: from.to_string(), to: to.to_string(), status: term.status.clone() });
            for written in std::iter::once(from).chain(alternatives) {
                let forms = if english_source { english_forms(written) } else { vec![written.to_string()] };
                for form in forms {
                    if term.case_sensitive {
                        exact_patterns.push(form);
                        exact_ids.push(id);
                    } else {
                        folded_patterns.push(form.to_lowercase());
                        folded_ids.push(id);
                    }
                }
            }
        }
        let build = |patterns: &[String]| -> Option<AhoCorasick> {
            (!patterns.is_empty())
                .then(|| AhoCorasickBuilder::new().match_kind(MatchKind::LeftmostLongest).build(patterns).ok())
                .flatten()
        };
        Matcher {
            folded: build(&folded_patterns),
            exact: build(&exact_patterns),
            entries,
            folded_ids,
            exact_ids,
            english_source,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Các mục xuất hiện trong `text` (theo thứ tự gặp, không lặp).
    pub fn find(&self, text: &str) -> Vec<usize> {
        let mut found = Vec::new();
        let mut seen = HashSet::new();
        let mut hits: Vec<(usize, usize)> = Vec::new();
        if let Some(ac) = &self.exact {
            for m in ac.find_iter(text) {
                if boundary(text, m.start(), m.end()) {
                    hits.push((m.start(), self.exact_ids[m.pattern().as_usize()]));
                }
            }
        }
        if let Some(ac) = &self.folded {
            let lower = text.to_lowercase();
            for m in ac.find_iter(&lower) {
                if boundary(&lower, m.start(), m.end()) {
                    hits.push((m.start(), self.folded_ids[m.pattern().as_usize()]));
                }
            }
        }
        hits.sort();
        for (_, id) in hits {
            if seen.insert(id) {
                found.push(id);
            }
        }
        found
    }

    /// Thuật ngữ cần gửi kèm một lô: những mục xuất hiện trong các đoạn sắp gửi (tối đa `limit`).
    pub fn relevant<'a>(&self, texts: impl IntoIterator<Item = &'a str>, limit: usize) -> Vec<Entry> {
        let joined = texts.into_iter().collect::<Vec<_>>().join("\n");
        self.find(&joined).into_iter().take(limit).map(|i| self.entries[i].clone()).collect()
    }

    /// Cảnh báo khi bản dịch không theo bộ thuật ngữ.
    pub fn warning(&self, source_text: &str, target_text: &str) -> String {
        let target_lower = target_text.to_lowercase();
        let contains = |needle: &str| -> bool {
            let needle = needle.to_lowercase();
            target_lower.match_indices(&needle).any(|(i, _)| boundary(&target_lower, i, i + needle.len()))
        };
        let mut missed = Vec::new();
        let mut avoided = Vec::new();
        for id in self.find(source_text) {
            let entry = &self.entries[id];
            match entry.status.as_str() {
                PREFERRED if !contains(&entry.to) => missed.push(format!("{} → {}", entry.from, entry.to)),
                KEEP if !contains(&entry.from) => missed.push(format!("{} → giữ nguyên", entry.from)),
                FORBIDDEN if contains(&entry.to) => avoided.push(format!("{} (không dịch là \"{}\")", entry.from, entry.to)),
                _ => {}
            }
        }
        let mut parts = Vec::new();
        if !missed.is_empty() {
            parts.push(format!("Chưa dùng đúng thuật ngữ: {}.", missed.into_iter().take(5).collect::<Vec<_>>().join(", ")));
        }
        if !avoided.is_empty() {
            parts.push(format!("Dùng cách dịch đã loại: {}.", avoided.into_iter().take(5).collect::<Vec<_>>().join(", ")));
        }
        parts.join(" ")
    }

    pub fn english_source(&self) -> bool {
        self.english_source
    }
}

/// Ghép nhiều cảnh báo thành một dòng.
pub fn combine(warnings: &[String]) -> String {
    warnings.iter().filter(|w| !w.is_empty()).cloned().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn term(source: &str, target: &str, status: &str) -> Term {
        Term { source: source.into(), target: target.into(), status: status.into(), ..Default::default() }
    }

    #[test]
    fn finds_longest_terms_with_plurals_and_boundaries() {
        let mut dof = term("Depth of field", "Độ sâu trường ảnh", PREFERRED);
        dof.variants = vec!["DOF".into()];
        let mut iso = term("ISO", "ISO", KEEP);
        iso.case_sensitive = true;
        let terms = vec![term("air filter", "bộ lọc gió", PREFERRED), term("air filter housing", "vỏ bộ lọc gió", PREFERRED), dof, iso, term("stop", "nấc sáng", REFERENCE)];
        let m = Matcher::new(&terms, "en");
        let names = |text: &str| m.find(text).into_iter().map(|i| m.entries[i].from.clone()).collect::<Vec<_>>();
        assert_eq!(names("Replace the Air Filter Housing and two air filters."), vec!["air filter housing", "air filter"]);
        assert_eq!(names("Great DOF at ISO 100; iso lower-case is not the acronym."), vec!["Depth of field", "ISO"]);
        assert_eq!(names("Unstoppable"), Vec::<String>::new());
        assert_eq!(names("the lens's stops"), vec!["stop"]);
    }

    #[test]
    fn warnings_follow_status() {
        let terms = vec![
            term("seal", "gioăng", PREFERRED),
            term("Nikon", "", KEEP).normalized().unwrap(),
            term("stop", "nấc sáng", REFERENCE),
            term("bokeh", "hiệu ứng mờ", FORBIDDEN),
        ];
        let m = Matcher::new(&terms, "en");
        assert_eq!(m.warning("Check the seals on the Nikon.", "Kiểm tra gioăng trên máy Nikon."), "");
        assert_eq!(
            m.warning("Check the seal on the Nikon, one stop, nice bokeh.", "Kiểm tra vòng đệm trên máy Ni-côn, hiệu ứng mờ đẹp."),
            "Chưa dùng đúng thuật ngữ: seal → gioăng, Nikon → giữ nguyên. Dùng cách dịch đã loại: bokeh (không dịch là \"hiệu ứng mờ\")."
        );
        // Chiều Việt → Anh dò theo cột tiếng Việt.
        let back = Matcher::new(&terms, "vi");
        assert_eq!(back.relevant(["Thay gioăng mới"], 10), vec![Entry { from: "gioăng".into(), to: "seal".into(), status: PREFERRED.into() }]);
    }

    #[test]
    fn earlier_glossaries_win_on_duplicates() {
        let m = Matcher::new(&[term("Gel", "Tấm lọc màu đèn", PREFERRED), term("gel", "Gel", PREFERRED)], "en");
        assert_eq!(m.relevant(["a blue gel"], 10)[0].to, "Tấm lọc màu đèn");
    }

    #[test]
    fn normalizes_vietnamese_and_variants() {
        let decomposed = "Đo sa\u{0301}ng"; // "Đo sáng" gõ kiểu tổ hợp
        let t = Term { source: " Metering ".into(), target: decomposed.into(), variants: vec!["metering".into(), " AE ".into()], ..Default::default() }
            .normalized()
            .unwrap();
        assert_eq!((t.target.as_str(), t.variants.clone(), t.status.as_str()), ("Đo sáng", vec!["AE".to_string()], PREFERRED));
        assert!(Term { source: "x".into(), ..Default::default() }.normalized().is_err());
    }
}
