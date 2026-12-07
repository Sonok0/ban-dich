//! Xuất Word/Markdown. Các khối cùng nhóm (một đoạn bị chia nhỏ để dịch) được ghép lại.
//! Vùng ảnh được chèn lại thành hình (cắt từ trang PDF gốc); bảng giữ độ rộng cột theo bản gốc,
//! ô gộp theo chiều ngang và nền hàng tiêu đề.

use std::collections::HashMap;
use std::io::Cursor;

use docx_rs::*;

use crate::error::{AppError, Result};
use crate::format;
use crate::model::{Block, Job};

/// Bề rộng vùng chữ của trang Word (A4/Letter, lề 1 inch): 6,5 inch = 9360 twip = 468 pt.
const TEXT_WIDTH_TWIPS: u32 = 9360;
const TEXT_WIDTH_PT: f64 = 468.0;
const TEXT_HEIGHT_PT: f64 = 648.0;

#[derive(Debug, Clone, PartialEq)]
pub enum Record {
    /// `text` có thể chứa `**đậm**`/`*nghiêng*`; `font`: serif/sans/mono/""; `align`: justify/center/right/"".
    Text { kind: String, text: String, marker: Option<String>, page: i64, bold: bool, italic: bool, level: u8, font: String, align: String },
    /// `widths`: độ rộng từng cột (twip). `spans[r][c]`: số cột ô chiếm (0 = bị ô bên trái gộp).
    Table { rows: Vec<Vec<String>>, page: i64, widths: Vec<u32>, spans: Vec<Vec<usize>> },
    /// Vùng ảnh: chèn hình cắt từ trang gốc (id khối, kích thước theo point).
    Image { id: i64, page: i64, width: f64, height: f64 },
}

impl Record {
    fn page(&self) -> i64 {
        match self {
            Record::Text { page, .. } | Record::Table { page, .. } | Record::Image { page, .. } => *page,
        }
    }
}

/// Độ rộng cột (twip) và ô gộp ngang, suy từ khung của các ô trên trang gốc.
fn table_layout(cells: &[&Block], rows: usize, cols: usize) -> (Vec<u32>, Vec<Vec<usize>>) {
    let equal = (vec![TEXT_WIDTH_TWIPS / cols as u32; cols], vec![vec![1; cols]; rows]);
    let mut left = vec![f64::INFINITY; cols];
    let mut right = f64::NEG_INFINITY;
    for cell in cells {
        if let (Some(bbox), Some(c)) = (cell.layout.bbox, cell.col) {
            let c = c as usize;
            left[c] = left[c].min(bbox[0]);
            right = right.max(bbox[2]);
        }
    }
    if left.iter().any(|l| !l.is_finite()) || !right.is_finite() {
        return equal;
    }
    let edges: Vec<f64> = left.iter().copied().chain(std::iter::once(right)).collect();
    let points: Vec<f64> = edges.windows(2).map(|w| w[1] - w[0]).collect();
    if points.iter().any(|w| *w <= 1.0) {
        return equal;
    }
    let total: f64 = points.iter().sum();
    let widths: Vec<u32> = points.iter().map(|w| ((w / total) * TEXT_WIDTH_TWIPS as f64).round().max(200.0) as u32).collect();
    let mut spans = vec![vec![1usize; cols]; rows];
    for cell in cells {
        if let (Some(bbox), Some(r), Some(c)) = (cell.layout.bbox, cell.row, cell.col) {
            let (r, c) = (r as usize, c as usize);
            // Ô kéo qua mép trái của các cột bên phải → gộp ngang.
            let span = 1 + (c + 1..cols).take_while(|&k| left[k] < bbox[2] - 2.0).count();
            if span > 1 && spans[r][c] != 0 {
                spans[r][c] = span;
                spans[r][c + 1..c + span].fill(0);
            }
        }
    }
    (widths, spans)
}

