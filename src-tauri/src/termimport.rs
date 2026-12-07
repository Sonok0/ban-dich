//! Nhập bảng thuật ngữ từ tệp .md, .txt, .csv, .tsv, .xlsx.
//!
//! Đọc thành các dòng (gốc, đích, ghi chú), rồi tách thông minh:
//! - "AF-S / One-Shot AF" → nhiều cách viết của cùng một thuật ngữ khi bản dịch chỉ có một vế;
//! - "Foreground / Midground / Background" ↔ "Tiền cảnh / Trung cảnh / Hậu cảnh" → từng cặp;
//! - vế rút gọn: "First / Rear curtain sync" → "First curtain sync", "Rear curtain sync";
//!   "Ánh sáng môi trường / sẵn có" → "Ánh sáng môi trường", "Ánh sáng sẵn có" (đánh dấu cần xem lại);
//! - viết tắt "Depth of field (DOF)", "White balance, WB" → mục riêng, phân biệt hoa thường, chỉ tham khảo;
//! - từ đơn phổ biến (time, stop, subject…) → chỉ tham khảo để tránh cảnh báo sai.

use std::collections::HashMap;
use std::path::Path;

use serde::Serialize;

use crate::error::{AppError, Result};
use crate::termbase::{clean, Term, PREFERRED, REFERENCE};

