//! Đậm/nghiêng giữa câu.
//!
//! - Gửi đi dịch: đoạn đậm/nghiêng của văn bản gốc được bọc bằng thẻ `<b>…</b>`, `<i>…</i>`.
//! - Nhận về: thẻ trong bản dịch được kiểm tra (đủ cặp, đúng số lượng như bản gốc) rồi đổi sang
//!   cú pháp quen thuộc `**đậm**`, `*nghiêng*` — người dùng sửa được ngay trong ô bản dịch.
//! - Xuất: `runs` tách văn bản thành các đoạn kèm kiểu chữ.

use crate::model::Mark;
use crate::segment::slice_utf16;

/// Văn bản [start, end) (UTF-16) của bản gốc, bọc thẻ cho các đoạn đậm/nghiêng nằm trong khoảng đó.
pub fn tagged(source: &str, start: u32, end: u32, marks: &[Mark]) -> String {
    let inside: Vec<&Mark> = marks.iter().filter(|m| m.start >= start && m.end <= end && m.start < m.end).collect();
    if inside.is_empty() {
        return slice_utf16(source, start, end);
    }
    let mut output = String::new();
    let mut cursor = start;
    for mark in inside {
        if mark.start < cursor {
            continue;
        }
        output.push_str(&slice_utf16(source, cursor, mark.start));
        let text = slice_utf16(source, mark.start, mark.end);
        let (open, close) = match (mark.bold, mark.italic) {
            (true, true) => ("<b><i>", "</i></b>"),
            (true, false) => ("<b>", "</b>"),
            (false, true) => ("<i>", "</i>"),
            (false, false) => ("", ""),
        };
        output.push_str(open);
        output.push_str(&text);
        output.push_str(close);
        cursor = mark.end;
    }
    output.push_str(&slice_utf16(source, cursor, end));
    output
}

#[derive(Debug, PartialEq)]
enum Piece<'a> {
    Text(&'a str),
    Open(char),
    Close(char),
}

fn pieces(text: &str) -> Vec<Piece<'_>> {
    let mut output = Vec::new();
    let mut rest = text;
    while let Some(index) = rest.find('<') {
        let tag = ["<b>", "</b>", "<i>", "</i>", "<B>", "</B>", "<I>", "</I>"].iter().find(|t| rest[index..].starts_with(**t));
        match tag {
            Some(tag) => {
                if index > 0 {
                    output.push(Piece::Text(&rest[..index]));
                }
                let kind = tag.chars().rev().nth(1).unwrap().to_ascii_lowercase();
                output.push(if tag.starts_with("</") { Piece::Close(kind) } else { Piece::Open(kind) });
                rest = &rest[index + tag.len()..];
            }
            None => {
                output.push(Piece::Text(&rest[..=index]));
                rest = &rest[index + 1..];
            }
        }
    }
    if !rest.is_empty() {
        output.push(Piece::Text(rest));
    }
    output
}

fn count_tags(text: &str) -> (usize, usize) {
    pieces(text).iter().fold((0, 0), |(b, i), p| match p {
        Piece::Open('b') => (b + 1, i),
        Piece::Open('i') => (b, i + 1),
        _ => (b, i),
    })
}

/// Bỏ hết thẻ.
pub fn strip_tags(text: &str) -> String {
    pieces(text).into_iter().filter_map(|p| if let Piece::Text(t) = p { Some(t) } else { None }).collect()
}

/// Đổi bản dịch có thẻ sang `**`/`*`. Trả về (văn bản, mất định dạng?).
/// Mất định dạng khi bản gốc có thẻ mà bản dịch thiếu/thừa/lồng sai: khi đó bỏ hết thẻ.
pub fn untag(source_tagged: &str, output: &str) -> (String, bool) {
    let expected = count_tags(source_tagged);
    let parts = pieces(output);
    let mut stack: Vec<char> = Vec::new();
    let mut valid = true;
    let mut runs: Vec<(String, bool, bool)> = Vec::new();
    for part in &parts {
        match part {
            Piece::Open(kind) => {
                if stack.contains(kind) {
                    valid = false;
                }
                stack.push(*kind);
            }
            Piece::Close(kind) => {
                if stack.pop() != Some(*kind) {
                    valid = false;
                }
            }
            Piece::Text(text) => runs.push((text.to_string(), stack.contains(&'b'), stack.contains(&'i'))),
        }
    }
    valid &= stack.is_empty() && count_tags(output) == expected;
    if expected == (0, 0) || !valid {
        return (strip_tags(output).trim().to_string(), expected != (0, 0));
    }
    (render(&runs).trim().to_string(), false)
}

/// Ghép các đoạn kèm kiểu thành văn bản dùng `**`/`*`; dấu cách ở mép được đưa ra ngoài dấu.
fn render(runs: &[(String, bool, bool)]) -> String {
    let mut merged: Vec<(String, bool, bool)> = Vec::new();
    for (text, bold, italic) in runs {
        match merged.last_mut() {
            Some(last) if last.1 == *bold && last.2 == *italic => last.0.push_str(text),
            _ => merged.push((text.clone(), *bold, *italic)),
        }
    }
    let mut output = String::new();
    for (text, bold, italic) in merged {
        let marker = match (bold, italic) {
            (true, true) => "***",
            (true, false) => "**",
            (false, true) => "*",
            (false, false) => "",
        };
        let core = text.trim();
        if marker.is_empty() || core.is_empty() {
            output.push_str(&text);
            continue;
        }
        let lead = &text[..text.len() - text.trim_start().len()];
        let trail = &text[text.trim_end().len()..];
        output.push_str(lead);
        output.push_str(marker);
        output.push_str(core);
        output.push_str(marker);
        output.push_str(trail);
    }
    output
}