/// Kích thước điểm ảnh của tệp PNG (đọc phần đầu IHDR); None nếu không phải PNG hợp lệ.
pub fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 24 || !bytes.starts_with(&[137, 80, 78, 71, 13, 10, 26, 10]) || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes(bytes[16..20].try_into().ok()?);
    let height = u32::from_be_bytes(bytes[20..24].try_into().ok()?);
    (width > 0 && height > 0).then_some((width, height))
}

/// Thu nhỏ (giữ tỉ lệ) để hình vừa vùng chữ của trang Word.
fn fit(width: f64, height: f64) -> (f64, f64) {
    let scale = (TEXT_WIDTH_PT / width).min(TEXT_HEIGHT_PT / height).min(1.0);
    (width * scale, height * scale)
}

fn placeholder(block: &Block) -> String {
    let label = if block.kind == "unreadable" { "Vùng ảnh chưa có bản dịch" } else { "Chưa có bản dịch" };
    format!("[{label} · trang {}]", block.page)
}

/// Khối thiếu bản dịch tính khi xuất. Vùng ảnh không tính: chúng được chèn lại thành hình.
pub fn missing_text(block: &Block) -> bool {
    block.kind != "unreadable" && block.missing()
}

/// Gom khối thành bản ghi xuất.
pub fn records(blocks: &[Block], partial: bool) -> Result<Vec<Record>> {
    if blocks.is_empty() {
        return Err(AppError::Invalid("Tài liệu chưa có nội dung để xuất.".into()));
    }
    if !partial && blocks.iter().any(missing_text) {
        return Err(AppError::Invalid("Tài liệu còn nội dung chưa dịch. Hãy xác nhận xuất một phần.".into()));
    }
    // Vùng ảnh không có khung (bản cũ) mà người dùng đã bỏ qua thì không còn gì để xuất.
    // Ảnh đã xem vẫn được chèn (nếu có khung); khối chữ bị bỏ qua (vùng đầu/chân trang…) không xuất.
    let visible: Vec<&Block> = blocks
        .iter()
        .filter(|b| if b.kind == "unreadable" { !(b.ignored && b.layout.bbox.is_none()) } else { !b.ignored })
        .collect();
    let mut output = Vec::new();
    let mut index = 0;
    while index < visible.len() {
        let first = visible[index];
        if let (true, Some(bbox)) = (first.kind == "unreadable", first.layout.bbox) {
            output.push(Record::Image { id: first.id, page: first.page, width: bbox[2] - bbox[0], height: bbox[3] - bbox[1] });
            index += 1;
            continue;
        }
        if first.kind == "cell" {
            let key = (first.page, first.table);
            let mut end = index;
            while end < visible.len() && visible[end].kind == "cell" && (visible[end].page, visible[end].table) == key {
                end += 1;
            }
            let cells = &visible[index..end];
            let rows = cells.iter().filter_map(|c| c.row).max().unwrap_or(0) as usize + 1;
            let cols = cells.iter().filter_map(|c| c.col).max().unwrap_or(0) as usize + 1;
            let mut grid = vec![vec![String::new(); cols]; rows];
            let mut seen: HashMap<(usize, usize), bool> = HashMap::new();
            for cell in cells {
                let (r, c) = (cell.row.unwrap_or(0) as usize, cell.col.unwrap_or(0) as usize);
                let text = if cell.missing() { "[Chưa dịch]".to_string() } else { cell.current_text().to_string() };
                let slot = &mut grid[r][c];
                if seen.insert((r, c), true).is_some() {
                    if text != "[Chưa dịch]" || !slot.contains("[Chưa dịch]") {
                        slot.push(' ');
                        slot.push_str(&text);
                    }
                } else {
                    *slot = text;
                }
            }
            let (widths, spans) = table_layout(cells, rows, cols);
            output.push(Record::Table { rows: grid, page: first.page, widths, spans });
            index = end;
        } else {
            let mut end = index;
            let mut parts = Vec::new();
            let mut missing_shown = false;
            while end < visible.len() && visible[end].kind != "cell" && visible[end].group == first.group {
                let block = visible[end];
                if block.missing() {
                    if !missing_shown {
                        parts.push(placeholder(block));
                        missing_shown = true;
                    }
                } else {
                    parts.push(block.current_text().trim().to_string());
                }
                end += 1;
            }
            let text = parts.join(" ");
            // Đoạn bị cắt khi sang trang: nối vào đoạn trước thành một đoạn liền.
            // Ảnh, chú thích nằm giữa hai nửa đoạn thì vẫn đứng sau đoạn đã nối.
            if first.layout.cont {
                let target = output.iter_mut().rev().find_map(|r| match r {
                    Record::Text { kind, text, .. } if matches!(kind.as_str(), "paragraph" | "bullet" | "numbered") => Some(text),
                    _ => None,
                });
                if let Some(previous) = target {
                    let text = text.trim();
                    if !text.is_empty() {
                        previous.push(' ');
                        previous.push_str(text);
                    }
                    index = end;
                    continue;
                }
            }
            output.push(Record::Text {
                kind: first.kind.clone(),
                text,
                marker: first.marker.clone(),
                page: first.page,
                bold: first.layout.bold,
                italic: first.layout.italic,
                level: first.layout.level.clamp(1, 2),
                font: first.layout.font.clone(),
                align: first.layout.align.clone(),
            });
            index = end;
        }
    }
    Ok(output)
}

