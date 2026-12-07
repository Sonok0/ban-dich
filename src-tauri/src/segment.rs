//! Tách bản ghi của bộ đọc PDF thành câu và khối, giữ tọa độ của từng câu trên trang.
//!
//! Câu là đơn vị gửi đi dịch (mỗi câu một mã) nên câu nguồn và câu dịch khớp 1–1;
//! khối (≤ 1050 ký tự) là đơn vị người dùng sửa.

use crate::model::{Block, Layout, Mark, Record, Rect, Sentence, Span};

pub const BLOCK_LIMIT: usize = 1050;
const SENTENCE_LIMIT: usize = 500;
pub const IMAGE_REVIEW: &str = "Trang này cần OCR để đọc chữ.";

const ABBREVIATIONS: &[&str] = &[
    "e.g.", "i.e.", "etc.", "vs.", "mr.", "mrs.", "ms.", "dr.", "prof.", "no.", "nos.", "fig.", "figs.", "p.", "pp.",
    "vol.", "ref.", "approx.", "st.", "inc.", "ltd.", "co.", "corp.", "jan.", "feb.", "mar.", "apr.", "jun.", "jul.",
    "aug.", "sep.", "sept.", "oct.", "nov.", "dec.", "u.s.", "tp.", "ts.", "ths.", "pgs.", "gs.", "v.v.",
];

pub fn utf16_len(text: &str) -> u32 {
    text.encode_utf16().count() as u32
}

/// Cắt chuỗi theo khoảng UTF-16 (khoảng sai thì trả chuỗi rỗng).
pub fn slice_utf16(text: &str, start: u32, end: u32) -> String {
    let units: Vec<u16> = text.encode_utf16().collect();
    let (start, end) = (start as usize, end as usize);
    if start > end || end > units.len() {
        return String::new();
    }
    String::from_utf16_lossy(&units[start..end])
}

struct Token {
    text: String,
    rect: Option<Rect>,
    /// Khung phần sau của từ bị ngắt dòng bằng gạch nối.
    extra: Option<Rect>,
    bold: bool,
    italic: bool,
    /// Dính liền token trước (không có dấu cách).
    glue: bool,
}

impl Token {
    fn plain(text: &str) -> Token {
        Token { text: text.into(), rect: None, extra: None, bold: false, italic: false, glue: false }
    }
}

/// Nối token thành văn bản: một dấu cách giữa các token, trừ token dính liền.
fn join_tokens(tokens: &[Token]) -> String {
    let mut text = String::new();
    for (i, token) in tokens.iter().enumerate() {
        if i > 0 && !token.glue {
            text.push(' ');
        }
        text.push_str(&token.text);
    }
    text
}

fn is_abbreviation(word: &str) -> bool {
    let lower = word.to_lowercase();
    if ABBREVIATIONS.contains(&lower.as_str()) {
        return true;
    }
    // Chữ viết tắt tên riêng một chữ cái: "J." , "A.B."
    let letters: Vec<char> = word.chars().filter(|c| *c != '.').collect();
    word.ends_with('.') && !letters.is_empty() && letters.len() <= 2 && letters.iter().all(|c| c.is_uppercase())
}

fn ends_sentence(word: &str) -> bool {
    let core = word.trim_end_matches(['"', '\'', ')', ']', '”', '’', '»']);
    core.ends_with(['.', '!', '?', '…']) && !is_abbreviation(core)
}

fn starts_sentence(word: &str) -> bool {
    word.chars()
        .find(|c| !matches!(c, '"' | '\'' | '(' | '[' | '“' | '‘' | '«'))
        .map(|c| c.is_uppercase() || c.is_ascii_digit())
        .unwrap_or(false)
}

fn char_len(tokens: &[Token]) -> usize {
    tokens.iter().map(|t| t.text.chars().count()).sum::<usize>() + tokens.iter().skip(1).filter(|t| !t.glue).count()
}

/// Chia dãy token thành câu (khoảng chỉ số token); câu quá dài được cắt ở ranh giới từ.
fn sentence_ranges(tokens: &[Token]) -> Vec<std::ops::Range<usize>> {
    let mut ranges = Vec::new();
    let mut start = 0;
    for i in 0..tokens.len() {
        let last = i + 1 == tokens.len();
        if last || (ends_sentence(&tokens[i].text) && starts_sentence(&tokens[i + 1].text)) {
            ranges.push(start..i + 1);
            start = i + 1;
        }
    }
    let mut output = Vec::new();
    for range in ranges {
        if char_len(&tokens[range.clone()]) <= SENTENCE_LIMIT {
            output.push(range);
            continue;
        }
        let mut piece_start = range.start;
        for i in range.clone() {
            if i > piece_start && char_len(&tokens[piece_start..=i]) > SENTENCE_LIMIT {
                output.push(piece_start..i);
                piece_start = i;
            }
        }
        output.push(piece_start..range.end);
    }
    output
}