pub const MAX_IMPORT_BYTES: u64 = 20 * 1024 * 1024;
pub const MAX_IMPORT_ROWS: usize = 100_000;

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ImportProblem {
    pub line: usize,
    pub text: String,
    pub reason: String,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ImportPreview {
    /// Định dạng nhận ra: "md", "txt", "csv", "tsv", "xlsx".
    pub format: String,
    /// Dấu tách cột đoán được (với .txt).
    pub delimiter: String,
    /// Số dòng dữ liệu đọc được trong tệp.
    pub lines: usize,
    pub terms: Vec<Term>,
    pub problems: Vec<ImportProblem>,
    /// Số thuật ngữ trùng trong chính tệp (giữ dòng sau).
    pub duplicates: usize,
    /// Số mục sinh ra từ việc tách dòng nhiều vế.
    pub split: usize,
    pub review: usize,
    /// Số mục từ đơn phổ biến được đặt "tham khảo".
    pub common: usize,
}

/// Từ tiếng Anh thông dụng, nhiều nghĩa: khi đứng một mình làm thuật ngữ thì chỉ để tham khảo.
const COMMON: &[&str] = &[
    "a", "about", "above", "act", "action", "add", "after", "again", "against", "age", "air", "all", "angle", "answer", "area",
    "arm", "art", "back", "background", "bad", "balance", "band", "bank", "bar", "base", "basic", "beat", "bit", "black",
    "block", "blue", "board", "body", "border", "bottom", "box", "break", "bright", "bring", "burn", "burst", "call", "can",
    "card", "care", "carry", "case", "catch", "cell", "center", "chain", "change", "channel", "charge", "check", "circle",
    "clear", "close", "color", "colour", "come", "common", "contrast", "control", "copy", "core", "cover", "crop", "cross",
    "cut", "dark", "deal", "deep", "degree", "depth", "design", "detail", "develop", "direct", "distance", "dodge", "door",
    "down", "draw", "drive", "drop", "edge", "effect", "end", "even", "event", "eye", "face", "fact", "fall", "fast", "feel",
    "field", "figure", "file", "fill", "film", "find", "fine", "fire", "first", "fit", "fix", "flag", "flat", "floor", "focus",
    "follow", "force", "form", "frame", "free", "front", "full", "gain", "game", "gate", "general", "give", "glass", "go",
    "good", "grade", "grain", "green", "ground", "group", "grow", "guide", "hand", "hard", "head", "heal", "hear", "heat",
    "high", "hold", "home", "hood", "hot", "hour", "image", "increase", "index", "key", "kind", "land", "large", "last",
    "lead", "level", "levels", "life", "lift", "light", "line", "lines", "link", "list", "load", "local", "lock", "long",
    "look", "loop", "low", "main", "make", "manual", "map", "mark", "mask", "master", "match", "matter", "measure", "meter",
    "middle", "mind", "mirror", "miss", "mode", "model", "motion", "mount", "move", "name", "natural", "near", "negative",
    "net", "new", "night", "noise", "normal", "note", "number", "object", "off", "offset", "on", "open", "order", "out",
    "output", "over", "pace", "pack", "page", "paint", "pan", "panel", "part", "pass", "path", "peak", "pick", "piece",
    "pitch", "place", "plain", "plan", "plate", "play", "point", "pole", "port", "position", "positive", "post", "power",
    "press", "prime", "print", "process", "program", "proof", "pull", "push", "range", "rate", "ratio", "raw", "reach",
    "read", "rear", "record", "red", "release", "rest", "result", "return", "rich", "right", "ring", "rise", "room", "root",
    "round", "rule", "run", "safe", "scale", "scene", "screen", "seal", "second", "see", "set", "setting", "shade", "shadow",
    "shape", "share", "sharp", "shift", "shoot", "short", "shot", "show", "side", "sign", "signal", "simple", "size", "slide",
    "slow", "small", "snap", "soft", "sort", "sound", "source", "space", "speed", "split", "spot", "square", "stack",
    "stage", "stand", "standard", "star", "start", "state", "step", "stock", "stop", "store", "story", "strip", "strong",
    "style", "subject", "system", "table", "take", "tap", "target", "test", "texture", "thin", "time", "tint", "tone",
    "top", "touch", "track", "trail", "train", "trigger", "true", "turn", "type", "under", "unit", "up", "use", "value",
    "view", "wall", "warm", "watch", "water", "wave", "way", "weight", "white", "whites", "blacks", "wide", "window", "word",
    "work", "zone", "zoom",
];

fn is_common(term: &str) -> bool {
    !term.contains(' ') && COMMON.contains(&term.to_lowercase().as_str())
}

fn words(text: &str) -> Vec<&str> {
    text.split_whitespace().collect()
}

fn starts_lowercase(text: &str) -> bool {
    text.chars().next().is_some_and(|c| c.is_lowercase())
}

/// Tách các vế "a / b / c" (dấu gạch chéo có khoảng trắng hai bên, để không cắt "f/2.8", "1/400").
fn split_parts(text: &str) -> Vec<String> {
    text.split(" / ").map(clean).filter(|p| !p.is_empty()).collect()
}

/// Tách viết tắt ở cuối vế: "Depth of field (DOF)" → ("Depth of field", ["DOF"]);
/// "White balance, WB" → ("White balance", ["WB"]); "Aperture priority (A, Av)" → (…, ["A", "Av"]).
fn abbreviations(part: &str) -> (String, Vec<String>) {
    let part = part.trim();
    if let (Some(open), true) = (part.rfind('('), part.ends_with(')')) {
        let inner = &part[open + 1..part.len() - 1];
        let items: Vec<String> = inner.split(',').map(clean).filter(|s| !s.is_empty()).collect();
        let main = clean(&part[..open]);
        if !main.is_empty() && items.iter().all(|s| s.split_whitespace().count() <= 2 && s.chars().count() <= 12) {
            return (main, items);
        }
    }
    if let Some((main, tail)) = part.rsplit_once(", ") {
        let tail = tail.trim();
        let looks_short = tail.chars().count() <= 8
            && !tail.contains(' ')
            && tail.chars().any(|c| c.is_uppercase())
            && tail.chars().next().is_some_and(|c| c.is_alphabetic());
        if looks_short && !main.trim().is_empty() {
            return (clean(main), vec![tail.to_string()]);
        }
    }
    (clean(part), Vec::new())
}

/// Vế tiếng Anh rút gọn: "First / Rear curtain sync" → thêm đuôi chung của vế cuối cho các vế một từ.
fn expand_english(parts: &mut [String]) -> bool {
    let Some(last) = parts.last().cloned() else { return false };
    let last_words = words(&last);
    if parts.len() < 2 || last_words.len() < 2 {
        return false;
    }
    let tail = last_words[1..].join(" ");
    let tail_lower = tail.to_lowercase();
    let count = parts.len() - 1;
    let head = &mut parts[..count];
    if !head.iter().all(|p| words(p).len() == 1 && !tail_lower.split(' ').any(|w| w == p.to_lowercase())) {
        return false;
    }
    for part in head.iter_mut() {
        *part = format!("{part} {tail}");
    }
    true
}

/// Vế tiếng Việt rút gọn: "Ánh sáng môi trường / sẵn có" → vế sau mượn phần đầu của vế đầu.
/// Luôn giữ ít nhất từ đầu tiên của vế đầu ("Vùng sáng / trung gian" → "Vùng trung gian");
/// vế đã tự đủ ("Giờ vàng / giờ xanh") thì để nguyên.
fn is_elliptical_vi(parts: &[String]) -> bool {
    parts.iter().skip(1).any(|p| starts_lowercase(p))
}

fn expand_vietnamese(parts: &mut [String]) -> bool {
    if parts.len() < 2 {
        return false;
    }
    let first: Vec<String> = words(&parts[0]).into_iter().map(String::from).collect();
    let mut changed = false;
    for part in parts.iter_mut().skip(1) {
        if !starts_lowercase(part) || first.len() < 2 {
            continue;
        }
        let own = words(part);
        if own.first().map(|w| w.to_lowercase()) == first.first().map(|w| w.to_lowercase()) {
            continue;
        }
        let replace = own.len().min(first.len() - 1);
        *part = format!("{} {}", first[..first.len() - replace].join(" "), part);
        changed = true;
    }
    changed
}

/// Một dòng của tệp → các thuật ngữ.
fn expand(line: usize, en: &str, vi: &str, note: &str) -> (Vec<Term>, usize, usize) {
    let original = format!("{en} | {vi}");
    let mut en_parts = split_parts(en);
    let mut vi_parts = split_parts(vi);
    let mut abbrs: Vec<(usize, Vec<String>)> = Vec::new();
    for (i, part) in en_parts.iter_mut().enumerate() {
        let (main, found) = abbreviations(part);
        *part = main;
        if !found.is_empty() {
            abbrs.push((i, found));
        }
    }
    let mut review_reason = String::new();
    let mut terms: Vec<Term> = Vec::new();
    let base = |source: &str, target: &str| Term {
        source: source.to_string(),
        target: target.to_string(),
        status: PREFERRED.into(),
        note: note.to_string(),
        ..Default::default()
    };
    let multi = en_parts.len() > 1 || vi_parts.len() > 1;
    if en_parts.len() == vi_parts.len() {
        // Vế tiếng Anh chỉ được coi là rút gọn khi vế tiếng Việt cũng rút gọn ("Hard / Soft light" ↔
        // "Ánh sáng cứng / mềm"); "AF-ON / Back-button focus" ↔ hai vế tiếng Việt đầy đủ thì giữ nguyên.
        let vi_short = is_elliptical_vi(&vi_parts);
        let en_short = vi_short && expand_english(&mut en_parts);
        expand_vietnamese(&mut vi_parts);
        if en_short || vi_short {
            review_reason = "App tự tách vế rút gọn, hãy kiểm tra".into();
        }
        for (s, t) in en_parts.iter().zip(&vi_parts) {
            terms.push(base(s, t));
        }
    } else if vi_parts.len() == 1 {
        // Nhiều cách viết tiếng Anh, một bản dịch.
        let mut term = base(&en_parts[0], &vi_parts[0]);
        // Cách viết khác là từ phổ biến ("Bulb / Time") sẽ khớp nhầm khắp nơi: bỏ và nhờ người dùng xem lại.
        let (common_variants, variants): (Vec<String>, Vec<String>) = en_parts[1..].iter().cloned().partition(|v| is_common(v));
        term.variants = variants;
        if !common_variants.is_empty() {
            review_reason = format!("Đã bỏ cách viết phổ biến dễ khớp nhầm: {}", common_variants.join(", "));
        }
        terms.push(term);
    } else {
        let mut term = base(&en_parts[0], &clean(vi));
        term.variants = en_parts[1..].to_vec();
        review_reason = format!("Số vế không khớp ({} vế tiếng Anh, {} vế tiếng Việt)", en_parts.len(), vi_parts.len());
        terms.push(term);
    }
    // Viết tắt: mục riêng, phân biệt hoa thường, chỉ tham khảo (bản dịch thường giữ nguyên viết tắt).
    let mut extra = Vec::new();
    for (index, found) in abbrs {
        let owner = terms.get(index).or(terms.first()).cloned().unwrap_or_default();
        for abbr in found {
            if abbr.chars().count() < 2 {
                continue;
            }
            let mut term = base(&abbr, &owner.target);
            term.status = REFERENCE.into();
            term.case_sensitive = abbr.chars().any(|c| c.is_uppercase());
            term.note = format!("Viết tắt của {}", owner.source);
            extra.push(term);
        }
    }
    terms.extend(extra);
    let mut common = 0;
    let generated = terms.len();
    for term in terms.iter_mut() {
        if term.status == PREFERRED && is_common(&term.source) {
            term.status = REFERENCE.into();
            common += 1;
        }
        if !review_reason.is_empty() {
            term.review = true;
            term.note = combine_note(&term.note, &format!("{review_reason}. Dòng {line}: {original}"));
        } else if multi && generated > 1 && term.note.is_empty() {
            term.note = format!("Tách từ dòng {line}: {original}");
        }
    }
    let split = if generated > 1 { generated } else { 0 };
    (terms, split, common)
}

fn combine_note(a: &str, b: &str) -> String {
    if a.is_empty() {
        b.to_string()
    } else {
        format!("{a} · {b}")
    }
}

/// Dòng tiêu đề cột ("Tiếng Anh | Tiếng Việt", "English, Vietnamese", "source, target"…).
fn is_header(cells: &[String]) -> bool {
    let first = cells.first().map(|c| c.to_lowercase()).unwrap_or_default();
    let second = cells.get(1).map(|c| c.to_lowercase()).unwrap_or_default();
    let en = ["tiếng anh", "english", "source", "en", "thuật ngữ", "term", "gốc", "anh"];
    let vi = ["tiếng việt", "vietnamese", "target", "vi", "nghĩa", "dịch", "bản dịch", "translation", "việt"];
    en.contains(&first.as_str()) && vi.contains(&second.as_str())
}

/// Bảng ô → bản xem trước.
fn build(format: &str, delimiter: &str, rows: Vec<(usize, Vec<String>)>) -> ImportPreview {
    let mut preview = ImportPreview { format: format.into(), delimiter: delimiter.into(), ..Default::default() };
    let mut order: Vec<Term> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    for (position, (line, cells)) in rows.into_iter().enumerate() {
        let cells: Vec<String> = cells.into_iter().map(|c| clean(&c)).collect();
        if cells.iter().all(|c| c.is_empty()) || (position == 0 && is_header(&cells)) {
            continue;
        }
        preview.lines += 1;
        let (en, vi) = (cells.first().cloned().unwrap_or_default(), cells.get(1).cloned().unwrap_or_default());
        let note = cells.get(2).cloned().unwrap_or_default();
        if en.is_empty() || vi.is_empty() {
            preview.problems.push(ImportProblem { line, text: cells.join(" | "), reason: "Thiếu một trong hai cột".into() });
            continue;
        }
        if en.chars().count() > 400 || vi.chars().count() > 400 {
            preview.problems.push(ImportProblem { line, text: cells.join(" | ").chars().take(120).collect(), reason: "Dòng quá dài".into() });
            continue;
        }
        let (terms, split, common) = expand(line, &en, &vi, &note);
        preview.split += split;
        preview.common += common;
        for term in terms {
            match term.clone().normalized() {
                Ok(term) => {
                    let key = format!("{}\u{1}{}", term.source.to_lowercase(), term.case_sensitive);
                    if let Some(&at) = index.get(&key) {
                        preview.duplicates += 1;
                        order[at] = term;
                    } else {
                        index.insert(key, order.len());
                        order.push(term);
                    }
                }
                Err(e) => preview.problems.push(ImportProblem { line, text: format!("{en} | {vi}"), reason: e.to_string() }),
            }
        }
        if order.len() > MAX_IMPORT_ROWS {
            preview.problems.push(ImportProblem { line, text: String::new(), reason: format!("Tệp vượt quá {MAX_IMPORT_ROWS} thuật ngữ; phần sau bị bỏ") });
            break;
        }
    }
    preview.review = order.iter().filter(|t| t.review).count();
    preview.terms = order;
    preview
}

/// Ô của một dòng bảng Markdown "| a | b |".
fn markdown_cells(line: &str) -> Vec<String> {
    let inner = line.trim().trim_start_matches('|').trim_end_matches('|');
    inner.split('|').map(|c| c.trim().replace("\\|", "|")).collect()
}

fn parse_markdown(text: &str) -> ImportPreview {
    let mut rows = Vec::new();
    let mut section = String::new();
    for (i, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(title) = line.strip_prefix("## ").or_else(|| line.strip_prefix("### ")) {
            section = title.trim().to_string();
            continue;
        }
        if line.starts_with('|') {
            let cells = markdown_cells(line);
            if cells.iter().all(|c| c.chars().all(|ch| matches!(ch, '-' | ':' | ' ')) && !c.is_empty()) {
                continue; // dòng kẻ |---|---|
            }
            rows.push((i + 1, with_section(cells, &section)));
        } else if let Some(item) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
            if let Some((en, vi)) = item.split_once(": ").or_else(|| item.split_once(" = ")).or_else(|| item.split_once(" → ")).or_else(|| item.split_once(" — ")) {
                rows.push((i + 1, with_section(vec![en.trim().to_string(), vi.trim().to_string()], &section)));
            }
        }
    }
    build("md", "|", rows)
}