fn parse_marker(marker: Option<&str>, fallback: usize) -> (usize, String) {
    if let Some(m) = marker {
        let digits: String = m.chars().take_while(|c| c.is_ascii_digit()).collect();
        let rest = &m[digits.len()..];
        if !digits.is_empty() && (rest == "." || rest == ")") {
            if let Ok(n) = digits.parse() {
                return (n, rest.to_string());
            }
        }
    }
    (fallback, ".".into())
}

/// `links`: đường dẫn (tương đối) tới tệp hình của từng vùng ảnh, theo id khối.
pub fn markdown(records: &[Record], links: &HashMap<i64, String>) -> Vec<u8> {
    let cell = |v: &str| v.replace('|', "\\|").replace("\r\n", "<br>").replace('\n', "<br>");
    let mut blocks = Vec::new();
    for record in records {
        match record {
            Record::Image { id, page, .. } => blocks.push(match links.get(id) {
                Some(link) => format!("![Hình trang {page}]({})", link.replace(' ', "%20")),
                None => format!("*[Hình ảnh · trang {page}]*"),
            }),
            Record::Table { rows, .. } => {
                let mut lines: Vec<String> = rows.iter().map(|r| format!("| {} |", r.iter().map(|v| cell(v)).collect::<Vec<_>>().join(" | "))).collect();
                lines.insert(1, format!("| {} |", vec!["---"; rows[0].len()].join(" | ")));
                blocks.push(lines.join("\n"));
            }
            Record::Text { kind, text, marker, bold, italic, level, font, .. } => {
                let text = if font == "mono" && kind != "heading" {
                    format!("`{}`", format::plain(text).replace('`', "'"))
                } else if kind == "caption" && !text.contains('*') {
                    format!("*{text}*")
                } else if kind == "heading" || text.starts_with('[') || text.contains('*') {
                    text.clone()
                } else if *bold && *italic {
                    format!("***{text}***")
                } else if *bold {
                    format!("**{text}**")
                } else if *italic {
                    format!("*{text}*")
                } else {
                    text.clone()
                };
                let prefix = match kind.as_str() {
                    "heading" => format!("{} ", "#".repeat(*level as usize)),
                    "bullet" => "- ".to_string(),
                    "numbered" => format!("{} ", marker.clone().unwrap_or_else(|| "1.".into())),
                    _ => String::new(),
                };
                blocks.push(format!("{prefix}{text}"));
            }
        }
    }
    (blocks.join("\n\n") + "\n").into_bytes()
}

const BULLET_NUM: usize = 1;
const FONT: &str = "Times New Roman";

fn text_run(text: &str) -> Run {
    let mut run = Run::new();
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            run = run.add_break(BreakType::TextWrapping);
        }
        run = run.add_text(line);
    }
    run
}

fn font_family(font: &str) -> Option<&'static str> {
    match font {
        "sans" => Some("Arial"),
        "mono" => Some("Courier New"),
        _ => None,
    }
}