fn union(a: Rect, b: Rect) -> Rect {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

/// Khung của một câu: gộp các từ liền nhau trên cùng một dòng thành một khung.
fn line_rects(tokens: &[Token], fallback: Option<Rect>) -> Vec<Rect> {
    let mut rects: Vec<Rect> = Vec::new();
    for token in tokens {
        let Some(first) = token.rect else {
            return fallback.into_iter().collect();
        };
        for rect in std::iter::once(first).chain(token.extra) {
        match rects.last_mut() {
            Some(last) if {
                let overlap = last[3].min(rect[3]) - last[1].max(rect[1]);
                overlap > 0.5 * (rect[3] - rect[1]).min(last[3] - last[1]) && rect[0] >= last[0] - 1.0
            } => *last = union(*last, rect),
            _ => rects.push(rect),
        }
        }
    }
    rects
}

fn tokens_of(record: &Record) -> Vec<Token> {
    if let Some(words) = &record.words {
        let tokens: Vec<Token> = words
            .iter()
            .enumerate()
            .map(|(i, w)| Token { text: w.text.clone(), rect: Some(w.rect), extra: w.extra, bold: w.bold, italic: w.italic, glue: w.glue && i > 0 })
            .collect();
        if join_tokens(&tokens) == record.source {
            return tokens;
        }
    }
    record.source.split_whitespace().map(Token::plain).collect()
}

fn base_block(record: &Record, id: i64, group: i64, source: String) -> Block {
    Block {
        id,
        page: record.page,
        kind: record.kind.clone(),
        source,
        fixed: record.fixed,
        table: record.table,
        row: record.row,
        col: record.col,
        marker: record.marker.clone(),
        context: record.context.chars().take(160).collect(),
        group,
        layout: Layout {
            bbox: record.bbox,
            bold: record.bold,
            italic: record.italic,
            level: record.level.max(1),
            font: record.font.clone(),
            align: record.align.clone(),
            ..Default::default()
        },
        ..Default::default()
    }
}

/// Dựng khối từ bản ghi. Mỗi khối có danh sách câu (khoảng UTF-16 trong `source` + khung trên trang).
pub fn build_blocks(records: &[Record]) -> Vec<Block> {
    let mut blocks: Vec<Block> = Vec::new();
    for record in records {
        let group = blocks.len() as i64 + 1;
        if record.kind == "unreadable" {
            let mut block = base_block(record, group, group, record.source.clone());
            block.fixed = true;
            block.state = "unreadable".into();
            block.warning = if record.source.is_empty() { IMAGE_REVIEW.into() } else { record.source.clone() };
            // Ảnh trong trang (có khung) chỉ cần giữ nguyên khi xuất; trang không có lớp chữ thì vẫn cần xem.
            block.ignored = !record.source.is_empty() && record.bbox.is_some();
            blocks.push(block);
            continue;
        }
        if record.fixed {
            // Số liệu/mã/ô trống: giữ nguyên, vẫn có khung để đối chiếu.
            let mut block = base_block(record, group, group, record.source.clone());
            block.state = "fixed".into();
            block.machine = Some(record.source.clone());
            let length = utf16_len(&record.source);
            if length > 0 {
                block.layout.sentences = vec![Sentence { start: 0, end: length, rects: record.bbox.into_iter().collect() }];
                block.spans = Some(vec![[0, length]]);
            }
            blocks.push(block);
            continue;
        }
        let tokens = tokens_of(record);
        if tokens.is_empty() {
            continue;
        }
        let sentences = sentence_ranges(&tokens);
        // Gom câu thành khối ≤ BLOCK_LIMIT ký tự.
        let mut groups: Vec<Vec<std::ops::Range<usize>>> = vec![Vec::new()];
        for range in sentences {
            let current = groups.last_mut().unwrap();
            let length = current.first().map(|f| char_len(&tokens[f.start..range.end])).unwrap_or(0);
            if !current.is_empty() && length > BLOCK_LIMIT {
                groups.push(vec![range]);
            } else {
                current.push(range);
            }
        }
        // Cả khối cùng kiểu (đã có cờ bold/italic của khối) thì không cần đánh dấu từng đoạn.
        let (all_bold, all_italic) = (tokens.iter().all(|t| t.bold), tokens.iter().all(|t| t.italic));
        let first_new = blocks.len();
        for ranges in groups {
            let mut source = String::new();
            let mut layout_sentences = Vec::new();
            let mut marks: Vec<Mark> = Vec::new();
            for range in &ranges {
                if !source.is_empty() {
                    source.push(' ');
                }
                let start = utf16_len(&source);
                for (i, token) in tokens[range.clone()].iter().enumerate() {
                    if i > 0 && !token.glue {
                        source.push(' ');
                    }
                    let word_start = utf16_len(&source);
                    source.push_str(&token.text);
                    let (bold, italic) = (token.bold && !all_bold, token.italic && !all_italic);
                    if !(bold || italic) {
                        continue;
                    }
                    let end = utf16_len(&source);
                    match marks.last_mut() {
                        // Từ liền kề cùng kiểu trong cùng câu: gộp thành một đoạn (kể cả dấu cách giữa).
                        Some(last) if last.bold == bold && last.italic == italic && i > 0 && (last.end + 1 == word_start || last.end == word_start) => last.end = end,
                        _ => marks.push(Mark { start: word_start, end, bold, italic }),
                    }
                }
                layout_sentences.push(Sentence { start, end: utf16_len(&source), rects: line_rects(&tokens[range.clone()], record.bbox) });
            }
            let mut block = base_block(record, blocks.len() as i64 + 1, group, source);
            let rects: Vec<Rect> = layout_sentences.iter().flat_map(|s| s.rects.clone()).collect();
            if let Some(first) = rects.first() {
                block.layout.bbox = Some(rects.iter().fold(*first, |a, b| union(a, *b)));
            }
            block.layout.sentences = layout_sentences;
            block.layout.marks = marks;
            block.state = "pending".into();
            blocks.push(block);
        }
        if record.continues {
            link_continuation(&mut blocks, first_new);
        }
    }
    blocks
}

/// Nối câu bị cắt khi sang trang: phần sau (câu đầu của khối `index`) được gửi dịch cùng câu cuối của
/// khối chữ đứng trước; khối sau giữ câu đó với bản dịch trống.
fn link_continuation(blocks: &mut [Block], index: usize) {
    let prose = |b: &Block| matches!(b.kind.as_str(), "paragraph" | "bullet" | "numbered");
    let Some(previous) = (0..index).rev().find(|&i| prose(&blocks[i]) && blocks[i].state == "pending" && !blocks[i].fixed) else {
        return;
    };
    let block = &mut blocks[index];
    let Some(first) = block.layout.sentences.first() else {
        return;
    };
    let carry = crate::format::tagged(&block.source, first.start, first.end, &block.layout.marks);
    block.layout.cont = true;
    if block.layout.sentences.len() == 1 {
        block.state = "translated".into();
        block.machine = Some(String::new());
        block.spans = Some(vec![[0, 0]]);
    }
    blocks[previous].layout.carry = carry;
}

/// Ghép các câu dịch thành văn bản của khối và tính vị trí từng câu.
pub fn join_translations(parts: &[String]) -> (String, Vec<Span>) {
    let mut text = String::new();
    let mut spans = Vec::new();
    for part in parts {
        let part = part.trim();
        if !text.is_empty() {
            text.push(' ');
        }
        let start = utf16_len(&text);
        text.push_str(part);
        spans.push([start, utf16_len(&text)]);
    }
    (text, spans)
}

/// Kiểm tra vị trí câu do giao diện gửi lên sau khi người dùng sửa: phải đúng số câu,
/// tăng dần và nằm trong văn bản. Sai thì bỏ (chỉ đối chiếu được cả khối).
pub fn valid_spans(spans: Option<Vec<Span>>, sentences: usize, text: &str) -> Option<Vec<Span>> {
    let spans = spans?;
    let length = utf16_len(text);
    let mut previous = 0;
    if spans.len() != sentences {
        return None;
    }
    for [start, end] in &spans {
        if start > end || *end > length || *start < previous {
            return None;
        }
        previous = *end;
    }
    Some(spans)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Word;

    fn record(source: &str) -> Record {
        Record { page: 1, kind: "paragraph".into(), source: source.into(), level: 2, ..Default::default() }
    }

    fn sentence_texts(block: &Block) -> Vec<String> {
        block.layout.sentences.iter().map(|s| slice_utf16(&block.source, s.start, s.end)).collect()
    }

    #[test]
    fn splits_sentences_but_not_abbreviations_or_decimals() {
        let blocks = build_blocks(&[record("Keep 1.25 bar, e.g. at No. 5 valve. Then close it! Done? yes. Ghi chú: J. Smith ký.")]);
        assert_eq!(blocks.len(), 1);
        assert_eq!(
            sentence_texts(&blocks[0]),
            vec!["Keep 1.25 bar, e.g. at No. 5 valve.", "Then close it!", "Done? yes.", "Ghi chú: J. Smith ký."]
        );
    }

    #[test]
    fn long_text_is_grouped_into_blocks_of_whole_sentences() {
        let text = vec!["Điều kiện được ghi trong phần sau của tài liệu này."; 60].join(" ");
        let blocks = build_blocks(&[record(&text)]);
        assert!(blocks.len() > 1);
        assert!(blocks.iter().all(|b| b.source.chars().count() <= BLOCK_LIMIT && b.group == 1));
        let rebuilt: Vec<&str> = blocks.iter().map(|b| b.source.as_str()).collect();
        assert_eq!(rebuilt.join(" "), text);
        for block in &blocks {
            assert!(sentence_texts(block).iter().all(|s| s == "Điều kiện được ghi trong phần sau của tài liệu này."));
        }
    }

    #[test]
    fn sentences_get_one_rect_per_line() {
        let mut r = record("First line ends. Second");
        r.words = Some(vec![
            Word::new("First", [10.0, 100.0, 40.0, 110.0]),
            Word::new("line", [42.0, 100.0, 60.0, 110.0]),
            Word::new("ends.", [10.0, 86.0, 35.0, 96.0]),
            Word::new("Second", [37.0, 86.0, 70.0, 96.0]),
        ]);
        let block = &build_blocks(&[r])[0];
        assert_eq!(block.layout.sentences[0].rects, vec![[10.0, 100.0, 60.0, 110.0], [10.0, 86.0, 35.0, 96.0]]);
        assert_eq!(block.layout.sentences[1].rects, vec![[37.0, 86.0, 70.0, 96.0]]);
        assert_eq!(block.layout.bbox, Some([10.0, 86.0, 70.0, 110.0]));
    }

    #[test]
    fn utf16_offsets_work_with_vietnamese_and_emoji() {
        let (text, spans) = join_translations(&["Giữ 30 ngày.".into(), " 😀 Xong. ".into()]);
        assert_eq!(text, "Giữ 30 ngày. 😀 Xong.");
        assert_eq!(slice_utf16(&text, spans[1][0], spans[1][1]), "😀 Xong.");
        assert!(valid_spans(Some(spans.clone()), 2, &text).is_some());
        assert!(valid_spans(Some(vec![spans[1], spans[0]]), 2, &text).is_none());
        assert!(valid_spans(Some(spans), 3, &text).is_none());
    }

    #[test]
    fn fixed_and_image_records_keep_their_box() {
        let cell = Record { page: 2, kind: "cell".into(), source: "RF-017".into(), fixed: true, bbox: Some([1.0, 2.0, 3.0, 4.0]), ..Default::default() };
        let image = Record { page: 3, kind: "unreadable".into(), fixed: true, bbox: Some([0.0, 0.0, 9.0, 9.0]), ..Default::default() };
        let blocks = build_blocks(&[cell, image]);
        assert_eq!(blocks[0].layout.sentences[0].rects, vec![[1.0, 2.0, 3.0, 4.0]]);
        assert_eq!(blocks[0].current_text(), "RF-017");
        assert_eq!(blocks[1].state, "unreadable");
        assert_eq!(blocks[1].layout.bbox, Some([0.0, 0.0, 9.0, 9.0]));
    }

    #[test]
    fn word_styles_become_marks_and_split_words_keep_both_boxes() {
        let words: Vec<Word> = serde_json::from_str(
            r#"[["Hear", 0,0,10,10, "", null], ["people,", 12,0,30,10, "b", null], ["objects", 32,0,50,10, "b", null],
                ["and", 52,0,60,10, "", null], ["enchanted", 62,0,80,10, "i", [0,-20,15,-10]], ["wind.", 0,-20,20,-10]]"#,
        )
        .unwrap();
        assert!(words[1].bold && !words[1].italic && words[4].extra.is_some() && !words[5].bold);
        let mut r = record("Hear people, objects and enchanted wind.");
        r.words = Some(words);
        let block = &build_blocks(&[r])[0];
        let marked: Vec<(String, bool, bool)> =
            block.layout.marks.iter().map(|m| (slice_utf16(&block.source, m.start, m.end), m.bold, m.italic)).collect();
        assert_eq!(marked, vec![("people, objects".to_string(), true, false), ("enchanted".to_string(), false, true)]);
        assert_eq!(block.layout.sentences[0].rects.len(), 2, "phần sau của từ ngắt dòng có khung riêng");
    }
}
