use serde::{Deserialize, Serialize};

pub const QUEUED: &str = "queued";
pub const READING: &str = "reading";
pub const TRANSLATING: &str = "translating";
/// Đã đọc PDF, ước tính chi phí vượt ngưỡng: chờ người dùng bấm "Bắt đầu dịch".
pub const AWAITING: &str = "awaiting";
pub const READY: &str = "ready";
pub const PARTIAL: &str = "partial";
pub const ERROR: &str = "error";
pub const DEFAULT_PROJECT: &str = "default";

pub fn is_active(status: &str) -> bool {
    matches!(status, QUEUED | READING | TRANSLATING)
}

pub fn language_name(code: &str) -> Option<&'static str> {
    match code {
        "en" => Some("English"),
        "vi" => Some("Vietnamese"),
        _ => None,
    }
}

/// Hình chữ nhật trong hệ tọa độ PDF (gốc dưới-trái, đơn vị point): [x0, y0, x1, y1].
pub type Rect = [f64; 4];

/// Khoảng ký tự [đầu, cuối) tính theo đơn vị UTF-16 — dùng trực tiếp được trong JavaScript.
pub type Span = [u32; 2];

/// Một câu trong văn bản gốc của khối, kèm các khung (mỗi dòng một khung) trên trang PDF.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Sentence {
    pub start: u32,
    pub end: u32,
    pub rects: Vec<Rect>,
}

/// Đoạn chữ đậm/nghiêng bên trong văn bản gốc: [đầu, cuối) theo UTF-16.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Mark {
    pub start: u32,
    pub end: u32,
    pub bold: bool,
    pub italic: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Layout {
    pub bbox: Option<Rect>,
    pub bold: bool,
    pub italic: bool,
    /// Cấp tiêu đề: 1 hoặc 2.
    pub level: u8,
    pub sentences: Vec<Sentence>,
    /// Đậm/nghiêng giữa câu (khi cả khối cùng kiểu thì dùng `bold`/`italic`, không có mark).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub marks: Vec<Mark>,
    /// Kiểu chữ của bản gốc: "serif", "sans", "mono" hoặc "" (không rõ).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub font: String,
    /// Căn lề: "justify", "center", "right" hoặc "" (trái).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub align: String,
    /// Khối này bắt đầu bằng phần sau của câu bị cắt khi sang trang; câu đó được dịch cùng khối trước.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub cont: bool,
    /// Phần sau (có thẻ đậm/nghiêng) của câu cuối khối này, nằm ở đầu trang sau; gửi dịch kèm câu cuối.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub carry: String,
    /// Bị bỏ qua vì nằm trong vùng bỏ qua (đầu trang, chân trang…) do người dùng vẽ; bỏ vùng thì khối trở lại.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub skip: bool,
}

/// Vùng bỏ qua trên trang: khối nằm phần lớn trong vùng không dịch, không xuất. `page = None`: mọi trang.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct SkipRegion {
    pub page: Option<i64>,
    pub rect: Rect,
}

impl SkipRegion {
    /// Vùng phủ ít nhất 60% khung khối (cùng trang, hoặc vùng áp dụng mọi trang).
    pub fn covers(&self, page: i64, bbox: &Rect) -> bool {
        if self.page.is_some_and(|p| p != page) {
            return false;
        }
        let r = &self.rect;
        let (x0, y0) = (r[0].min(r[2]), r[1].min(r[3]));
        let (x1, y1) = (r[0].max(r[2]), r[1].max(r[3]));
        let width = (x1.min(bbox[2]) - x0.max(bbox[0])).max(0.0);
        let height = (y1.min(bbox[3]) - y0.max(bbox[1])).max(0.0);
        let area = ((bbox[2] - bbox[0]) * (bbox[3] - bbox[1])).max(1e-6);
        width * height / area >= 0.6
    }
}

/// Một khối nội dung trích từ PDF. Các khối cùng `group` là các phần của cùng một
/// đoạn/mục/ô bị chia nhỏ để dịch; khi xuất sẽ được ghép lại.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Block {
    pub id: i64,
    pub page: i64,
    pub kind: String,
    pub source: String,
    pub fixed: bool,
    pub table: Option<i64>,
    pub row: Option<i64>,
    pub col: Option<i64>,
    pub marker: Option<String>,
    pub context: String,
    pub group: i64,
    pub state: String,
    pub machine: Option<String>,
    pub edited: Option<String>,
    pub revision: i64,
    pub warning: String,
    pub retry_error: String,
    pub retrying: bool,
    pub candidate: Option<String>,
    pub ignored: bool,
    pub layout: Layout,
    /// Vị trí từng câu dịch trong bản đang dùng, theo thứ tự `layout.sentences`.
    /// None: chỉ đối chiếu được cả khối (ví dụ mô hình gộp câu).
    pub spans: Option<Vec<Span>>,
    pub candidate_spans: Option<Vec<Span>>,
}

impl Block {
    /// Khối chỉ gồm phần sau của câu từ trang trước: bản dịch nằm ở khối trước, khối này để trống.
    pub fn carried_only(&self) -> bool {
        self.layout.cont && self.layout.sentences.len() <= 1
    }

    /// Bản đang dùng: chỉnh sửa của người dùng nếu có, nếu không là bản dịch máy.
    pub fn current_text(&self) -> &str {
        match &self.edited {
            Some(value) => value,
            None => self.machine.as_deref().unwrap_or(""),
        }
    }