/// Các run của một đoạn: tách `**đậm**`/`*nghiêng*` thành run riêng, cộng kiểu của cả khối và phông chữ.
fn styled_runs(text: &str, bold: bool, italic: bool, font: &str, size: Option<usize>) -> Vec<Run> {
    format::runs(text)
        .into_iter()
        .map(|(part, b, i)| {
            let mut run = text_run(&part);
            if bold || b {
                run = run.bold();
            }
            if italic || i {
                run = run.italic();
            }
            if let Some(family) = font_family(font) {
                run = run.fonts(RunFonts::new().ascii(family).hi_ansi(family).east_asia(family).cs(family));
            }
            if let Some(size) = size {
                run = run.size(size);
            }
            run
        })
        .collect()
}

fn with_runs(mut paragraph: Paragraph, runs: Vec<Run>) -> Paragraph {
    for run in runs {
        paragraph = paragraph.add_run(run);
    }
    paragraph
}

fn list_level(format: &str, text: &str) -> Level {
    Level::new(0, Start::new(1), NumberFormat::new(format), LevelText::new(text), LevelJc::new("left"))
        .indent(Some(720), Some(SpecialIndentType::Hanging(360)), None, None)
}

/// Đánh số giữ đúng số mục của PDF (kể cả bị ngắt quãng) và kiểu hậu tố "." hoặc ")".
struct ListState {
    next_id: usize,
    abstract_for: HashMap<String, usize>,
    current: Option<usize>,
    next_number: Option<usize>,
    suffix: Option<String>,
}