fn with_section(mut cells: Vec<String>, section: &str) -> Vec<String> {
    if !section.is_empty() && cells.len() == 2 {
        cells.push(format!("Lĩnh vực: {section}"));
    }
    cells
}

const TXT_DELIMITERS: [(&str, &str); 8] =
    [("\t", "Tab"), (" → ", "→"), (" -> ", "->"), (" = ", "="), (" | ", "|"), ("=", "="), (";", ";"), (" - ", " - ")];

fn parse_txt(text: &str) -> ImportPreview {
    let lines: Vec<(usize, &str)> =
        text.lines().enumerate().map(|(i, l)| (i + 1, l.trim())).filter(|(_, l)| !l.is_empty() && !l.starts_with('#')).collect();
    // Dòng dạng bảng Markdown trong tệp .txt.
    if lines.iter().filter(|(_, l)| l.starts_with('|')).count() * 2 > lines.len() {
        let mut preview = parse_markdown(text);
        preview.format = "txt".into();
        return preview;
    }
    let sample = &lines[..lines.len().min(200)];
    let best = TXT_DELIMITERS
        .iter()
        .map(|(d, name)| (sample.iter().filter(|(_, l)| l.contains(d)).count(), *d, *name))
        .max_by_key(|(count, _, _)| *count)
        .filter(|(count, _, _)| *count > 0);
    let Some((_, delimiter, name)) = best else {
        let mut preview = ImportPreview { format: "txt".into(), ..Default::default() };
        preview.problems.push(ImportProblem { line: 0, text: String::new(), reason: "Không nhận ra dấu tách giữa hai cột (Tab, =, →, |, ;)".into() });
        return preview;
    };
    let rows = lines
        .into_iter()
        .map(|(n, l)| {
            let mut parts = l.splitn(3, delimiter).map(|s| s.trim().to_string()).collect::<Vec<_>>();
            if parts.len() == 1 {
                parts.push(String::new());
            }
            (n, parts)
        })
        .collect();
    build("txt", name, rows)
}