    /// Khối còn thiếu bản dịch. Vùng ảnh người dùng đã chọn bỏ qua không tính là thiếu.
    pub fn missing(&self) -> bool {
        if self.ignored {
            return false;
        }
        if self.kind == "unreadable" {
            return true;
        }
        if self.carried_only() {
            return false;
        }
        !self.fixed && self.current_text().trim().is_empty()
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Job {
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub source: String,
    pub target: String,
    pub created: String,
    pub status: String,
    pub pages: i64,
    pub error: String,
    pub tokens_in: i64,
    pub tokens_out: i64,
    pub cost: f64,
    pub estimate: f64,
    pub blocks: Vec<Block>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct JobSummary {
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub source: String,
    pub target: String,
    pub created: String,
    pub status: String,
    pub pages: i64,
    pub error: String,
    pub cost: f64,
    pub estimate: f64,
    pub total: i64,
    pub done: i64,
    pub attention: i64,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: String,
    pub name: String,
    pub created: String,
    pub document_count: i64,
}

/// Cài đặt. Giá mặc định là giá giờ cao điểm của deepseek-flash (USD / 1 triệu token);
/// ngoài giờ cao điểm DeepSeek tính một nửa, nên chi phí thực thường thấp hơn số hiển thị.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub api_base: String,
    pub model: String,
    pub timeout_secs: u64,
    pub concurrency: usize,
    pub price_input: f64,
    pub price_cached: f64,
    pub price_output: f64,
    /// Ước tính vượt mức này thì chờ người dùng xác nhận trước khi dịch.
    pub confirm_above_usd: f64,
    /// Chi phí tối đa cho một tài liệu; chạm mức thì dừng.
    pub max_usd_per_doc: f64,
    /// Đường dẫn python.exe dùng cho bộ đọc PDF. Để trống thì app tự tìm.
    pub python: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            api_base: "https://api.deepseek.com".into(),
            model: "deepseek-flash".into(),
            timeout_secs: 180,
            concurrency: 4,
            price_input: 0.30,
            price_cached: 0.006,
            price_output: 1.20,
            confirm_above_usd: 0.50,
            max_usd_per_doc: 3.00,
            python: String::new(),
        }
    }
}

impl Settings {
    pub fn cost(&self, usage: &Usage) -> f64 {
        (usage.cached as f64 * self.price_cached + usage.uncached as f64 * self.price_input + usage.output as f64 * self.price_output)
            / 1_000_000.0
    }
}

#[derive(Serialize, Clone, Copy, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    pub cached: i64,
    pub uncached: i64,
    pub output: i64,
}

#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Health {
    pub key_set: bool,
    pub connected: bool,
    pub key_valid: bool,
    pub balance: String,
    pub model: String,
    pub message: String,
}

/// Một từ trên trang. Bộ đọc PDF gửi dạng mảng [chữ, x0, y0, x1, y1, kiểu, khung phần sau];
/// kiểu là "b", "i", "bi" hoặc ""; khung phần sau có khi từ bị ngắt bằng gạch nối xuống dòng dưới.
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(from = "RawWord")]
pub struct Word {
    pub text: String,
    pub rect: Rect,
    pub bold: bool,
    pub italic: bool,
    pub extra: Option<Rect>,
    /// Dính liền từ trước, không có dấu cách (ví dụ chữ nghiêng rồi dấu ngoặc khác phông).
    pub glue: bool,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RawWord {
    Glued(String, f64, f64, f64, f64, String, Option<Rect>, bool),
    Full(String, f64, f64, f64, f64, String, Option<Rect>),
    Styled(String, f64, f64, f64, f64, String),
    Plain(String, f64, f64, f64, f64),
}

impl From<RawWord> for Word {
    fn from(raw: RawWord) -> Word {
        let (text, rect, style, extra, glue) = match raw {
            RawWord::Glued(t, a, b, c, d, s, e, g) => (t, [a, b, c, d], s, e, g),
            RawWord::Full(t, a, b, c, d, s, e) => (t, [a, b, c, d], s, e, false),
            RawWord::Styled(t, a, b, c, d, s) => (t, [a, b, c, d], s, None, false),
            RawWord::Plain(t, a, b, c, d) => (t, [a, b, c, d], String::new(), None, false),
        };
        Word { text, rect, bold: style.contains('b'), italic: style.contains('i'), extra, glue }
    }
}

impl Word {
    pub fn new(text: &str, rect: Rect) -> Word {
        Word { text: text.into(), rect, bold: false, italic: false, extra: None, glue: false }
    }
}

/// Bản ghi do bộ đọc PDF (sidecar) trả về, trước khi chia câu/khối.
#[derive(Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Record {
    pub page: i64,
    pub kind: String,
    pub source: String,
    pub fixed: bool,
    pub table: Option<i64>,
    pub row: Option<i64>,
    pub col: Option<i64>,
    pub marker: Option<String>,
    pub context: String,
    pub bbox: Option<Rect>,
    /// Các từ theo thứ tự đọc; nối bằng một dấu cách (bỏ dấu cách trước từ `glue`) sẽ ra `source`.
    pub words: Option<Vec<Word>>,
    pub bold: bool,
    pub italic: bool,
    pub level: u8,
    pub font: String,
    pub align: String,
    /// Khối đầu trang nối tiếp câu chưa hết ở cuối trang trước.
    pub continues: bool,
}

#[derive(Deserialize, Clone, Debug)]
pub struct Extracted {
    pub pages: i64,
    pub records: Vec<Record>,
}