/// `images`: tệp PNG của từng vùng ảnh, theo id khối. Thiếu hình thì ghi chú vị trí.
pub fn word(records: &[Record], images: &HashMap<i64, Vec<u8>>) -> Result<Vec<u8>> {
    let mut doc = Docx::new()
        .default_fonts(RunFonts::new().ascii(FONT).hi_ansi(FONT).east_asia(FONT).cs(FONT))
        .default_size(24)
        .add_style(Style::new("Heading1", StyleType::Paragraph).name("Heading 1").size(32).bold().color("000000"))
        .add_style(Style::new("Heading2", StyleType::Paragraph).name("Heading 2").size(26).bold().color("000000"))
        .add_abstract_numbering(AbstractNumbering::new(BULLET_NUM).add_level(list_level("bullet", "•")))
        .add_numbering(Numbering::new(BULLET_NUM, BULLET_NUM));
    let mut numbering = ListState { next_id: 2, abstract_for: HashMap::new(), current: None, next_number: None, suffix: None };

    let mut last_page: Option<i64> = None;
    for record in records {
        // Mỗi trang PDF bắt đầu một trang Word mới, giữ đúng cách chia trang của bản gốc.
        if last_page.is_some_and(|p| p != record.page()) {
            doc = doc.add_paragraph(Paragraph::new().add_run(Run::new().add_break(BreakType::Page)));
        }
        last_page = Some(record.page());
        let is_numbered = matches!(record, Record::Text { kind, .. } if kind == "numbered");
        if !is_numbered {
            numbering.next_number = None;
            numbering.suffix = None;
        }
        match record {
            Record::Image { id, width, height, page } => {
                let paragraph = match images.get(id).and_then(|png| png_size(png).map(|(w, h)| (png, w, h))) {
                    Some((png, w_px, h_px)) => {
                        let (w, h) = fit(*width, *height);
                        let pic = Pic::new_with_dimensions(png.clone(), w_px, h_px).size((w * 12700.0) as u32, (h * 12700.0) as u32);
                        Paragraph::new().align(AlignmentType::Center).add_run(Run::new().add_image(pic))
                    }
                    None => Paragraph::new().align(AlignmentType::Center).add_run(Run::new().add_text(format!("[Hình ảnh · trang {page}]")).italic()),
                };
                doc = doc.add_paragraph(paragraph);
            }
            Record::Table { rows, widths, spans, .. } => {
                let table_rows = rows
                    .iter()
                    .enumerate()
                    .map(|(r, row)| {
                        let cells = row
                            .iter()
                            .enumerate()
                            .filter(|(c, _)| spans[r][*c] != 0)
                            .map(|(c, value)| {
                                let span = spans[r][c].max(1);
                                let numeric = {
                                    let v = value.trim().replacen('.', "", 1).replacen(',', "", 1);
                                    !v.is_empty() && v.chars().all(|c| c.is_ascii_digit())
                                };
                                let mut p = with_runs(Paragraph::new(), styled_runs(value, r == 0, false, "", None));
                                if numeric {
                                    p = p.align(AlignmentType::Right);
                                }
                                let width: u32 = widths[c..(c + span).min(widths.len())].iter().sum();
                                let mut cell = TableCell::new().add_paragraph(p).width(width as usize, WidthType::Dxa);
                                if span > 1 {
                                    cell = cell.grid_span(span);
                                }
                                if r == 0 {
                                    cell = cell.shading(Shading::new().shd_type(ShdType::Clear).color("auto").fill("E8F1E8"));
                                }
                                cell
                            })
                            .collect();
                        TableRow::new(cells).cant_split()
                    })
                    .collect();
                let grid: Vec<usize> = widths.iter().map(|w| *w as usize).collect();
                doc = doc.add_table(Table::new(table_rows).set_grid(grid).width(TEXT_WIDTH_TWIPS as usize, WidthType::Dxa));
            }
            Record::Text { kind, text, marker, bold, italic, level, font, align, .. } => {
                let caption = kind == "caption";
                // Cỡ chữ mặc định 12 pt; chữ đơn cách 10,5 pt, chú thích hình 10 pt.
                let size = if caption { Some(20) } else if font == "mono" { Some(21) } else { None };
                let run = styled_runs(text, *bold && kind != "heading", *italic || caption, font, size);
                // Khoảng cách sau đoạn 6 pt (mục danh sách 2 pt) cho dễ đọc như bản gốc.
                let after = if matches!(kind.as_str(), "bullet" | "numbered") { 40 } else { 120 };
                let base = Paragraph::new().line_spacing(LineSpacing::new().after(after));
                let base = match align.as_str() {
                    _ if caption => base.align(AlignmentType::Center),
                    "justify" if kind != "heading" => base.align(AlignmentType::Both),
                    "center" => base.align(AlignmentType::Center),
                    "right" => base.align(AlignmentType::Right),
                    _ => base,
                };
                let base = with_runs(base, run);
                let paragraph = match kind.as_str() {
                    "heading" => base.style(if *level == 1 { "Heading1" } else { "Heading2" }).keep_next(true),
                    "bullet" => base.numbering(NumberingId::new(BULLET_NUM), IndentLevel::new(0)),
                    "numbered" => {
                        let fallback = numbering.next_number.unwrap_or(1);
                        let (number, suffix) = parse_marker(marker.as_deref(), fallback);
                        if Some(number) != numbering.next_number || Some(&suffix) != numbering.suffix.as_ref() || numbering.current.is_none() {
                            let abstract_id = match numbering.abstract_for.get(&suffix) {
                                Some(&id) => id,
                                None => {
                                    let id = numbering.next_id;
                                    numbering.next_id += 1;
                                    doc = doc.add_abstract_numbering(
                                        AbstractNumbering::new(id).add_level(list_level("decimal", &format!("%1{suffix}"))),
                                    );
                                    numbering.abstract_for.insert(suffix.clone(), id);
                                    id
                                }
                            };
                            let num_id = numbering.next_id;
                            numbering.next_id += 1;
                            doc = doc.add_numbering(
                                Numbering::new(num_id, abstract_id).add_override(LevelOverride::new(0).start(number)),
                            );
                            numbering.current = Some(num_id);
                        }
                        numbering.next_number = Some(number + 1);
                        numbering.suffix = Some(suffix);
                        base.numbering(NumberingId::new(numbering.current.unwrap()), IndentLevel::new(0))
                    }
                    _ => base,
                };
                doc = doc.add_paragraph(paragraph);
            }
        }
    }
    let mut buffer = Cursor::new(Vec::new());
    doc.build().pack(&mut buffer).map_err(|e| AppError::Other(format!("Không tạo được tệp Word: {e}")))?;
    Ok(buffer.into_inner())
}

