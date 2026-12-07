//! Cảnh báo số liệu và ước lượng token.

use std::collections::HashMap;
use std::sync::LazyLock;

static ANCHOR: LazyLock<fancy_regex::Regex> = LazyLock::new(|| {
    fancy_regex::Regex::new(
        r"https?://[^\s<>]+|\{\{?[\w.-]+\}?\}|\b[A-Z]{1,8}-\d+[\w-]*\b|(?<!\w)[−-]?\d+(?:[.,:/]\d+)*(?!\w)",
    )
    .unwrap()
});

/// Ước lượng số token (thiên về dư) cho văn bản Anh/Việt.
pub fn token_weight(text: &str) -> usize {
    text.len().div_ceil(2)
}

fn anchors(text: &str) -> HashMap<String, usize> {
    let mut counts = HashMap::new();
    for found in ANCHOR.find_iter(text).flatten() {
        let raw = found.as_str().trim_end_matches(['.', ',', ';', '!', '?']);
        let first = raw.chars().next().unwrap_or(' ');
        let value = if first.is_ascii_digit() || first == '−' || first == '-' {
            raw.replace('−', "-").replace(',', ".")
        } else {
            raw.to_string()
        };
        *counts.entry(value).or_insert(0) += 1;
    }
    counts
}

/// Cảnh báo khi số liệu, mã, biến giữ chỗ hoặc URL bị thêm, thiếu hay đổi.
pub fn anchor_warning(source: &str, target: &str) -> String {
    if anchors(source) != anchors(target) {
        "Đối chiếu số liệu, mã, biến giữ chỗ hoặc đường dẫn bị thêm, thiếu hay thay đổi.".into()
    } else {
        String::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anchor_warnings_match_python_behaviour() {
        assert!(!anchor_warning("Keep for 30 days.", "Giữ 30 ngày, phí 500 USD.").is_empty());
        assert!(!anchor_warning("Keep for 30 days.", "Giữ 31 ngày.").is_empty());
        assert!(anchor_warning("Limit 1.25 bar.", "Giới hạn 1,25 bar.").is_empty());
        assert!(anchor_warning("Code RF-017 at https://a.b/c.", "Mã RF-017 tại https://a.b/c.").is_empty());
        assert!(!anchor_warning("Use {{name}}.", "Dùng {{ten}}.").is_empty());
    }
}