fn parse_delimited(text: &str, delimiter: u8, format: &str) -> Result<ImportPreview> {
    let mut reader = csv::ReaderBuilder::new().delimiter(delimiter).has_headers(false).flexible(true).from_reader(text.as_bytes());
    let mut rows = Vec::new();
    for (i, record) in reader.records().enumerate() {
        let record = record.map_err(|e| AppError::Invalid(format!("Tệp {format} lỗi ở dòng {}: {e}", i + 1)))?;
        rows.push((i + 1, record.iter().map(|s| s.to_string()).collect()));
    }
    Ok(build(format, if delimiter == b'\t' { "Tab" } else { "," }, rows))
}

fn parse_xlsx(path: &Path) -> Result<ImportPreview> {
    use calamine::{open_workbook_auto, Data, Reader};
    let mut workbook = open_workbook_auto(path).map_err(|e| AppError::Invalid(format!("Không đọc được tệp Excel: {e}")))?;
    let sheet = workbook.sheet_names().first().cloned().ok_or_else(|| AppError::Invalid("Tệp Excel không có trang tính.".into()))?;
    let range = workbook.worksheet_range(&sheet).map_err(|e| AppError::Invalid(format!("Không đọc được trang tính: {e}")))?;
    let rows = range
        .rows()
        .enumerate()
        .map(|(i, row)| {
            let cells = row
                .iter()
                .map(|c| match c {
                    Data::Empty => String::new(),
                    Data::String(s) => s.clone(),
                    other => other.to_string(),
                })
                .collect();
            (i + 1, cells)
        })
        .collect();
    Ok(build("xlsx", "", rows))
}