/// Tách văn bản dùng `**đậm**`, `*nghiêng*`, `***cả hai***` thành các đoạn (chữ, đậm, nghiêng).
/// Dấu `*` không thành cặp hợp lệ được giữ nguyên là chữ.
pub fn runs(text: &str) -> Vec<(String, bool, bool)> {
    let chars: Vec<char> = text.chars().collect();
    let mut output = Vec::new();
    parse(&chars, false, false, &mut output);
    let mut merged: Vec<(String, bool, bool)> = Vec::new();
    for (text, bold, italic) in output {
        match merged.last_mut() {
            Some(last) if last.1 == bold && last.2 == italic => last.0.push_str(&text),
            _ if text.is_empty() => {}
            _ => merged.push((text, bold, italic)),
        }
    }
    merged
}

/// Văn bản không còn dấu định dạng (để so thuật ngữ, số liệu).
pub fn plain(text: &str) -> String {
    runs(text).into_iter().map(|r| r.0).collect()
}

fn closing(chars: &[char], from: usize, size: usize) -> Option<usize> {
    let mut i = from;
    while i + size <= chars.len() {
        let is_delim = chars[i..i + size].iter().all(|c| *c == '*');
        let before = chars[i - 1];
        if is_delim && !before.is_whitespace() {
            let after_star = chars.get(i + size) == Some(&'*');
            let before_star = before == '*';
            let ok = match size {
                1 => !after_star && !before_star,
                // "**" đóng được ngay sau "*" đóng của nghiêng lồng bên trong ("…*b***").
                _ => !after_star,
            };
            if ok {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

fn parse(chars: &[char], bold: bool, italic: bool, output: &mut Vec<(String, bool, bool)>) {
    let mut text = String::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '*' {
            let mut matched = false;
            for size in [3, 2, 1] {
                let open_ok = i + size < chars.len()
                    && chars[i..i + size].iter().all(|c| *c == '*')
                    && !chars[i + size].is_whitespace()
                    && chars[i + size] != '*';
                if !open_ok {
                    continue;
                }
                if let Some(end) = closing(chars, i + size + 1, size) {
                    if !text.is_empty() {
                        output.push((std::mem::take(&mut text), bold, italic));
                    }
                    let (b, it) = match size {
                        3 => (true, true),
                        2 => (true, italic),
                        _ => (bold, true),
                    };
                    parse(&chars[i + size..end], bold || b, it, output);
                    i = end + size;
                    matched = true;
                    break;
                }
            }
            if matched {
                continue;
            }
        }
        text.push(chars[i]);
        i += 1;
    }
    if !text.is_empty() {
        output.push((text, bold, italic));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::segment::utf16_len;

    fn mark(source: &str, word: &str, bold: bool, italic: bool) -> Mark {
        let at = source.find(word).unwrap();
        let start = utf16_len(&source[..at]);
        Mark { start, end: start + utf16_len(word), bold, italic }
    }

    #[test]
    fn tags_only_marks_inside_the_sentence() {
        let source = "Hear people, objects and eerie wind. Next one.";
        let marks = vec![mark(source, "people, objects", true, false), mark(source, "eerie wind", false, true), mark(source, "Next", true, true)];
        assert_eq!(tagged(source, 0, 36, &marks), "Hear <b>people, objects</b> and <i>eerie wind</i>.");
        assert_eq!(tagged(source, 37, utf16_len(source), &marks), "<b><i>Next</i></b> one.");
    }

    #[test]
    fn untag_converts_valid_tags_and_rejects_broken_ones() {
        let source = "sounds of <b>people</b> and <i>eerie wind</i>";
        assert_eq!(untag(source, "âm thanh của <b>con người</b> và <i>gió rợn người</i>"), ("âm thanh của **con người** và *gió rợn người*".into(), false));
        // Dấu cách trong thẻ được đưa ra ngoài.
        assert_eq!(untag(source, "âm thanh của<b> con người </b>và <i>gió</i>").0, "âm thanh của **con người** và *gió*");
        // Thiếu thẻ, lồng sai: bỏ thẻ và báo mất định dạng.
        assert_eq!(untag(source, "âm thanh của <b>con người</b> và gió"), ("âm thanh của con người và gió".into(), true));
        assert_eq!(untag(source, "<b>a <i>b</b> c</i>"), ("a b c".into(), true));
        // Bản gốc không có thẻ: thẻ thừa bị bỏ, không coi là lỗi.
        assert_eq!(untag("plain", "<b>đậm</b> thường"), ("đậm thường".into(), false));
        assert_eq!(untag("<b><i>Next</i></b> one.", "<b><i>Tiếp</i></b> nhé."), ("***Tiếp*** nhé.".into(), false));
        assert_eq!(untag("a < b", "a < b nhé"), ("a < b nhé".into(), false));
    }

    #[test]
    fn runs_parse_markers_and_keep_stray_asterisks() {
        let r = |t: &str| runs(t).into_iter().map(|(s, b, i)| format!("{}{}{s}", if b { "B" } else { "" }, if i { "I" } else { "" })).collect::<Vec<_>>();
        assert_eq!(r("a **đậm** và *nghiêng*."), vec!["a ", "Bđậm", " và ", "Inghiêng", "."]);
        assert_eq!(r("**a *b* c**"), vec!["Ba ", "BIb", "B c"]);
        assert_eq!(r("**a *b***"), vec!["Ba ", "BIb"]);
        assert_eq!(r("***cả hai*** xong"), vec!["BIcả hai", " xong"]);
        assert_eq!(r("5 * 3 = 15, a*b"), vec!["5 * 3 = 15, a*b"]);
        assert_eq!(r("** không đậm **"), vec!["** không đậm **"]);
        assert_eq!(plain("x **y** *z*"), "x y z");
    }
}