pub fn render(job: &Job, format: &str, partial: bool, images: &HashMap<i64, Vec<u8>>, links: &HashMap<i64, String>) -> Result<Vec<u8>> {
    let records = records(&job.blocks, partial)?;
    match format {
        "docx" => word(&records, images),
        "md" => Ok(markdown(&records, links)),
        _ => Err(AppError::Invalid("Định dạng xuất không hợp lệ.".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    fn text(id: i64, group: i64, kind: &str, value: &str) -> Block {
        Block { id, page: 1, kind: kind.into(), source: value.into(), group, state: "translated".into(), machine: Some(value.into()), ..Default::default() }
    }

    fn document_xml(bytes: &[u8]) -> String {
        let mut zip = zip_reader(bytes);
        let mut xml = String::new();
        zip.by_name("word/document.xml").unwrap().read_to_string(&mut xml).unwrap();
        xml
    }

    fn numbering_xml(bytes: &[u8]) -> String {
        let mut zip = zip_reader(bytes);
        let mut xml = String::new();
        zip.by_name("word/numbering.xml").unwrap().read_to_string(&mut xml).unwrap();
        xml
    }

    fn zip_reader(bytes: &[u8]) -> zip::ZipArchive<Cursor<Vec<u8>>> {
        zip::ZipArchive::new(Cursor::new(bytes.to_vec())).unwrap()
    }

    #[test]
    fn split_parts_are_joined_and_edits_win() {
        let mut second = text(2, 1, "paragraph", "phần hai.");
        second.edited = Some("phần hai đã sửa.".into());
        let records = records(&[text(1, 1, "paragraph", "Phần một."), second, text(3, 3, "paragraph", "Đoạn khác.")], false).unwrap();
        assert_eq!(records.len(), 2);
        assert!(matches!(&records[0], Record::Text { text, .. } if text == "Phần một. phần hai đã sửa."));
    }

    #[test]
    fn partial_export_must_be_explicit_and_marks_gaps() {
        let mut empty = text(2, 2, "paragraph", "x");
        empty.machine = None;
        let image = Block { id: 3, page: 2, kind: "unreadable".into(), fixed: true, group: 3, state: "unreadable".into(), ..Default::default() };
        let blocks = vec![text(1, 1, "heading", "Tiêu đề"), empty, image.clone()];
        assert!(records(&blocks, false).is_err());
        let md = String::from_utf8(markdown(&records(&blocks, true).unwrap(), &HashMap::new())).unwrap();
        assert!(md.contains("# Tiêu đề"));
        assert!(md.contains("[Chưa có bản dịch · trang 1]"));
        assert!(md.contains("[Vùng ảnh chưa có bản dịch · trang 2]"));
        let mut ignored = image;
        ignored.ignored = true;
        let blocks = vec![text(1, 1, "heading", "Tiêu đề"), ignored];
        assert_eq!(records(&blocks, false).unwrap().len(), 1);
    }

    #[test]
    fn tables_render_in_markdown_and_word() {
        let cell = |id: i64, row: i64, col: i64, value: &str| Block {
            id, page: 1, kind: "cell".into(), table: Some(1), row: Some(row), col: Some(col), group: id,
            source: value.into(), state: "translated".into(), machine: Some(value.into()), ..Default::default()
        };
        let blocks = vec![cell(1, 0, 0, "Mục"), cell(2, 0, 1, "Số"), cell(3, 1, 0, "Lọc | gió"), cell(4, 1, 1, "12")];
        let records = records(&blocks, false).unwrap();
        let md = String::from_utf8(markdown(&records, &HashMap::new())).unwrap();
        assert_eq!(md, "| Mục | Số |\n| --- | --- |\n| Lọc \\| gió | 12 |\n");
        let xml = document_xml(&word(&records, &HashMap::new()).unwrap());
        assert!(xml.contains("<w:tbl>"));
        assert!(xml.contains("Lọc | gió"));
    }

    fn tiny_png() -> Vec<u8> {
        // PNG 2×1 hợp lệ nhỏ nhất đủ để Word hiển thị.
        let mut buffer = Vec::new();
        image::ImageEncoder::write_image(
            image::codecs::png::PngEncoder::new(&mut buffer),
            &[255, 0, 0, 0, 0, 255],
            2,
            1,
            image::ExtendedColorType::Rgb8,
        )
        .unwrap();
        buffer
    }

    #[test]
    fn image_regions_become_pictures_and_do_not_block_export() {
        let image = Block {
            id: 5, page: 1, kind: "unreadable".into(), fixed: true, group: 5, state: "unreadable".into(),
            layout: crate::model::Layout { bbox: Some([0.0, 0.0, 936.0, 300.0]), ..Default::default() },
            ..Default::default()
        };
        let blocks = vec![text(1, 1, "paragraph", "Trước hình."), image];
        let records = records(&blocks, false).expect("vùng ảnh không bắt xác nhận xuất một phần");
        assert!(matches!(records[1], Record::Image { id: 5, width, .. } if width == 936.0));
        let png = tiny_png();
        assert_eq!(png_size(&png), Some((2, 1)));
        let bytes = word(&records, &HashMap::from([(5, png)])).unwrap();
        let xml = document_xml(&bytes);
        assert!(xml.contains("<pic:pic"), "có hình trong Word");
        // Hình rộng 936pt được thu về 468pt (vùng chữ) = 5 943 600 EMU, giữ tỉ lệ.
        assert!(xml.contains("cx=\"5943600\"") && xml.contains("cy=\"1905000\""), "{}", &xml[..xml.len().min(3000)]);
        let mut zip = zip_reader(&bytes);
        assert!((0..zip.len()).any(|i| zip.by_index(i).unwrap().name().starts_with("word/media/")));
        // Không có hình (ví dụ thiếu Python) → ghi chú vị trí, vẫn xuất được.
        assert!(document_xml(&word(&records, &HashMap::new()).unwrap()).contains("[Hình ảnh · trang 1]"));
        let md = String::from_utf8(markdown(&records, &HashMap::from([(5, "tai lieu-images/trang-1-5.png".to_string())]))).unwrap();
        assert!(md.contains("![Hình trang 1](tai%20lieu-images/trang-1-5.png)"));
    }

    #[test]
    fn tables_keep_column_widths_merged_cells_and_header_fill() {
        let cell = |id: i64, row: i64, col: i64, value: &str, bbox: Option<[f64; 4]>| Block {
            id, page: 1, kind: "cell".into(), table: Some(1), row: Some(row), col: Some(col), group: id,
            source: value.into(), state: "translated".into(), machine: Some(value.into()), fixed: value.is_empty(),
            layout: crate::model::Layout { bbox, ..Default::default() },
            ..Default::default()
        };
        // Cột rộng 300 / 100 / 100 pt; hàng đầu là một ô gộp ngang cả ba cột.
        let blocks = vec![
            cell(1, 0, 0, "Tiêu đề bảng", Some([50.0, 700.0, 550.0, 720.0])),
            cell(2, 0, 1, "", None),
            cell(3, 0, 2, "", None),
            cell(4, 1, 0, "Bộ lọc", Some([50.0, 680.0, 350.0, 700.0])),
            cell(5, 1, 1, "12", Some([350.0, 680.0, 450.0, 700.0])),
            cell(6, 1, 2, "RF-017", Some([450.0, 680.0, 550.0, 700.0])),
        ];
        let records = records(&blocks, false).unwrap();
        let Record::Table { widths, spans, .. } = &records[0] else { panic!("cần bảng") };
        assert_eq!(widths, &vec![5616, 1872, 1872]);
        assert_eq!(spans, &vec![vec![3, 0, 0], vec![1, 1, 1]]);
        let xml = document_xml(&word(&records, &HashMap::new()).unwrap());
        assert!(xml.contains("<w:gridSpan w:val=\"3\""), "gộp ô");
        assert!(xml.contains("w:fill=\"E8F1E8\""), "nền hàng tiêu đề");
        assert!(xml.contains("<w:gridCol w:w=\"5616\""), "độ rộng cột theo bản gốc");
    }

    #[test]
    fn word_keeps_page_breaks_heading_levels_and_bold() {
        let mut h1 = text(1, 1, "heading", "Chương 1");
        h1.layout.level = 1;
        let mut strong = text(2, 2, "paragraph", "Cảnh báo quan trọng.");
        strong.layout.bold = true;
        let mut next_page = text(3, 3, "heading", "Mục phụ");
        next_page.page = 2;
        next_page.layout.level = 2;
        let records = records(&[h1, strong, next_page], false).unwrap();
        let xml = document_xml(&word(&records, &HashMap::new()).unwrap());
        assert!(xml.contains("w:val=\"Heading1\"") && xml.contains("w:val=\"Heading2\""));
        assert_eq!(xml.matches("w:type=\"page\"").count(), 1);
        assert!(xml.contains("<w:b />") || xml.contains("<w:b/>"));
        let md = String::from_utf8(markdown(&records, &HashMap::new())).unwrap();
        assert_eq!(md, "# Chương 1\n\n**Cảnh báo quan trọng.**\n\n## Mục phụ\n");
    }

    #[test]
    fn word_numbering_keeps_skipped_numbers_and_suffix() {
        let blocks: Vec<Block> = ["3.", "4.", "6)", "7)"]
            .iter()
            .enumerate()
            .map(|(i, m)| {
                let mut b = text(i as i64 + 1, i as i64 + 1, "numbered", &format!("Mục {m}"));
                b.marker = Some(m.to_string());
                b
            })
            .collect();
        let bytes = word(&records(&blocks, false).unwrap(), &HashMap::new()).unwrap();
        let document = document_xml(&bytes);
        let ids: Vec<&str> = document.match_indices("<w:numId w:val=\"").map(|(i, _)| &document[i + 16..i + 17]).collect();
        assert_eq!(ids.len(), 4);
        assert_eq!(ids[0], ids[1]);
        assert_eq!(ids[2], ids[3]);
        assert_ne!(ids[1], ids[2]);
        let numbering = numbering_xml(&bytes);
        assert!(numbering.contains("w:val=\"%1.\""));
        assert!(numbering.contains("w:val=\"%1)\""));
        assert!(numbering.contains("<w:startOverride w:val=\"3\""));
        assert!(numbering.contains("<w:startOverride w:val=\"6\""));
    }

    #[test]
    fn inline_formatting_fonts_and_alignment_reach_word_and_markdown() {
        let mut body = text(1, 1, "paragraph", "Nghe **con người** và *gió rợn người*.");
        body.layout.align = "justify".into();
        let mut script = text(2, 2, "paragraph", "Tiếng CÒI XE vang lên.");
        script.layout.font = "mono".into();
        let caption = text(3, 3, "caption", "Cặp song sinh, 2004");
        let records = records(&[body, script, caption], false).unwrap();
        let xml = document_xml(&word(&records, &HashMap::new()).unwrap());
        let bold_runs = xml.split("<w:r>").filter(|r| r.contains("<w:b />") && r.contains("con người")).count();
        assert_eq!(bold_runs, 1, "chỉ cụm đậm được in đậm");
        assert!(xml.split("<w:r>").any(|r| r.contains("<w:i />") && r.contains("gió rợn người")));
        assert!(!xml.contains("**"), "dấu ** không lọt vào Word");
        assert!(xml.contains("w:val=\"both\""), "căn đều hai bên");
        assert!(xml.contains("Courier New"));
        let md = String::from_utf8(markdown(&records, &HashMap::new())).unwrap();
        assert_eq!(md, "Nghe **con người** và *gió rợn người*.\n\n`Tiếng CÒI XE vang lên.`\n\n*Cặp song sinh, 2004*\n");
    }
}