/// Văn bản từ byte: UTF-8 (có/không BOM) hoặc UTF-16 có BOM.
fn decode(bytes: &[u8]) -> Result<String> {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8(rest.to_vec()).map_err(|_| AppError::Invalid("Tệp không phải UTF-8.".into()));
    }
    for (bom, little) in [([0xFF, 0xFE], true), ([0xFE, 0xFF], false)] {
        if let Some(rest) = bytes.strip_prefix(&bom) {
            let units: Vec<u16> = rest
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&c| if little { u16::from_le_bytes(c) } else { u16::from_be_bytes(c) })
                .collect();
            return String::from_utf16(&units).map_err(|_| AppError::Invalid("Tệp UTF-16 bị lỗi.".into()));
        }
    }
    String::from_utf8(bytes.to_vec()).map_err(|_| AppError::Invalid("Tệp không phải văn bản UTF-8. Hãy lưu lại tệp với mã hóa UTF-8.".into()))
}

/// Đọc tệp thuật ngữ theo phần mở rộng.
pub fn parse_file(path: &Path) -> Result<ImportPreview> {
    let size = std::fs::metadata(path)?.len();
    if size > MAX_IMPORT_BYTES {
        return Err(AppError::Invalid("Tệp thuật ngữ quá lớn (tối đa 20 MB).".into()));
    }
    let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    match extension.as_str() {
        "xlsx" | "xls" | "ods" => parse_xlsx(path),
        "md" | "markdown" => Ok(parse_markdown(&decode(&std::fs::read(path)?)?)),
        "csv" => parse_delimited(&decode(&std::fs::read(path)?)?, b',', "csv"),
        "tsv" => parse_delimited(&decode(&std::fs::read(path)?)?, b'\t', "tsv"),
        "txt" | "" => Ok(parse_txt(&decode(&std::fs::read(path)?)?)),
        other => Err(AppError::Invalid(format!("Chưa hỗ trợ tệp .{other}. Dùng .md, .txt, .csv, .tsv hoặc .xlsx."))),
    }
}

/// Văn bản dán trực tiếp (cùng quy tắc với .txt, nhận cả bảng Markdown).
pub fn parse_pasted(text: &str) -> ImportPreview {
    parse_txt(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::termbase::KEEP;

    fn pairs(p: &ImportPreview) -> Vec<(String, String, String, bool)> {
        p.terms.iter().map(|t| (t.source.clone(), t.target.clone(), t.status.clone(), t.review)).collect()
    }

    #[test]
    fn markdown_table_with_smart_splitting() {
        let text = "| Tiếng Anh | Tiếng Việt |\n|---|---|\n\
            | Aperture | Khẩu độ |\n\
            | AF-S / One-Shot AF | Lấy nét tự động đơn |\n\
            | Foreground / Midground / Background | Tiền cảnh / Trung cảnh / Hậu cảnh |\n\
            | First / Rear curtain sync | Đồng bộ rèm trước / sau |\n\
            | Ambient / Available light | Ánh sáng môi trường / sẵn có |\n\
            | Depth of field (DOF) | Độ sâu trường ảnh |\n\
            | White balance, WB | Cân bằng trắng |\n\
            | Program (P) / Manual (M) | Chế độ chương trình / Thủ công |\n\
            | Contrast / Local contrast | Tương phản toàn cục / cục bộ |\n\
            | Stop | Nấc sáng |\n\
            | Aperture | Độ mở |\n";
        let p = parse_markdown(text);
        assert_eq!(p.lines, 11);
        assert_eq!(p.duplicates, 1);
        let got = pairs(&p);
        let has = |s: &str, t: &str, status: &str, review: bool| {
            assert!(got.contains(&(s.into(), t.into(), status.into(), review)), "thiếu {s} → {t} ({status}, {review}): {got:#?}")
        };
        has("Aperture", "Độ mở", PREFERRED, false);
        has("AF-S", "Lấy nét tự động đơn", PREFERRED, false);
        assert_eq!(p.terms.iter().find(|t| t.source == "AF-S").unwrap().variants, vec!["One-Shot AF".to_string()]);
        has("Midground", "Trung cảnh", PREFERRED, false);
        has("Background", "Hậu cảnh", REFERENCE, false);
        has("First curtain sync", "Đồng bộ rèm trước", PREFERRED, true);
        has("Rear curtain sync", "Đồng bộ rèm sau", PREFERRED, true);
        has("Ambient light", "Ánh sáng môi trường", PREFERRED, true);
        has("Available light", "Ánh sáng sẵn có", PREFERRED, true);
        has("Depth of field", "Độ sâu trường ảnh", PREFERRED, false);
        has("DOF", "Độ sâu trường ảnh", REFERENCE, false);
        has("WB", "Cân bằng trắng", REFERENCE, false);
        has("Program", "Chế độ chương trình", REFERENCE, false);
        has("Manual", "Thủ công", REFERENCE, false);
        has("Contrast", "Tương phản toàn cục", REFERENCE, true);
        has("Local contrast", "Tương phản cục bộ", PREFERRED, true);
        has("Stop", "Nấc sáng", REFERENCE, false);
        assert!(!got.iter().any(|(s, ..)| s == "P" || s == "M"), "viết tắt một chữ cái bị bỏ");
        assert!(p.terms.iter().find(|t| t.source == "DOF").unwrap().case_sensitive);
        assert_eq!(p.common, 5);
    }

    #[test]
    fn txt_guesses_delimiter_and_reports_problems() {
        let p = parse_txt("# ghi chú\nseal\tgioăng\nair filter\tbộ lọc gió\nmissing\n");
        assert_eq!((p.delimiter.as_str(), p.terms.len(), p.problems.len()), ("Tab", 2, 1));
        assert_eq!(p.problems[0].line, 4);
        let p = parse_txt("Nikon → Nikon\nlens hood → loa che sáng\n");
        assert_eq!(p.delimiter, "→");
        assert_eq!(p.terms[1].target, "loa che sáng");
        let p = parse_txt("| a | b |\n| c | d |\n");
        assert_eq!(p.terms.len(), 2);
    }

    #[test]
    fn csv_with_quotes_and_header() {
        let p = parse_delimited("English,Vietnamese,Note\n\"Flash, bounce\",\"Đánh đèn dội\",hay dùng\nkeep me,keep me,\n", b',', "csv").unwrap();
        assert_eq!(p.terms.len(), 2);
        assert_eq!((p.terms[0].source.as_str(), p.terms[0].note.as_str()), ("Flash, bounce", "hay dùng"));
        let _ = KEEP;
    }

    #[test]
    fn decodes_bom_and_utf16() {
        assert_eq!(decode(&[0xEF, 0xBB, 0xBF, b'a']).unwrap(), "a");
        let utf16: Vec<u8> = [0xFF, 0xFE].into_iter().chain("Đo".encode_utf16().flat_map(|u| u.to_le_bytes())).collect();
        assert_eq!(decode(&utf16).unwrap(), "Đo");
        assert!(decode(&[0xC3, 0x28]).is_err());
    }

    #[test]
    fn real_photography_glossary_file() {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../sidecar/tests/thuat-ngu-nhiep-anh.md");
        if !path.exists() {
            return;
        }
        let p = parse_file(&path).unwrap();
        assert_eq!(p.lines, 257);
        assert!(p.problems.is_empty(), "{:?}", p.problems);
        assert!(p.terms.len() > 300, "{}", p.terms.len());
        let get = |s: &str| p.terms.iter().find(|t| t.source == s).unwrap_or_else(|| panic!("thiếu {s}"));
        assert_eq!(get("Rear curtain sync").target, "Đồng bộ rèm sau");
        let bulb = get("Bulb");
        assert!(bulb.variants.is_empty() && bulb.review, "{bulb:?}");
        assert_eq!(get("Manual").status, REFERENCE);
        assert_eq!(get("Exposure").status, PREFERRED);
    }
}
#[cfg(test)]
mod stats {
    #[test]
    #[ignore]
    fn print_real_file_stats() {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../sidecar/tests/thuat-ngu-nhiep-anh.md");
        let p = super::parse_file(&path).unwrap();
        println!("lines {} terms {} split {} review {} common {} dup {} problems {}", p.lines, p.terms.len(), p.split, p.review, p.common, p.duplicates, p.problems.len());
        for t in p.terms.iter().filter(|t| t.review) {
            println!("REVIEW {} → {} [{}] {:?}", t.source, t.target, t.status, t.variants);
        }
    }
}
