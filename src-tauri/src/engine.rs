//! Bộ máy xử lý: hàng đợi tài liệu (tokio), dịch song song theo lô qua API,
//! căn câu nguồn ↔ câu dịch, theo dõi chi phí và báo thay đổi cho giao diện.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, RwLock};

use tokio::sync::mpsc;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::db::{Db, MAX_PDF};
use crate::error::{missing_block, AppError, Result};
use crate::export;
use crate::glossary::Guide;
use crate::termbase::{self, Matcher};
use crate::llm::{Context, Llm, TranslateError, Unit};
use crate::model::*;
use crate::secrets;
use crate::segment::{build_blocks, join_translations, utf16_len, valid_spans};
use crate::sidecar::{self, PythonCmd, SidecarError};
use crate::format;
use crate::text::{anchor_warning, token_weight};

const BATCH_TOKENS: usize = 2400;
const BATCH_UNITS: usize = 60;
const PROMPT_TOKENS: usize = 400;

/// Kết quả xuất: số hình đã chèn và số vùng ảnh không cắt được.
#[derive(serde::Serialize, Debug, Clone, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ExportReport {
    pub images: usize,
    pub missing_images: usize,
    /// PDF giữ bố cục: số khối phải co chữ và các khối vẫn không vừa khung.
    pub shrunk: usize,
    pub overflow: Vec<sidecar::Overflow>,
}

/// Tóm tắt bản xem trước khi nhập tệp thuật ngữ (gửi cho giao diện; danh sách đầy đủ giữ ở engine).
#[derive(serde::Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ImportSummary {
    pub file: String,
    pub format: String,
    pub delimiter: String,
    pub lines: usize,
    pub total: usize,
    pub split: usize,
    pub review: usize,
    pub common: usize,
    pub duplicates: usize,
    pub problems: Vec<crate::termimport::ImportProblem>,
    pub problem_count: usize,
    /// Tối đa 500 mục đầu, ưu tiên các mục cần xem lại.
    pub sample: Vec<crate::termbase::Term>,
}

/// Kết quả kiểm tra thuật ngữ của một tài liệu (không gọi API).
#[derive(serde::Serialize, Debug, Clone, Copy, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct TermCheck {
    /// Số đoạn chưa theo bộ thuật ngữ.
    pub flagged: usize,
    /// Trong đó số đoạn dịch máy (chưa sửa tay) có thể dịch lại.
    pub retranslatable: usize,
    pub estimate: f64,
}

fn term_warning(warning: &str) -> bool {
    warning.contains("Chưa dùng đúng thuật ngữ") || warning.contains("Dùng cách dịch đã loại")
}

/// Kết quả đọc lại PDF (chưa áp dụng hoặc đã áp dụng).
#[derive(serde::Serialize, Debug, Clone, Copy, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct RereadPlan {
    /// Khối giữ nguyên bản dịch cũ.
    pub kept: usize,
    /// Khối cần dịch (lại).
    pub retranslate: usize,
    /// Khối đã sửa tay mà nội dung gốc thay đổi: chỉnh sửa không giữ được.
    pub lost_edits: usize,
    pub estimate: f64,
}

/// Áp các vùng bỏ qua lên khối: khối trong vùng → bỏ qua (đánh dấu `skip`); khối `skip` không còn trong vùng nào → trở lại.
/// Khối người dùng tự bỏ qua (ảnh đã xem) giữ nguyên. Trả về id các khối đã đổi.
pub fn apply_skip(blocks: &mut [Block], regions: &[crate::model::SkipRegion]) -> Vec<i64> {
    let mut changed = Vec::new();
    for block in blocks.iter_mut() {
        let Some(bbox) = block.layout.bbox else { continue };
        let inside = regions.iter().any(|r| r.covers(block.page, &bbox));
        if inside && !block.ignored {
            block.ignored = true;
            block.layout.skip = true;
            changed.push(block.id);
        } else if !inside && block.layout.skip {
            block.ignored = false;
            block.layout.skip = false;
            changed.push(block.id);
        }
    }
    changed
}

/// Kết quả đổi vùng bỏ qua.
#[derive(serde::Serialize, Debug, Clone, Copy, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct SkipResult {
    /// Số khối đang bị bỏ qua do vùng.
    pub skipped: usize,
    /// Số khối trở lại nhưng chưa có bản dịch (cần bấm Tiếp tục dịch).
    pub untranslated: usize,
}

fn normalized(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Ghép bản dịch cũ vào các khối mới đọc lại. Khối có cùng trang và cùng văn bản gốc giữ bản dịch;
/// riêng khối nay có đậm/nghiêng giữa câu mà bản dịch máy cũ chưa có thì dịch lại để lấy định dạng.
/// Chỉnh sửa tay luôn được giữ khi văn bản gốc không đổi.
pub fn merge_reread(old: &[Block], mut new: Vec<Block>) -> (Vec<Block>, RereadPlan) {
    let mut pool: HashMap<(i64, bool, String), VecDeque<usize>> = HashMap::new();
    for (i, block) in old.iter().enumerate() {
        let image = block.kind == "unreadable";
        let key = (block.page, image, if image { String::new() } else { normalized(&block.source) });
        pool.entry(key).or_default().push_back(i);
    }
    let mut used = vec![false; old.len()];
    let mut plan = RereadPlan::default();
    for block in new.iter_mut() {
        let image = block.kind == "unreadable";
        let key = (block.page, image, if image { String::new() } else { normalized(&block.source) });
        let found = pool.get_mut(&key).and_then(VecDeque::pop_front);
        if let Some(i) = found {
            used[i] = true;
        }
        let previous = found.map(|i| &old[i]);
        if image {
            block.ignored |= previous.is_some_and(|o| o.ignored && !o.layout.skip);
            continue;
        }
        if block.carried_only() {
            continue;
        }
        if block.fixed {
            continue;
        }
        let sentences = block.layout.sentences.len();
        match previous {
            Some(o) if o.edited.as_deref().is_some_and(|e| !e.trim().is_empty()) => {
                block.machine = o.machine.clone();
                block.edited = o.edited.clone();
                block.revision = o.revision;
                block.spans = valid_spans(o.spans.clone(), sentences, o.current_text());
                block.state = o.state.clone();
                block.warning = o.warning.clone();
                plan.kept += 1;
            }
            Some(o) if o.state == "translated"
                && o.machine.is_some()
                && o.layout.cont == block.layout.cont
                && o.layout.carry == block.layout.carry
                && (block.layout.marks.is_empty() || o.machine.as_deref().is_some_and(|m| m.contains('*'))) =>
            {
                block.machine = o.machine.clone();
                block.spans = valid_spans(o.spans.clone(), sentences, o.current_text());
                block.state = o.state.clone();
                block.warning = o.warning.clone();
                plan.kept += 1;
            }
            _ => plan.retranslate += 1,
        }
    }
    plan.lost_edits = old
        .iter()
        .zip(&used)
        .filter(|(b, used)| !**used && b.kind != "unreadable" && b.edited.as_deref().is_some_and(|e| !e.trim().is_empty()))
        .count();
    (new, plan)
}

/// Kênh báo thay đổi cho giao diện (Tauri event); tách ra để test được không cần cửa sổ.
pub trait Notify: Send + Sync {
    fn job_changed(&self, job_id: &str);
}

enum Task {
    Process(String),
    Retry(String, i64),
}

/// Một lô gửi đi. `whole`: gửi cả khối thành một đoạn (dự phòng khi mô hình gộp câu).
struct Batch {
    blocks: Vec<Block>,
    whole: bool,
}

pub struct Engine {
    pub db: Arc<Db>,
    settings: RwLock<Settings>,
    api_key: RwLock<Option<String>>,
    notify: Arc<dyn Notify>,
    sidecar_script: PathBuf,
    python: tokio::sync::Mutex<Option<PythonCmd>>,
    tx: mpsc::UnboundedSender<Task>,
    cancel: CancellationToken,
    #[cfg_attr(not(test), allow(dead_code))]
    fast_retry: AtomicBool,
    /// Kết quả đọc lại đang chờ người dùng xác nhận: job → (số trang, khối mới chưa ghép bản dịch).
    rereads: std::sync::Mutex<HashMap<String, (i64, Vec<Block>)>>,
    /// Bản xem trước của lần nhập tệp thuật ngữ gần nhất, chờ người dùng xác nhận.
    pending_import: std::sync::Mutex<Option<(String, crate::termimport::ImportPreview)>>,
    /// Khối cần dịch gọn lại (không vừa khung khi xuất PDF): job → id khối. Gửi kèm lượt dịch kế tiếp rồi bỏ.
    concise: std::sync::Mutex<HashMap<String, std::collections::HashSet<i64>>>,
}

/// Văn bản gửi đi của từng câu (hoặc cả khối), kèm thẻ <b>/<i> cho đoạn đậm/nghiêng.
/// Câu bị cắt khi sang trang: câu cuối mang thêm phần sau (`carry`); khối sau bỏ câu đầu (đã dịch ở khối trước).
fn unit_texts(block: &Block, whole: bool) -> Vec<(String, String)> {
    let marks = &block.layout.marks;
    let sentences = &block.layout.sentences;
    let with_carry = |mut text: String| {
        if !block.layout.carry.is_empty() {
            text.push(' ');
            text.push_str(&block.layout.carry);
        }
        text
    };
    let skip = usize::from(block.layout.cont);
    if whole || sentences.is_empty() {
        let start = match (block.layout.cont, sentences.get(1)) {
            (false, _) => 0,
            (true, Some(second)) => second.start,
            (true, None) => return Vec::new(),
        };
        return vec![(block.id.to_string(), with_carry(format::tagged(&block.source, start, utf16_len(&block.source), marks)))];
    }
    let last = sentences.len() - 1;
    sentences
        .iter()
        .enumerate()
        .skip(skip)
        .map(|(i, s)| {
            let text = format::tagged(&block.source, s.start, s.end, marks);
            (format!("{}.{i}", block.id), if i == last { with_carry(text) } else { text })
        })
        .collect()
}

fn units_of(block: &Block, whole: bool) -> Vec<Unit> {
    unit_texts(block, whole).into_iter().map(|(id, text)| Unit { id, text }).collect()
}

/// Kết quả ghép của một khối: văn bản (đậm/nghiêng dạng **/*), vị trí câu, và cờ mất định dạng.
type Collected = (String, Option<Vec<Span>>, bool);

/// Ghép kết quả của một khối. Dịch cả khối thì chỉ giữ vị trí câu khi khối có đúng một câu.
fn collect(block: &Block, results: &HashMap<String, String>, whole: bool) -> Option<Collected> {
    if block.carried_only() {
        return Some((String::new(), Some(vec![[0, 0]]), false));
    }
    let mut lost = false;
    let mut parts = Vec::new();
    for (id, sent) in unit_texts(block, whole) {
        let (text, part_lost) = format::untag(&sent, results.get(&id)?);
        lost |= part_lost;
        parts.push(text);
    }
    if whole || block.layout.sentences.is_empty() {
        let text = parts.remove(0);
        let spans = (block.layout.sentences.len() == 1).then(|| vec![[0, utf16_len(&text)]]);
        return Some((text, spans, lost));
    }
    if block.layout.cont {
        // Câu đầu (phần sau của câu từ trang trước) có bản dịch trống: vị trí [0, 0].
        let (text, mut spans) = join_translations(&parts);
        spans.insert(0, [0, 0]);
        return Some((text, Some(spans), lost));
    }
    let (text, spans) = join_translations(&parts);
    Some((text, Some(spans), lost))
}

const FORMAT_LOST: &str = "Mô hình đặt sai chỗ chữ đậm/nghiêng nên định dạng của câu đã bị bỏ; kiểm tra và thêm lại nếu cần.";

/// Cảnh báo cho một bản dịch: số liệu/mã bị đổi và thuật ngữ dùng chưa đúng.
fn warnings(source_text: &str, target_text: &str, terms: &Matcher) -> String {
    let target_text = format::plain(target_text);
    termbase::combine(&[anchor_warning(source_text, &target_text), terms.warning(source_text, &target_text)])
}

fn set_machine(block: &mut Block, (text, spans, lost): Collected, terms: &Matcher) {
    if block.edited.as_deref().is_some_and(|e| e.trim().is_empty()) {
        block.edited = None;
    }
    block.state = "translated".into();
    block.machine = Some(text);
    block.spans = spans;
    block.retry_error.clear();
    block.warning = warnings(&block.source, block.current_text(), terms);
    if lost && block.edited.is_none() {
        block.warning = termbase::combine(&[FORMAT_LOST.to_string(), std::mem::take(&mut block.warning)]);
    }
}

/// Bối cảnh gửi kèm một lô: hướng dẫn của dự án + thuật ngữ xuất hiện trong lô.
fn context_for(guide: &Guide, terms: &Matcher, units: &[Unit]) -> Context {
    Context {
        instructions: guide.instructions.clone(),
        glossary: terms.relevant(units.iter().map(|u| u.text.as_str()), 200),
        concise: Vec::new(),
    }
}

/// Id khối của một đơn vị dịch ("<khối>.<câu>" hoặc "<khối>").
fn unit_block(unit: &Unit) -> Option<i64> {
    unit.id.split('.').next()?.parse().ok()
}

fn plan_batches(blocks: Vec<Block>) -> VecDeque<Batch> {
    let mut output = VecDeque::new();
    let mut current: Vec<Block> = Vec::new();
    let (mut tokens, mut units) = (0, 0);
    for block in blocks {
        let block_units = block.layout.sentences.len().max(1);
        let weight = token_weight(&block.source) + 8 * block_units;
        if let Some(last) = current.last() {
            if tokens + weight > BATCH_TOKENS || units + block_units > BATCH_UNITS || last.page != block.page {
                output.push_back(Batch { blocks: std::mem::take(&mut current), whole: false });
                tokens = 0;
                units = 0;
            }
        }
        tokens += weight;
        units += block_units;
        current.push(block);
    }
    if !current.is_empty() {
        output.push_back(Batch { blocks: current, whole: false });
    }
    output
}

fn settings_path(dir: &Path) -> PathBuf {
    dir.join("settings.json")
}

fn load_settings(dir: &Path) -> Settings {
    std::fs::read(settings_path(dir)).ok().and_then(|data| serde_json::from_slice(&data).ok()).unwrap_or_default()
}

/// Ghi tệp qua tệp tạm cùng thư mục rồi đổi tên: tệp đích không bao giờ bị ghi dở.
pub fn write_atomic(path: &Path, content: &[u8]) -> Result<()> {
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let temporary = parent.join(format!(".ban-dich-{}.tmp", Uuid::new_v4().simple()));
    let result = std::fs::write(&temporary, content).and_then(|_| std::fs::rename(&temporary, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result.map_err(|e| match e.kind() {
        std::io::ErrorKind::PermissionDenied => {
            AppError::Other("Không ghi được tệp. Nếu tệp đang mở trong Word, hãy đóng lại rồi thử lại.".into())
        }
        _ => AppError::Io(e),
    })
}

impl Engine {
    pub fn start(data_dir: &Path, sidecar_script: PathBuf, notify: Arc<dyn Notify>, api_key: Option<String>) -> Result<Arc<Engine>> {
        let db = Arc::new(Db::open(data_dir)?);
        let (tx, rx) = mpsc::unbounded_channel();
        let engine = Arc::new(Engine {
            db,
            settings: RwLock::new(load_settings(data_dir)),
            api_key: RwLock::new(api_key),
            notify,
            sidecar_script,
            python: tokio::sync::Mutex::new(None),
            tx,
            cancel: CancellationToken::new(),
            fast_retry: AtomicBool::new(false),
            rereads: std::sync::Mutex::new(HashMap::new()),
            pending_import: std::sync::Mutex::new(None),
            concise: std::sync::Mutex::new(HashMap::new()),
        });
        for job_id in engine.db.recover()? {
            engine.enqueue(Task::Process(job_id));
        }
        tauri::async_runtime::spawn(engine.clone().run(rx));
        Ok(engine)
    }

    /// Dừng ngay mọi việc đang chạy (lệnh gọi API, tiến trình đọc PDF). Không chờ.
    pub fn shutdown(&self) {
        self.cancel.cancel();
    }

    fn enqueue(&self, task: Task) {
        let _ = self.tx.send(task);
    }

    fn changed(&self, job_id: &str) {
        self.notify.job_changed(job_id);
    }

    fn llm(&self) -> Llm {
        let llm = Llm::new(&self.settings(), self.api_key.read().unwrap_or_else(|e| e.into_inner()).clone());
        #[cfg(test)]
        let llm = if self.fast_retry.load(std::sync::atomic::Ordering::Relaxed) { llm.with_retry_delay(std::time::Duration::from_millis(10)) } else { llm };
        llm
    }

    // ---------- Cài đặt ----------

    pub fn settings(&self) -> Settings {
        self.settings.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub async fn save_settings(&self, value: Settings) -> Result<Settings> {
        if value.api_base.trim().is_empty() || value.model.trim().is_empty() {
            return Err(AppError::Invalid("Cần nhập địa chỉ API và tên model.".into()));
        }
        if !(30..=3600).contains(&value.timeout_secs) {
            return Err(AppError::Invalid("Thời gian chờ phải từ 30 đến 3600 giây.".into()));
        }
        if !(1..=16).contains(&value.concurrency) {
            return Err(AppError::Invalid("Số lô chạy song song phải từ 1 đến 16.".into()));
        }
        if [value.price_input, value.price_cached, value.price_output, value.confirm_above_usd, value.max_usd_per_doc]
            .iter()
            .any(|v| !v.is_finite() || *v < 0.0)
        {
            return Err(AppError::Invalid("Giá và hạn mức phải là số không âm.".into()));
        }
        let data = serde_json::to_vec_pretty(&value).map_err(|e| AppError::Other(e.to_string()))?;
        write_atomic(&settings_path(self.db.dir()), &data)?;
        *self.settings.write().unwrap_or_else(|e| e.into_inner()) = value.clone();
        *self.python.lock().await = None;
        Ok(value)
    }

    pub fn has_api_key(&self) -> bool {
        self.api_key.read().unwrap_or_else(|e| e.into_inner()).is_some()
    }

    /// Lưu API key vào kho khóa của hệ điều hành (chuỗi rỗng: xóa).
    pub fn save_api_key(&self, key: &str) -> Result<()> {
        secrets::save(key)?;
        self.set_api_key(key);
        Ok(())
    }

    /// Chỉ đổi khóa trong bộ nhớ (dùng cho test và khi kho khóa không khả dụng).
    pub fn set_api_key(&self, key: &str) {
        let key = key.trim();
        *self.api_key.write().unwrap_or_else(|e| e.into_inner()) = (!key.is_empty()).then(|| key.to_string());
    }

    pub async fn health(&self) -> Health {
        self.llm().health().await
    }

    pub async fn python_status(&self) -> std::result::Result<String, String> {
        match self.python().await {
            Ok(cmd) => {
                let name = format!("{} {}", cmd.program.display(), cmd.args.join(" ")).trim().to_string();
                let layout = if sidecar::has_module(&cmd, "pymupdf").await {
                    "PyMuPDF: có — xuất được PDF giữ bố cục.".to_string()
                } else {
                    format!("Chưa có PyMuPDF (cần cho xuất PDF giữ bố cục). Cài bằng:\n  {name} -m pip install pymupdf")
                };
                Ok(format!("{name}\n{layout}"))
            }
            // Đang ở trong Cài đặt: bỏ câu "chỉ định Python trong Cài đặt" cho khỏi thừa.
            Err(SidecarError::NoPython(m)) | Err(SidecarError::Failed(m)) => Err(m.replace(sidecar::SETTINGS_HINT, "")),
            Err(SidecarError::Cancelled) => Err("Đã dừng.".into()),
        }
    }

    async fn python(&self) -> std::result::Result<PythonCmd, SidecarError> {
        let mut cached = self.python.lock().await;
        if let Some(cmd) = cached.as_ref() {
            return Ok(cmd.clone());
        }
        let dir = self.sidecar_script.parent().unwrap_or(Path::new(".")).to_path_buf();
        let cmd = sidecar::discover(&self.settings().python, &dir).await?;
        *cached = Some(cmd.clone());
        Ok(cmd)
    }

    /// Ước tính chi phí (USD) để dịch các khối, tính theo giá chưa cache và hơi dư.
    pub fn estimate(&self, blocks: &[Block]) -> f64 {
        let settings = self.settings();
        let words: usize = blocks.iter().map(|b| token_weight(&b.source)).sum();
        let units: usize = blocks.iter().map(|b| b.layout.sentences.len().max(1)).sum();
        let batches = plan_batches(blocks.to_vec()).len();
        let input = words + units * 8 + batches * PROMPT_TOKENS;
        let output = words * 8 / 5 + units * 8;
        (input as f64 * settings.price_input + output as f64 * settings.price_output) / 1_000_000.0
    }

    // ---------- Thao tác của người dùng ----------

    pub fn import_pdf(&self, path: &Path, source: &str, target: &str, project_id: &str) -> Result<JobSummary> {
        use std::io::Read;
        if language_name(source).is_none() || language_name(target).is_none() || source == target {
            return Err(AppError::Invalid("Chọn hai ngôn ngữ khác nhau.".into()));
        }
        let mut data = Vec::new();
        std::fs::File::open(path)?.take(MAX_PDF as u64 + 1).read_to_end(&mut data)?;
        if data.len() > MAX_PDF {
            return Err(AppError::Invalid("Tệp PDF vượt quá 40 MB.".into()));
        }
        // Chuẩn PDF cho phép tối đa 1024 byte rác trước "%PDF-".
        if !data[..data.len().min(1024)].windows(5).any(|w| w == b"%PDF-") {
            return Err(AppError::Invalid("Tệp đã chọn không phải PDF hợp lệ.".into()));
        }
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "tai-lieu.pdf".into());
        let job = self.db.create_job(&name, source, target, &data, project_id)?;
        self.enqueue(Task::Process(job.id.clone()));
        self.changed(&job.id);
        Ok(job)
    }

    /// Tiếp tục dịch tài liệu bị gián đoạn, hoặc bắt đầu tài liệu đang chờ xác nhận chi phí.
    pub fn resume(&self, job_id: &str) -> Result<()> {
        let previous = self.db.transition(
            job_id,
            |status| {
                if is_active(status) {
                    Err(AppError::Conflict("Tài liệu này đang được xử lý.".into()))
                } else if ![ERROR, PARTIAL, AWAITING].contains(&status) {
                    Err(AppError::Conflict("Tài liệu không còn phần cần dịch tiếp.".into()))
                } else {
                    Ok(())
                }
            },
            QUEUED,
        )?;
        if previous == AWAITING {
            self.db.confirm(job_id)?;
        }
        self.enqueue(Task::Process(job_id.to_string()));
        self.changed(job_id);
        Ok(())
    }

    pub fn retry(&self, job_id: &str, block_id: i64) -> Result<Block> {
        let status = self.db.get_job(job_id)?.status;
        if is_active(&status) {
            return Err(AppError::Conflict("Hãy đợi lượt dịch hiện tại hoàn tất.".into()));
        }
        let block = self.db.update_block(job_id, block_id, |b| {
            if b.fixed || b.retrying {
                return Err(AppError::Conflict("Đoạn này không thể dịch lại lúc này.".into()));
            }
            b.retrying = true;
            b.retry_error.clear();
            Ok(())
        })?;
        self.enqueue(Task::Retry(job_id.to_string(), block_id));
        self.changed(job_id);
        Ok(block)
    }

    fn refresh_status(&self, job_id: &str) -> Result<()> {
        let status = self.db.get_job(job_id)?.status;
        if status == READY || status == PARTIAL {
            self.db.finish(job_id)?;
        }
        Ok(())
    }

    /// Lưu chỉnh sửa. `spans`: vị trí từng câu trong văn bản mới do giao diện tính khi người
    /// dùng gõ; không hợp lệ thì bỏ (vẫn đối chiếu được cả khối).
    pub fn edit(&self, job_id: &str, block_id: i64, value: &str, revision: i64, spans: Option<Vec<Span>>) -> Result<Block> {
        let (_, terms) = self.terms_for(job_id)?;
        let block = self.db.update_block(job_id, block_id, |b| {
            if b.kind == "unreadable" || b.fixed {
                return Err(AppError::Conflict("Khối này không sửa được.".into()));
            }
            if b.state == "pending" {
                return Err(AppError::Conflict("Đoạn này đang chờ dịch.".into()));
            }
            if b.revision != revision {
                return Err(AppError::Conflict("Đoạn đã đổi ở nơi khác. Bấm Tải lại để lấy bản mới nhất.".into()));
            }
            b.edited = Some(value.to_string());
            b.spans = valid_spans(spans, b.layout.sentences.len(), value);
            b.revision += 1;
            b.warning = warnings(&b.source, value, &terms);
            Ok(())
        })?;
        self.refresh_status(job_id)?;
        self.changed(job_id);
        Ok(block)
    }

    pub fn resolve_candidate(&self, job_id: &str, block_id: i64, revision: i64, apply: bool) -> Result<Block> {
        let (_, terms) = self.terms_for(job_id)?;
        let block = self.db.update_block(job_id, block_id, |b| {
            if b.revision != revision {
                return Err(AppError::Conflict("Đoạn đã thay đổi. Bấm Tải lại để lấy bản mới nhất.".into()));
            }
            let Some(value) = b.candidate.take() else {
                return Err(AppError::Conflict("Đoạn này chưa có bản dịch mới.".into()));
            };
            let spans = b.candidate_spans.take();
            if apply {
                b.warning = warnings(&b.source, &value, &terms);
                b.edited = Some(value);
                b.spans = spans;
                b.revision += 1;
            }
            Ok(())
        })?;
        self.refresh_status(job_id)?;
        self.changed(job_id);
        Ok(block)
    }

    /// Bỏ qua / khôi phục một vùng ảnh (logo, hình trang trí) để tài liệu được tính là đủ.
    pub fn set_ignored(&self, job_id: &str, block_id: i64, ignored: bool) -> Result<Block> {
        let block = self.db.update_block(job_id, block_id, |b| {
            if b.kind != "unreadable" {
                return Err(AppError::Conflict("Chỉ bỏ qua được vùng ảnh.".into()));
            }
            b.ignored = ignored;
            Ok(())
        })?;
        self.refresh_status(job_id)?;
        self.changed(job_id);
        Ok(block)
    }

    /// Xuất Word/Markdown. Vùng ảnh được cắt từ trang PDF gốc (cần Python) rồi chèn lại;
    /// không cắt được thì ghi chú vị trí hình. Markdown lưu hình vào thư mục "<tên>-images".
    pub async fn export(&self, job_id: &str, path: &Path, format: &str, partial: bool) -> Result<ExportReport> {
        let job = self.db.get_job(job_id)?;
        if is_active(&job.status) {
            return Err(AppError::Conflict("Hãy đợi lượt dịch đầu hoàn thành.".into()));
        }
        if format == "pdf" || format == "pdf-bilingual" {
            return self.export_pdf(&job, path, format == "pdf-bilingual").await;
        }
        let regions: Vec<(i64, i64, Rect)> = job
            .blocks
            .iter()
            .filter(|b| b.kind == "unreadable")
            .filter_map(|b| b.layout.bbox.map(|bbox| (b.id, b.page, bbox)))
            .collect();
        let mut images: HashMap<i64, Vec<u8>> = HashMap::new();
        if !regions.is_empty() {
            let scratch = self.db.dir().join(format!(".crops-{}", Uuid::new_v4().simple()));
            std::fs::create_dir_all(&scratch)?;
            if let Ok(python) = self.python().await {
                match sidecar::crop_images(&python, &self.sidecar_script, &self.db.source_path(job_id), &regions, &scratch, &self.cancel).await {
                    Ok(files) => {
                        for (id, file) in files {
                            if let Ok(bytes) = std::fs::read(&file) {
                                images.insert(id, bytes);
                            }
                        }
                    }
                    Err(e) => log::warn!("Không cắt được hình khi xuất: {e:?}"),
                }
            }
            let _ = std::fs::remove_dir_all(&scratch);
        }
        let report = ExportReport { images: images.len(), missing_images: regions.len() - images.len(), ..Default::default() };
        let (path, format) = (path.to_path_buf(), format.to_string());
        tauri::async_runtime::spawn_blocking(move || -> Result<()> {
            let mut links = HashMap::new();
            if format == "md" && !images.is_empty() {
                let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "ban-dich".into());
                let folder = format!("{stem}-images");
                let dir = path.with_file_name(&folder);
                std::fs::create_dir_all(&dir)?;
                for block in job.blocks.iter().filter(|b| images.contains_key(&b.id)) {
                    let name = format!("trang-{}-{}.png", block.page, block.id);
                    std::fs::write(dir.join(&name), &images[&block.id])?;
                    links.insert(block.id, format!("{folder}/{name}"));
                }
            }
            let content = export::render(&job, &format, partial, &images, &links)?;
            write_atomic(&path, &content)
        })
        .await
        .map_err(|e| AppError::Other(e.to_string()))??;
        Ok(report)
    }

    /// Xuất PDF giữ bố cục trang gốc: xóa chữ gốc trong khung từng khối (giữ ảnh, nét vẽ) và viết bản dịch vào đó.
    /// `bilingual`: mỗi trang gốc đi kèm ngay sau là trang dịch.
    async fn export_pdf(&self, job: &Job, path: &Path, bilingual: bool) -> Result<ExportReport> {
        let blocks: Vec<serde_json::Value> = job
            .blocks
            .iter()
            .filter(|b| b.kind != "unreadable" && !b.fixed && !b.ignored)
            .filter_map(|b| {
                let bbox = b.layout.bbox?;
                // Khối chỉ chứa phần câu từ trang trước: xóa chữ gốc, bản dịch đã nằm ở khối trước.
                let runs = if b.carried_only() { Vec::new() } else { format::runs(b.edited.as_deref().or(b.machine.as_deref())?) };
                Some(serde_json::json!({
                    "id": b.id, "page": b.page, "bbox": bbox, "runs": runs,
                    "font": b.layout.font, "align": b.layout.align, "bold": b.layout.bold, "italic": b.layout.italic,
                }))
            })
            .collect();
        let spec = serde_json::json!({"mode": if bilingual { "bilingual" } else { "replace" }, "minScale": 0.8, "blocks": blocks});
        let python = self.python().await.map_err(|e| match e {
            SidecarError::NoPython(m) | SidecarError::Failed(m) => AppError::Other(m),
            SidecarError::Cancelled => AppError::Other("Đã dừng.".into()),
        })?;
        let dir = self.sidecar_script.parent().unwrap_or(Path::new(".")).to_path_buf();
        match sidecar::layout_pdf(&python, &dir, &self.db.source_path(&job.id), path, &spec, &self.cancel).await {
            Ok(result) => Ok(ExportReport { shrunk: result.shrunk, overflow: result.overflow, ..Default::default() }),
            Err(SidecarError::Cancelled) => Err(AppError::Other("Đã dừng.".into())),
            Err(SidecarError::NoPython(m)) => {
                *self.python.lock().await = None;
                Err(AppError::Other(m))
            }
            Err(SidecarError::Failed(m)) => Err(AppError::Other(m)),
        }
    }

    /// Đọc lại PDF bằng bộ đọc mới (cấu trúc, đậm/nghiêng, kiểu chữ) và ghép bản dịch cũ vào.
    /// `apply = false`: chỉ tính kế hoạch (giữ bao nhiêu khối, dịch lại bao nhiêu, chi phí) để người dùng xác nhận.
    /// `apply = true`: áp dụng kế hoạch đã tính (hoặc tính lại nếu chưa có), rồi dịch các khối còn thiếu.
    pub async fn reread(&self, job_id: &str, apply: bool) -> Result<RereadPlan> {
        let cached = if apply { self.rereads.lock().unwrap().remove(job_id) } else { None };
        let (pages, fresh) = match cached {
            Some(value) => value,
            None => self.read_again(job_id).await?,
        };
        // Ghép với dữ liệu hiện tại (không dùng kết quả cũ) để không mất chỉnh sửa làm trong lúc chờ xác nhận.
        let job = self.db.get_job(job_id)?;
        let (mut blocks, mut plan) = merge_reread(&job.blocks, fresh.clone());
        apply_skip(&mut blocks, &self.db.skip_regions(job_id)?);
        let pending: Vec<Block> = blocks.iter().filter(|b| b.state == "pending" && b.kind != "unreadable" && b.missing()).cloned().collect();
        plan.retranslate = pending.len();
        plan.estimate = self.estimate(&pending);
        if !apply {
            self.rereads.lock().unwrap().insert(job_id.to_string(), (pages, fresh));
            return Ok(plan);
        }
        if is_active(&job.status) || job.blocks.iter().any(|b| b.retrying) {
            return Err(AppError::Conflict("Tài liệu đang được dịch; hãy đợi xong rồi đọc lại.".into()));
        }
        self.db.set_extracted(job_id, pages, &blocks)?;
        if plan.retranslate > 0 {
            self.db.confirm(job_id)?;
            self.db.set_status(job_id, QUEUED, "")?;
            self.enqueue(Task::Process(job_id.to_string()));
        } else {
            self.db.set_status(job_id, READY, "")?;
            self.db.finish(job_id)?;
        }
        self.changed(job_id);
        Ok(plan)
    }

    /// Chạy lại bộ đọc PDF, trả về (số trang, khối mới chưa có bản dịch).
    async fn read_again(&self, job_id: &str) -> Result<(i64, Vec<Block>)> {
        let job = self.db.get_job(job_id)?;
        if job.blocks.iter().any(|b| b.retrying) {
            return Err(AppError::Conflict("Hãy đợi lượt dịch lại khối hoàn tất.".into()));
        }
        let previous = self.db.transition(
            job_id,
            |status| if is_active(status) { Err(AppError::Conflict("Tài liệu đang được xử lý.".into())) } else { Ok(()) },
            READING,
        )?;
        self.changed(job_id);
        let outcome = match self.python().await {
            Ok(python) => sidecar::extract(&python, &self.sidecar_script, &self.db.source_path(job_id), &self.cancel).await,
            Err(e) => Err(e),
        };
        self.db.set_status(job_id, &previous, &job.error)?;
        self.changed(job_id);
        match outcome {
            Ok(value) => Ok((value.pages, build_blocks(&value.records))),
            Err(SidecarError::Cancelled) => Err(AppError::Other("Đã dừng đọc lại.".into())),
            Err(SidecarError::NoPython(message)) => {
                *self.python.lock().await = None;
                Err(AppError::Other(message))
            }
            Err(SidecarError::Failed(message)) => Err(AppError::Other(message)),
        }
    }

    // ---------- Kho thuật ngữ ----------

    /// Đọc tệp thuật ngữ và giữ bản xem trước chờ xác nhận.
    pub fn preview_import(&self, path: &std::path::Path) -> Result<ImportSummary> {
        let preview = crate::termimport::parse_file(path)?;
        let file = path.file_stem().and_then(|s| s.to_str()).unwrap_or("Thuật ngữ").to_string();
        let mut sample: Vec<crate::termbase::Term> = preview.terms.iter().filter(|t| t.review).cloned().collect();
        sample.extend(preview.terms.iter().filter(|t| !t.review).cloned());
        sample.truncate(500);
        let summary = ImportSummary {
            file: file.clone(),
            format: preview.format.clone(),
            delimiter: preview.delimiter.clone(),
            lines: preview.lines,
            total: preview.terms.len(),
            split: preview.split,
            review: preview.review,
            common: preview.common,
            duplicates: preview.duplicates,
            problems: preview.problems.iter().take(50).cloned().collect(),
            problem_count: preview.problems.len(),
            sample,
        };
        *self.pending_import.lock().unwrap() = Some((file, preview));
        Ok(summary)
    }

    /// Ghi bản xem trước vào bộ `glossary_id`, hoặc vào bộ mới tên `new_name` (mặc định: tên tệp).
    pub fn apply_import(&self, glossary_id: Option<String>, new_name: Option<String>, overwrite: bool) -> Result<(String, crate::db_terms::ImportResult)> {
        let (file, preview) = self.pending_import.lock().unwrap().take().ok_or_else(|| AppError::Invalid("Hãy chọn lại tệp thuật ngữ.".into()))?;
        let id = match glossary_id {
            Some(id) => id,
            None => self.db.create_glossary(new_name.as_deref().filter(|n| !n.trim().is_empty()).unwrap_or(&file), "")?,
        };
        let result = self.db.import_terms(&id, &preview.terms, overwrite)?;
        Ok((id, result))
    }

    /// Xuất một bộ ra .csv hoặc .md (theo phần mở rộng của `path`).
    pub fn export_glossary(&self, glossary_id: &str, path: &std::path::Path) -> Result<usize> {
        let terms = self.db.all_terms(glossary_id)?;
        let markdown = path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("md"));
        let text = if markdown {
            let cell = |s: &str| s.replace('|', "\\|");
            let mut out = String::from("| Tiếng Anh | Tiếng Việt | Cách viết khác | Trạng thái | Ghi chú |\n|---|---|---|---|---|\n");
            for t in &terms {
                out.push_str(&format!("| {} | {} | {} | {} | {} |\n", cell(&t.source), cell(&t.target), cell(&t.variants.join(", ")), t.status, cell(&t.note)));
            }
            out
        } else {
            let mut writer = csv::Writer::from_writer(Vec::new());
            let fail = |e: csv::Error| AppError::Other(e.to_string());
            writer.write_record(["Tiếng Anh", "Tiếng Việt", "Ghi chú", "Cách viết khác", "Trạng thái"]).map_err(fail)?;
            for t in &terms {
                writer.write_record([&t.source, &t.target, &t.note, &t.variants.join(", "), &t.status]).map_err(fail)?;
            }
            // BOM để Excel nhận đúng chữ Việt.
            format!("\u{feff}{}", String::from_utf8(writer.into_inner().map_err(|e| AppError::Other(e.to_string()))?).unwrap_or_default())
        };
        std::fs::write(path, text)?;
        Ok(terms.len())
    }

    /// Đổi các bộ thuật ngữ tài liệu dùng, rồi kiểm tra lại bản dịch hiện có.
    pub fn set_job_glossaries(&self, job_id: &str, ids: &[String]) -> Result<TermCheck> {
        self.db.set_job_glossaries(job_id, ids)?;
        let check = self.check_terms(job_id)?;
        self.changed(job_id);
        Ok(check)
    }

    /// Tính lại cảnh báo thuật ngữ cho mọi đoạn đã dịch (không gọi API).
    pub fn check_terms(&self, job_id: &str) -> Result<TermCheck> {
        let job = self.db.get_job(job_id)?;
        if is_active(&job.status) {
            return Err(AppError::Conflict("Tài liệu đang được dịch; kiểm tra lại sau khi dịch xong.".into()));
        }
        let (_, terms) = self.terms_for(job_id)?;
        let ids: Vec<i64> = job.blocks.iter().filter(|b| !b.fixed && b.kind != "unreadable" && !b.missing()).map(|b| b.id).collect();
        self.db.update_blocks(job_id, &ids, |b| {
            // Tính lại toàn bộ cảnh báo (số liệu + thuật ngữ); giữ cảnh báo mất định dạng của bản dịch máy.
            let lost = b.edited.is_none() && b.warning.contains(FORMAT_LOST);
            let fresh = warnings(&b.source, b.current_text(), &terms);
            b.warning = if lost { termbase::combine(&[FORMAT_LOST.to_string(), fresh]) } else { fresh };
        })?;
        self.changed(job_id);
        self.term_check(job_id)
    }

    fn term_check(&self, job_id: &str) -> Result<TermCheck> {
        let job = self.db.get_job(job_id)?;
        let flagged: Vec<&Block> = job.blocks.iter().filter(|b| term_warning(&b.warning)).collect();
        let retranslatable: Vec<Block> = flagged.iter().filter(|b| b.edited.is_none()).map(|b| (*b).clone()).collect();
        Ok(TermCheck { flagged: flagged.len(), retranslatable: retranslatable.len(), estimate: self.estimate(&retranslatable) })
    }

    /// Dịch lại các đoạn dịch máy chưa theo bộ thuật ngữ (đoạn đã sửa tay được giữ nguyên).
    pub fn retranslate_terms(&self, job_id: &str) -> Result<usize> {
        let job = self.db.get_job(job_id)?;
        if is_active(&job.status) || job.blocks.iter().any(|b| b.retrying) {
            return Err(AppError::Conflict("Tài liệu đang được dịch.".into()));
        }
        let ids: Vec<i64> = job.blocks.iter().filter(|b| term_warning(&b.warning) && b.edited.is_none() && !b.fixed).map(|b| b.id).collect();
        if ids.is_empty() {
            return Ok(0);
        }
        self.db.update_blocks(job_id, &ids, |b| {
            b.state = "pending".into();
            b.machine = None;
            b.spans = None;
            b.warning.clear();
        })?;
        self.db.confirm(job_id)?;
        self.db.set_status(job_id, QUEUED, "")?;
        self.enqueue(Task::Process(job_id.to_string()));
        self.changed(job_id);
        Ok(ids.len())
    }

    pub fn skip_regions(&self, job_id: &str) -> Result<Vec<crate::model::SkipRegion>> {
        self.db.skip_regions(job_id)
    }

    /// Thay danh sách vùng bỏ qua của tài liệu và áp lên các khối.
    pub fn set_skip_regions(&self, job_id: &str, regions: Vec<crate::model::SkipRegion>) -> Result<SkipResult> {
        let job = self.db.get_job(job_id)?;
        if is_active(&job.status) {
            return Err(AppError::Conflict("Tài liệu đang được dịch; hãy đợi xong rồi đổi vùng bỏ qua.".into()));
        }
        if regions.len() > 50 {
            return Err(AppError::Invalid("Tối đa 50 vùng bỏ qua.".into()));
        }
        let mut blocks = job.blocks.clone();
        let changed = apply_skip(&mut blocks, &regions);
        self.db.set_skip_regions(job_id, &regions)?;
        let updated: HashMap<i64, Block> = blocks.iter().filter(|b| changed.contains(&b.id)).map(|b| (b.id, b.clone())).collect();
        self.db.update_blocks(job_id, &changed, |b| {
            if let Some(new) = updated.get(&b.id) {
                b.ignored = new.ignored;
                b.layout.skip = new.layout.skip;
            }
        })?;
        if job.status == READY || job.status == PARTIAL || job.status == ERROR {
            self.db.finish(job_id)?;
        }
        self.changed(job_id);
        Ok(SkipResult {
            skipped: blocks.iter().filter(|b| b.layout.skip).count(),
            untranslated: blocks.iter().filter(|b| changed.contains(&b.id) && !b.layout.skip && b.missing()).count(),
        })
    }

    /// Dịch lại gọn hơn các khối không vừa khung khi xuất PDF giữ bố cục (bỏ qua khối đã sửa tay).
    pub fn retranslate_concise(&self, job_id: &str, ids: &[i64]) -> Result<usize> {
        let job = self.db.get_job(job_id)?;
        if is_active(&job.status) || job.blocks.iter().any(|b| b.retrying) {
            return Err(AppError::Conflict("Tài liệu đang được dịch.".into()));
        }
        let ids: Vec<i64> = job
            .blocks
            .iter()
            .filter(|b| ids.contains(&b.id) && b.edited.is_none() && !b.fixed && !b.carried_only() && b.kind != "unreadable")
            .map(|b| b.id)
            .collect();
        if ids.is_empty() {
            return Ok(0);
        }
        self.concise.lock().unwrap().entry(job_id.to_string()).or_default().extend(ids.iter().copied());
        self.db.update_blocks(job_id, &ids, |b| {
            b.state = "pending".into();
            b.machine = None;
            b.spans = None;
            b.warning.clear();
        })?;
        self.db.confirm(job_id)?;
        self.db.set_status(job_id, QUEUED, "")?;
        self.enqueue(Task::Process(job_id.to_string()));
        self.changed(job_id);
        Ok(ids.len())
    }

    /// Lấy (và bỏ khỏi danh sách chờ) id các đơn vị dịch cần dịch gọn trong lô này.
    fn take_concise(&self, job_id: &str, units: &[Unit]) -> Vec<String> {
        let mut map = self.concise.lock().unwrap();
        let Some(set) = map.get_mut(job_id) else { return Vec::new() };
        let ids: Vec<String> = units.iter().filter(|u| unit_block(u).is_some_and(|id| set.contains(&id))).map(|u| u.id.clone()).collect();
        for unit in units {
            if let Some(id) = unit_block(unit) {
                set.remove(&id);
            }
        }
        if set.is_empty() {
            map.remove(job_id);
        }
        ids
    }

    pub fn guide(&self, project_id: &str) -> Result<Guide> {
        self.db.guide(project_id)
    }

    pub fn save_guide(&self, project_id: &str, guide: Guide) -> Result<Guide> {
        self.db.save_guide(project_id, guide)
    }

    /// Hướng dẫn của dự án, cặp thuật ngữ theo chiều dịch và ngôn ngữ nguồn của tài liệu.
    /// Hướng dẫn dịch của dự án và bộ dò thuật ngữ từ các bộ tài liệu đang chọn.
    fn terms_for(&self, job_id: &str) -> Result<(Guide, Matcher)> {
        let source = self.db.get_job(job_id)?.source;
        let guide = self.db.guide_for_job(job_id)?;
        let terms = Matcher::new(&self.db.terms_for_job(job_id)?, &source);
        Ok((guide, terms))
    }

    pub fn delete_job(&self, job_id: &str) -> Result<()> {
        self.db.delete_job(job_id)?;
        self.changed(job_id);
        Ok(())
    }

    // ---------- Luồng xử lý ----------

    async fn run(self: Arc<Self>, mut rx: mpsc::UnboundedReceiver<Task>) {
        loop {
            let task = tokio::select! {
                _ = self.cancel.cancelled() => break,
                task = rx.recv() => match task { Some(t) => t, None => break },
            };
            let (job_id, result) = match task {
                Task::Process(id) => {
                    let r = self.process(&id).await;
                    (id, r)
                }
                Task::Retry(id, block) => {
                    let r = self.retry_block(&id, block).await;
                    (id, r)
                }
            };
            match result {
                Ok(()) | Err(AppError::Missing(_)) => {}
                Err(error) => {
                    log::error!("Xử lý tài liệu {job_id} lỗi: {error:?}");
                    let _ = self.db.set_status(&job_id, ERROR, &format!("Lỗi khi xử lý: {error}"));
                }
            }
            self.changed(&job_id);
        }
    }

    async fn extract(&self, job_id: &str) -> Result<bool> {
        self.db.set_status(job_id, READING, "")?;
        self.changed(job_id);
        let outcome = match self.python().await {
            Ok(python) => sidecar::extract(&python, &self.sidecar_script, &self.db.source_path(job_id), &self.cancel).await,
            Err(e) => Err(e),
        };
        match outcome {
            Ok(extracted) => {
                self.db.set_extracted(job_id, extracted.pages, &build_blocks(&extracted.records))?;
                Ok(true)
            }
            Err(SidecarError::Cancelled) => Ok(false),
            Err(SidecarError::NoPython(message)) => {
                *self.python.lock().await = None;
                self.db.set_status(job_id, ERROR, &message)?;
                Ok(false)
            }
            Err(SidecarError::Failed(message)) => {
                self.db.set_status(job_id, ERROR, &message)?;
                Ok(false)
            }
        }
    }

    async fn process(&self, job_id: &str) -> Result<()> {
        if self.db.get_job(job_id)?.blocks.is_empty() && !self.extract(job_id).await? {
            return Ok(());
        }
        let job = self.db.get_job(job_id)?;
        let pending: Vec<Block> = job
            .blocks
            .iter()
            .filter(|b| (b.state == "pending" || b.state == "error") && b.kind != "unreadable" && b.missing())
            .cloned()
            .collect();
        let settings = self.settings();
        if !pending.is_empty() && !self.db.confirmed(job_id)? {
            let estimate = self.estimate(&pending);
            self.db.set_estimate(job_id, estimate)?;
            if estimate > settings.confirm_above_usd {
                self.db.set_status(job_id, AWAITING, "")?;
                return Ok(());
            }
            self.db.confirm(job_id)?;
        }
        self.db.set_status(job_id, TRANSLATING, "")?;
        self.changed(job_id);

        let llm = Arc::new(self.llm());
        let (guide, terms) = self.terms_for(job_id)?;
        let mut queue = plan_batches(pending);
        let mut running: JoinSet<(Batch, crate::llm::Outcome)> = JoinSet::new();
        let mut spent = job.cost;
        let budget = |spent: f64| {
            format!(
                "Đã chạm hạn mức chi phí {:.2} USD (đã dùng {spent:.3} USD). Tăng hạn mức trong Cài đặt rồi bấm Tiếp tục dịch.",
                settings.max_usd_per_doc
            )
        };
        loop {
            while running.len() < settings.concurrency.max(1) && !queue.is_empty() {
                if spent >= settings.max_usd_per_doc {
                    running.abort_all();
                    self.db.set_status(job_id, ERROR, &budget(spent))?;
                    return Ok(());
                }
                let batch = queue.pop_front().unwrap();
                let units: Vec<Unit> = batch.blocks.iter().flat_map(|b| units_of(b, batch.whole)).collect();
                let mut context = context_for(&guide, &terms, &units);
                context.concise = self.take_concise(job_id, &units);
                let (llm, cancel, source, target) = (llm.clone(), self.cancel.clone(), job.source.clone(), job.target.clone());
                running.spawn(async move {
                    let outcome = llm.translate(&units, &source, &target, &context, &cancel).await;
                    (batch, outcome)
                });
            }
            let Some(joined) = running.join_next().await else { break };
            let (batch, outcome) = joined.map_err(|e| AppError::Other(format!("Luồng dịch bị dừng: {e}")))?;
            spent = self.db.add_usage(job_id, &outcome.usage, settings.cost(&outcome.usage))?;
            match outcome.result {
                Ok(results) => {
                    let ids: Vec<i64> = batch.blocks.iter().map(|b| b.id).collect();
                    let mut failed = Vec::new();
                    self.db.update_blocks(job_id, &ids, |b| match collect(b, &results, batch.whole) {
                        Some(value) => set_machine(b, value, &terms),
                        None => failed.push(b.id),
                    })?;
                    debug_assert!(failed.is_empty());
                }
                Err(TranslateError::Failed(message)) => {
                    if batch.blocks.len() > 1 {
                        let mut first = batch.blocks;
                        let second = first.split_off(first.len() / 2);
                        queue.push_front(Batch { blocks: second, whole: batch.whole });
                        queue.push_front(Batch { blocks: first, whole: batch.whole });
                    } else if !batch.whole && batch.blocks[0].layout.sentences.len() > 1 {
                        // Mô hình gộp/bỏ câu: dịch cả khối thành một đoạn (chỉ đối chiếu được cả khối).
                        queue.push_front(Batch { blocks: batch.blocks, whole: true });
                    } else {
                        self.db.update_blocks(job_id, &[batch.blocks[0].id], |b| {
                            b.state = "error".into();
                            b.warning = message.clone();
                        })?;
                    }
                }
                Err(TranslateError::Unavailable(message)) => {
                    running.abort_all();
                    self.db.set_status(job_id, ERROR, &message)?;
                    return Ok(());
                }
                Err(TranslateError::Cancelled) => return Ok(()),
            }
            self.changed(job_id);
        }
        if self.cancel.is_cancelled() {
            return Ok(());
        }
        self.db.finish(job_id)
    }

    async fn retry_block(&self, job_id: &str, block_id: i64) -> Result<()> {
        let job = self.db.get_job(job_id)?;
        let block = job.blocks.iter().find(|b| b.id == block_id).cloned().ok_or_else(missing_block)?;
        let llm = self.llm();
        let settings = self.settings();
        let (guide, terms) = self.terms_for(job_id)?;
        let mut value = None;
        let mut error = String::new();
        for whole in [false, true] {
            if whole && block.layout.sentences.len() <= 1 {
                break;
            }
            let units = units_of(&block, whole);
            let mut context = context_for(&guide, &terms, &units);
            if !whole {
                context.concise = self.take_concise(job_id, &units);
            }
            let outcome = llm.translate(&units, &job.source, &job.target, &context, &self.cancel).await;
            self.db.add_usage(job_id, &outcome.usage, settings.cost(&outcome.usage))?;
            match outcome.result {
                Ok(results) => {
                    value = collect(&block, &results, whole);
                    error.clear();
                    break;
                }
                Err(TranslateError::Cancelled) => return Ok(()),
                Err(e @ TranslateError::Unavailable(_)) => {
                    error = e.message();
                    break;
                }
                Err(e) => error = e.message(),
            }
        }
        self.db.update_block(job_id, block_id, |b| {
            b.retrying = false;
            b.retry_error = error;
            if let Some(value) = value {
                if b.edited.as_deref().is_some_and(|e| !e.trim().is_empty()) {
                    b.candidate = Some(value.0);
                    b.candidate_spans = value.1;
                } else {
                    set_machine(b, value, &terms);
                    b.candidate = None;
                    b.candidate_spans = None;
                }
            }
            Ok(())
        })?;
        self.db.finish(job_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::tests::{echo, mock_server, request_body};
    use crate::model::Sentence;
    use crate::segment::slice_utf16;
    use serde_json::Value;
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    struct Silent;
    impl Notify for Silent {
        fn job_changed(&self, _: &str) {}
    }

    fn sidecar_script() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../sidecar/extract.py")
    }

    async fn engine_with(url: &str, dir: &Path, tweak: impl FnOnce(&mut Settings)) -> Arc<Engine> {
        let engine = Engine::start(dir, sidecar_script(), Arc::new(Silent), Some("sk-test".into())).unwrap();
        engine.fast_retry.store(true, Ordering::Relaxed);
        let mut settings = Settings { api_base: url.into(), timeout_secs: 30, ..Settings::default() };
        tweak(&mut settings);
        engine.save_settings(settings).await.unwrap();
        engine
    }

    async fn wait_idle(engine: &Engine, job_id: &str) -> Job {
        for _ in 0..600 {
            let job = engine.db.get_job(job_id).unwrap();
            if !is_active(&job.status) && !job.blocks.iter().any(|b| b.retrying) {
                return job;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("Tài liệu không xử lý xong");
    }

    /// Khối có hai câu: "Keep N days. Close lid N."
    fn seed(engine: &Engine, count: i64) -> String {
        let job = engine.db.create_job("a.pdf", "en", "vi", b"%PDF-", DEFAULT_PROJECT).unwrap();
        let blocks: Vec<Block> = (1..=count)
            .map(|id| {
                let source = format!("Keep {id} days. Close lid {id}.");
                let first = utf16_len(&format!("Keep {id} days."));
                Block {
                    id,
                    page: 1 + (id - 1) / 5,
                    kind: "paragraph".into(),
                    group: id,
                    state: "pending".into(),
                    layout: Layout {
                        level: 2,
                        sentences: vec![
                            Sentence { start: 0, end: first, rects: vec![[0.0, 0.0, 10.0, 10.0]] },
                            Sentence { start: first + 1, end: utf16_len(&source), rects: vec![[0.0, 20.0, 10.0, 30.0]] },
                        ],
                        ..Default::default()
                    },
                    source,
                    ..Default::default()
                }
            })
            .collect();
        engine.db.set_extracted(&job.id, 3, &blocks).unwrap();
        engine.db.set_status(&job.id, ERROR, "").unwrap();
        job.id
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn translates_sentence_by_sentence_and_tracks_cost() {
        let (url, calls) = mock_server(echo).await;
        let dir = tempfile::tempdir().unwrap();
        let engine = engine_with(&url, dir.path(), |_| {}).await;
        let id = seed(&engine, 12);
        engine.resume(&id).unwrap();
        let job = wait_idle(&engine, &id).await;
        assert_eq!(job.status, READY);
        let block = &job.blocks[11];
        assert_eq!(block.current_text(), "VI:Keep 12 days. VI:Close lid 12.");
        let spans = block.spans.clone().unwrap();
        assert_eq!(slice_utf16(block.current_text(), spans[1][0], spans[1][1]), "VI:Close lid 12.");
        assert_eq!(calls.load(Ordering::SeqCst), 3, "một lô cho mỗi trang");
        assert_eq!(job.tokens_in, 3000);
        assert!((job.cost - 3.0 * Settings::default().cost(&Usage { cached: 400, uncached: 600, output: 500 })).abs() < 1e-9);

        // Sửa tay giữ vị trí câu do giao diện gửi; vị trí sai thì bỏ.
        let edited = engine.edit(&id, 1, "Giữ 2 ngày. Đóng nắp 1.", 0, Some(vec![[0, 11], [12, 23]])).unwrap();
        assert_eq!(edited.spans, Some(vec![[0, 11], [12, 23]]));
        assert!(!edited.warning.is_empty(), "số liệu đổi phải có cảnh báo");
        let edited = engine.edit(&id, 1, "Giữ 1 ngày.", 1, Some(vec![[0, 11], [12, 23]])).unwrap();
        assert_eq!(edited.spans, None);

        engine.retry(&id, 1).unwrap();
        let job = wait_idle(&engine, &id).await;
        assert_eq!(job.blocks[0].candidate.as_deref(), Some("VI:Keep 1 days. VI:Close lid 1."));
        let applied = engine.resolve_candidate(&id, 1, 2, true).unwrap();
        assert_eq!(applied.current_text(), "VI:Keep 1 days. VI:Close lid 1.");
        assert_eq!(applied.spans.as_ref().map(Vec::len), Some(2));
        engine.shutdown();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn glossary_is_sent_with_matching_batches_and_misses_are_flagged() {
        let seen = Arc::new(std::sync::Mutex::new(Vec::<serde_json::Value>::new()));
        let store = seen.clone();
        let (url, _) = mock_server(move |r, n| {
            store.lock().unwrap().push(request_body(r));
            echo(r, n)
        })
        .await;
        let dir = tempfile::tempdir().unwrap();
        let engine = engine_with(&url, dir.path(), |_| {}).await;
        let term = |s: &str, t: &str| crate::termbase::Term { source: s.into(), target: t.into(), ..Default::default() };
        let glossary = engine.db.create_glossary_with_terms("Kho vận", "", &[term("lid", "nắp"), term("pallet", "giá kê")]).unwrap();
        engine
            .save_guide(DEFAULT_PROJECT, Guide { instructions: "Tài liệu kho vận.".into(), glossaries: vec![glossary.clone()], terms: vec![] })
            .unwrap();
        let id = seed(&engine, 2);
        engine.resume(&id).unwrap();
        let job = wait_idle(&engine, &id).await;
        let requests = seen.lock().unwrap().clone();
        let input: serde_json::Value = serde_json::from_str(requests[0]["messages"][1]["content"].as_str().unwrap()).unwrap();
        assert_eq!(input["glossary"], serde_json::json!({"lid": "nắp"}), "chỉ gửi thuật ngữ có trong lô");
        assert!(requests[0]["messages"][0]["content"].as_str().unwrap().contains("Tài liệu kho vận."));
        // Bản dịch giả lập giữ nguyên "lid" → chưa dùng "nắp".
        assert!(job.blocks[0].warning.contains("lid → nắp"), "{}", job.blocks[0].warning);
        let check = engine.check_terms(&id).unwrap();
        assert_eq!((check.flagged, check.retranslatable), (2, 2));
        let fixed = engine.edit(&id, 1, "Giữ 1 ngày. Đóng nắp 1.", 0, None).unwrap();
        assert!(!fixed.warning.contains("thuật ngữ"), "{}", fixed.warning);
        // Bỏ chọn bộ thuật ngữ: cảnh báo thuật ngữ biến mất mà không gọi API.
        let check = engine.set_job_glossaries(&id, &[]).unwrap();
        assert_eq!(check.flagged, 0);
        // Chọn lại rồi dịch lại các đoạn vi phạm: chỉ đoạn dịch máy (khối 2), khối 1 đã sửa tay được giữ.
        assert_eq!(engine.set_job_glossaries(&id, std::slice::from_ref(&glossary)).unwrap().retranslatable, 1);
        assert_eq!(engine.retranslate_terms(&id).unwrap(), 1);
        let job = wait_idle(&engine, &id).await;
        assert_eq!(job.blocks[0].current_text(), "Giữ 1 ngày. Đóng nắp 1.");
        assert_eq!(job.blocks[1].state, "translated");
        engine.shutdown();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn merged_sentences_fall_back_to_whole_block() {
        // Mô hình luôn bỏ trống câu thứ hai của khối 3 (gộp vào câu đầu).
        let (url, _) = mock_server(|request, n| {
            let input = request_body(request)["messages"][1]["content"].as_str().unwrap().to_string();
            if input.contains("\"3.1\"") {
                let content = serde_json::json!({"t": {"3.0": "Giữ 3 ngày và đóng nắp 3.", "3.1": ""}}).to_string();
                let parsed: serde_json::Value = serde_json::from_str(&input).unwrap();
                let mut map = parsed["segments"].as_object().unwrap().clone();
                map.retain(|k, _| !k.starts_with("3."));
                if map.is_empty() {
                    let body = serde_json::json!({"choices": [{"finish_reason": "stop", "message": {"content": content}}]});
                    return (200, body.to_string(), 0);
                }
                return (200, serde_json::json!({"choices": [{"finish_reason": "stop", "message": {"content": "{}"}}]}).to_string(), 0);
            }
            echo(request, n)
        })
        .await;
        let dir = tempfile::tempdir().unwrap();
        let engine = engine_with(&url, dir.path(), |_| {}).await;
        let id = seed(&engine, 4);
        engine.resume(&id).unwrap();
        let job = wait_idle(&engine, &id).await;
        assert_eq!(job.status, READY, "{:?}", job.blocks.iter().map(|b| (&b.state, &b.warning)).collect::<Vec<_>>());
        assert_eq!(job.blocks[2].current_text(), "VI:Keep 3 days. Close lid 3.");
        assert_eq!(job.blocks[2].spans, None, "dịch cả khối → chỉ đối chiếu được cả khối");
        assert!(job.blocks[1].spans.is_some());
        engine.shutdown();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn large_estimate_waits_for_confirmation_and_budget_stops() {
        let (url, calls) = mock_server(echo).await;
        let dir = tempfile::tempdir().unwrap();
        let engine = engine_with(&url, dir.path(), |s| {
            s.confirm_above_usd = 0.0;
            s.max_usd_per_doc = 0.0005;
            s.concurrency = 1;
        })
        .await;
        let id = seed(&engine, 15);
        engine.db.set_status(&id, QUEUED, "").unwrap();
        engine.enqueue(Task::Process(id.clone()));
        let job = wait_idle(&engine, &id).await;
        assert_eq!(job.status, AWAITING);
        assert!(job.estimate > 0.0);
        assert_eq!(calls.load(Ordering::SeqCst), 0, "chưa xác nhận thì chưa gọi API");

        engine.resume(&id).unwrap();
        let job = wait_idle(&engine, &id).await;
        assert_eq!(job.status, ERROR);
        assert!(job.error.contains("hạn mức"), "{}", job.error);
        assert_eq!(calls.load(Ordering::SeqCst), 1, "lô đầu (≈0.00078 USD) đã vượt hạn mức");
        engine.shutdown();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn auth_error_stops_job_after_one_call() {
        let (url, calls) = mock_server(|_, _| (402, r#"{"error":{"message":"Insufficient Balance"}}"#.into(), 0)).await;
        let dir = tempfile::tempdir().unwrap();
        let engine = engine_with(&url, dir.path(), |s| s.concurrency = 1).await;
        let id = seed(&engine, 10);
        engine.resume(&id).unwrap();
        let job = wait_idle(&engine, &id).await;
        assert_eq!(job.status, ERROR);
        assert!(job.error.contains("hết số dư"));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        engine.shutdown();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn shutdown_does_not_wait_for_slow_api() {
        let (url, _) = mock_server(|r, n| { let mut x = echo(r, n); x.2 = 30_000; x }).await;
        let dir = tempfile::tempdir().unwrap();
        let engine = engine_with(&url, dir.path(), |_| {}).await;
        let id = seed(&engine, 2);
        engine.resume(&id).unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        let started = std::time::Instant::now();
        engine.shutdown();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(started.elapsed() < Duration::from_secs(1));
        assert_eq!(engine.db.get_job(&id).unwrap().status, TRANSLATING, "lần mở sau sẽ dịch tiếp");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn sidecar_pipeline_on_real_pdf_when_python_is_available() {
        let dir = tempfile::tempdir().unwrap();
        if sidecar::discover("", dir.path()).await.is_err() {
            eprintln!("Bỏ qua: máy không có Python + pdfplumber");
            return;
        }
        let (url, _) = mock_server(echo).await;
        let engine = engine_with(&url, dir.path(), |_| {}).await;
        let pdf = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../sidecar/tests/sample.pdf");
        let job = engine.import_pdf(&pdf, "en", "vi", DEFAULT_PROJECT).unwrap();
        let job = wait_idle(&engine, &job.id).await;
        assert_eq!(job.pages, 3, "{}", job.error);
        let heading = &job.blocks[0];
        assert_eq!((heading.kind.as_str(), heading.layout.level, heading.layout.bold), ("heading", 1, true));
        let paragraph = &job.blocks[1];
        assert_eq!(paragraph.layout.sentences.len(), 2, "{:?}", paragraph.source);
        assert!(paragraph.layout.sentences.iter().all(|s| !s.rects.is_empty()));
        assert_eq!(paragraph.spans.as_ref().map(Vec::len), Some(2));
        assert!(job.blocks.iter().any(|b| b.kind == "cell" && b.source == "RF-017" && b.fixed && b.layout.bbox.is_some()));
        assert_eq!(job.status, PARTIAL, "trang 3 không có chữ");
        engine.set_ignored(&job.id, job.blocks.iter().find(|b| b.kind == "unreadable").unwrap().id, true).unwrap();
        assert_eq!(engine.db.get_job(&job.id).unwrap().status, READY);
        let out = dir.path().join("out.docx");
        let report = engine.export(&job.id, &out, "docx", false).await.unwrap();
        assert_eq!(report, ExportReport { images: 1, missing_images: 0, ..Default::default() }, "trang 3 không có chữ được chèn thành hình");
        let mut zip = zip::ZipArchive::new(std::fs::File::open(&out).unwrap()).unwrap();
        assert!((0..zip.len()).any(|i| zip.by_index(i).unwrap().name().starts_with("word/media/")));
        let md = dir.path().join("ban dich.md");
        engine.export(&job.id, &md, "md", false).await.unwrap();
        assert!(dir.path().join("ban dich-images").read_dir().unwrap().count() == 1);
        assert!(std::fs::read_to_string(&md).unwrap().contains("](ban%20dich-images/trang-3-"));
        engine.shutdown();
    }

    #[tokio::test]
    async fn layout_pdf_replaces_text_in_place_when_pymupdf_is_available() {
        let dir = tempfile::tempdir().unwrap();
        let Ok(python) = sidecar::discover("", dir.path()).await else {
            eprintln!("Bỏ qua: máy không có Python + pdfplumber");
            return;
        };
        let mut check = std::process::Command::new(&python.program);
        if !check.args(&python.args).args(["-c", "import pymupdf"]).status().is_ok_and(|s| s.success()) {
            eprintln!("Bỏ qua: máy không có PyMuPDF");
            return;
        }
        let (url, _) = mock_server(echo).await;
        let engine = engine_with(&url, dir.path(), |_| {}).await;
        let pdf = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../sidecar/tests/julia.pdf");
        let job = engine.import_pdf(&pdf, "en", "vi", DEFAULT_PROJECT).unwrap();
        let job = wait_idle(&engine, &job.id).await;
        let out = dir.path().join("ban dich.pdf");
        let report = engine.export(&job.id, &out, "pdf", false).await.unwrap();
        assert!(report.overflow.iter().all(|o| o.scale < 0.8), "{report:?}");
        // -X utf8: trên Windows stdout mặc định là cp1252, in chữ ngoài bảng mã (dấu tiếng Việt, ký tự ghép "ﬁ") sẽ lỗi.
        let text = |path: &Path| {
            let output = std::process::Command::new(&python.program)
                .args(&python.args)
                .args(["-X", "utf8", "-c", "import sys,pymupdf; print(''.join(p.get_text() for p in pymupdf.open(sys.argv[1])))"])
                .arg(path)
                .output()
                .unwrap();
            assert!(output.status.success(), "đọc chữ PDF lỗi: {}", String::from_utf8_lossy(&output.stderr));
            String::from_utf8_lossy(&output.stdout).into_owned()
        };
        let body = text(&out);
        assert!(body.contains("VI:"), "bản dịch được viết vào trang: {body}");
        assert!(!body.contains("has been en-"), "chữ gốc (ngắt dòng gạch nối) đã bị xóa: {body}");
        // Song ngữ: trang gốc rồi trang dịch.
        let both = dir.path().join("song ngu.pdf");
        engine.export(&job.id, &both, "pdf-bilingual", false).await.unwrap();
        let body = text(&both);
        assert!(body.contains("has been en-") && body.contains("VI:"), "{body}");
        // Đoạn tràn khung được đánh dấu dịch gọn và gửi "concise" ở lượt sau.
        let target = job.blocks.iter().find(|b| b.kind == "paragraph" && b.edited.is_none() && !b.fixed).unwrap().id;
        assert_eq!(engine.retranslate_concise(&job.id, &[target]).unwrap(), 1);
        let job = wait_idle(&engine, &job.id).await;
        assert!(job.blocks.iter().find(|b| b.id == target).unwrap().machine.is_some());
        assert!(engine.concise.lock().unwrap().is_empty(), "đã gửi kèm và bỏ khỏi danh sách");
        engine.shutdown();
    }

    #[tokio::test]
    async fn sample_pages_keep_structure_and_inline_formatting() {
        let dir = tempfile::tempdir().unwrap();
        if sidecar::discover("", dir.path()).await.is_err() {
            eprintln!("Bỏ qua: máy không có Python + pdfplumber");
            return;
        }
        let (url, _) = mock_server(echo).await;
        let engine = engine_with(&url, dir.path(), |_| {}).await;
        let tests = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../sidecar/tests");

        // Danh sách có dòng nối tiếp in đậm, đậm/nghiêng giữa câu, từ ngắt gạch nối, trích đoạn Courier.
        let job = engine.import_pdf(&tests.join("voices.pdf"), "en", "vi", DEFAULT_PROJECT).unwrap();
        let job = wait_idle(&engine, &job.id).await;
        let first = &job.blocks[1];
        assert_eq!((first.kind.as_str(), first.marker.as_deref()), ("numbered", Some("1)")));
        assert!(first.source.ends_with("on screen that are explicitly described"), "{}", first.source);
        assert!(!job.blocks.iter().any(|b| b.kind == "heading" && b.source == "explicitly described"));
        assert_eq!(
            first.current_text(),
            "VI:sounds linked to **people, objects,** and **actions** on screen that are **explicitly described**"
        );
        assert!(first.warning.is_empty(), "{}", first.warning);
        let notes = job.blocks.iter().find(|b| b.source.starts_with("When you notice")).unwrap();
        assert!(notes.source.contains("keep moving forward"), "ghép từ ngắt gạch nối: {}", notes.source);
        assert!(notes.source.contains("for eerie wind), marking"), "chữ nghiêng sát dấu ngoặc không thêm dấu cách");
        assert!(notes.current_text().contains("*eerie wind*),"));
        let script = job.blocks.iter().find(|b| b.source.starts_with("The oncoming")).unwrap();
        assert_eq!(script.layout.font, "mono");
        assert!(script.source.contains("out-of-control"));
        assert!(script.layout.sentences[0].rects.len() >= 2, "từ bị ngắt có khung ở cả hai dòng");

        // Trang hai cột: đường dẫn giữ nguyên, cột đọc riêng, chữ trên ảnh thành chú thích của ảnh.
        let job = engine.import_pdf(&tests.join("julia.pdf"), "en", "vi", DEFAULT_PROJECT).unwrap();
        let job = wait_idle(&engine, &job.id).await;
        let sources: Vec<&str> = job.blocks.iter().map(|b| b.source.as_str()).collect();
        assert_eq!(sources[0], "JULIA GREER");
        let url = &job.blocks[1];
        assert_eq!((url.source.as_str(), url.fixed), ("www.juliagreerphotography.com", true));
        let left = job.blocks.iter().find(|b| b.source.starts_with("Julia Greer of")).unwrap();
        assert!(left.source.contains("enchanted with portrait"));
        assert_eq!((left.layout.italic, left.layout.align.as_str()), (true, "justify"));
        let image = job.blocks.iter().position(|b| b.kind == "unreadable").unwrap();
        assert_eq!(job.blocks[image + 1].kind, "caption");
        assert_eq!(job.blocks.len(), image + 2, "nhãn trên ảnh không thành đoạn riêng giữa văn bản");
        engine.shutdown();
    }

    #[tokio::test]
    async fn misplaced_tags_drop_formatting_with_a_warning() {
        let (url, _) = mock_server(|request: &str, _| {
            let input: Value = serde_json::from_str(request_body(request)["messages"][1]["content"].as_str().unwrap()).unwrap();
            let t: serde_json::Map<String, Value> = input["segments"]
                .as_object()
                .unwrap()
                .iter()
                .map(|(k, v)| (k.clone(), Value::String(format!("VI:{}", v.as_str().unwrap().replace("</b>", "")))))
                .collect();
            let body = serde_json::json!({"choices": [{"message": {"content": serde_json::json!({"t": t}).to_string()}, "finish_reason": "stop"}], "usage": {}});
            (200, body.to_string(), 0)
        })
        .await;
        let dir = tempfile::tempdir().unwrap();
        let engine = engine_with(&url, dir.path(), |_| {}).await;
        let id = seed(&engine, 1);
        engine
            .db
            .update_blocks(&id, &[1], |b| b.layout.marks = vec![crate::model::Mark { start: 0, end: 4, bold: true, italic: false }])
            .unwrap();
        engine.resume(&id).unwrap();
        let job = wait_idle(&engine, &id).await;
        assert_eq!(job.blocks[0].current_text(), "VI:Keep 1 days. VI:Close lid 1.");
        assert!(job.blocks[0].warning.starts_with("Mô hình đặt sai chỗ chữ đậm/nghiêng"), "{}", job.blocks[0].warning);
        engine.shutdown();
    }

    #[tokio::test]
    async fn reread_keeps_unchanged_translations_and_edits() {
        let dir = tempfile::tempdir().unwrap();
        if sidecar::discover("", dir.path()).await.is_err() {
            eprintln!("Bỏ qua: máy không có Python + pdfplumber");
            return;
        }
        let (url, calls) = mock_server(echo).await;
        let engine = engine_with(&url, dir.path(), |_| {}).await;
        let pdf = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../sidecar/tests/voices.pdf");
        let job = engine.import_pdf(&pdf, "en", "vi", DEFAULT_PROJECT).unwrap();
        let job = wait_idle(&engine, &job.id).await;
        let id = job.id.clone();
        let find = |job: &Job, start: &str| job.blocks.iter().find(|b| b.source.starts_with(start)).unwrap().id;
        // Giả lập dữ liệu bản cũ: bản dịch máy chưa có định dạng, một khối đã sửa tay, một khối gốc bị tách sai.
        let (formatted, edited, split) = (find(&job, "sounds linked"), find(&job, "There are several"), find(&job, "moments of"));
        engine.db.update_blocks(&id, &[formatted], |b| b.machine = Some(format::plain(b.machine.as_deref().unwrap()))).unwrap();
        engine.edit(&id, edited, "Bản sửa tay.", 0, None).unwrap();
        engine
            .db
            .update_blocks(&id, &[split], |b| {
                b.source = "moments of physical".into();
                b.edited = Some("sửa tay".into());
            })
            .unwrap();
        let before = calls.load(Ordering::SeqCst);

        let plan = engine.reread(&id, false).await.unwrap();
        assert_eq!((plan.retranslate, plan.lost_edits), (2, 1), "{plan:?}");
        assert!(plan.kept >= 5 && plan.estimate > 0.0);
        assert_eq!(calls.load(Ordering::SeqCst), before, "chưa áp dụng thì chưa gọi API");
        assert_eq!(engine.db.get_job(&id).unwrap().blocks.iter().find(|b| b.id == edited).unwrap().current_text(), "Bản sửa tay.");

        engine.reread(&id, true).await.unwrap();
        let job = wait_idle(&engine, &id).await;
        assert_eq!(job.status, READY, "{}", job.error);
        let get = |start: &str| job.blocks.iter().find(|b| b.source.starts_with(start)).unwrap();
        assert!(get("sounds linked").current_text().contains("**people, objects,**"));
        assert_eq!(get("There are several").current_text(), "Bản sửa tay.");
        assert_eq!(get("moments of").current_text(), "VI:moments of **physical or dramatic transition**");
        engine.shutdown();
    }

    #[tokio::test]
    async fn book_pages_join_indented_lines_and_carry_sentences_across_pages() {
        let dir = tempfile::tempdir().unwrap();
        if sidecar::discover("", dir.path()).await.is_err() {
            eprintln!("Bỏ qua: máy không có Python + pdfplumber");
            return;
        }
        let (url, _) = mock_server(echo).await;
        let engine = engine_with(&url, dir.path(), |_| {}).await;
        let pdf = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../sidecar/tests/book.pdf");
        let job = engine.import_pdf(&pdf, "en", "vi", DEFAULT_PROJECT).unwrap();
        let job = wait_idle(&engine, &job.id).await;
        assert_eq!(job.status, READY, "{}", job.error);
        let kinds: Vec<(&str, i64)> = job.blocks.iter().map(|b| (b.kind.as_str(), b.page)).collect();
        assert_eq!(kinds, vec![("paragraph", 1), ("paragraph", 1), ("unreadable", 1), ("caption", 1), ("paragraph", 2), ("paragraph", 2)]);
        assert!(job.blocks[0].source.starts_with("Just as it was") && job.blocks[0].source.ends_with("at the other."), "dòng thụt đầu đoạn không bị tách");
        assert!(job.blocks[2].ignored, "ảnh không bắt rà soát");
        // Câu bị cắt ở cuối trang 1 được dịch nguyên câu ở khối trước; khối đầu trang 2 bỏ phần đã dịch.
        let (a, b) = (&job.blocks[1], &job.blocks[4]);
        assert_eq!(a.layout.carry, "light falling on the card.");
        assert!(a.current_text().ends_with("VI:But more often than not, the word refers to the amount of light falling on the card."), "{}", a.current_text());
        assert!(b.layout.cont && !b.missing());
        assert_eq!(b.current_text(), "VI:And in this context, it comes up most often as part of a question.");
        assert_eq!(b.spans.as_ref().unwrap()[0], [0, 0]);
        // Xuất Word: hai nửa nối thành một đoạn.
        let records = crate::export::records(&job.blocks, false).unwrap();
        let texts: Vec<String> = records
            .iter()
            .filter_map(|r| if let crate::export::Record::Text { text, .. } = r { Some(text.clone()) } else { None })
            .collect();
        assert_eq!(texts.len(), 4, "{texts:?}");
        assert!(texts[1].contains("light falling on the card. VI:And in this context"), "{}", texts[1]);

        // Vùng bỏ qua phủ chú thích ảnh: chú thích không dịch, không xuất; gỡ vùng thì trở lại.
        let caption = job.blocks[3].clone();
        let region = crate::model::SkipRegion { page: None, rect: caption.layout.bbox.unwrap() };
        let result = engine.set_skip_regions(&job.id, vec![region.clone()]).unwrap();
        assert_eq!(result, SkipResult { skipped: 1, untranslated: 0 });
        let job2 = engine.db.get_job(&job.id).unwrap();
        assert!(job2.blocks[3].ignored && job2.blocks[3].layout.skip);
        assert_eq!(job2.status, READY);
        let records = crate::export::records(&job2.blocks, false).unwrap();
        assert!(!records.iter().any(|r| matches!(r, crate::export::Record::Text { kind, .. } if kind == "caption")), "chú thích bị bỏ qua không xuất");
        assert_eq!(engine.db.skip_regions(&job.id).unwrap(), vec![region]);
        // Đọc lại vẫn tôn trọng vùng bỏ qua.
        let plan = engine.reread(&job.id, true).await.unwrap();
        assert_eq!(plan.retranslate, 0);
        assert!(engine.db.get_job(&job.id).unwrap().blocks.iter().any(|b| b.kind == "caption" && b.ignored && b.layout.skip));
        let result = engine.set_skip_regions(&job.id, vec![]).unwrap();
        assert_eq!(result.skipped, 0);
        let job3 = engine.db.get_job(&job.id).unwrap();
        assert!(job3.blocks.iter().any(|b| b.kind == "caption" && !b.ignored && !b.layout.skip));
        engine.shutdown();
    }

    #[test]
    fn skip_region_needs_most_of_the_block_and_keeps_manual_ignores() {
        let region = crate::model::SkipRegion { page: Some(2), rect: [0.0, 700.0, 600.0, 800.0] };
        assert!(region.covers(2, &[50.0, 720.0, 300.0, 740.0]));
        assert!(!region.covers(1, &[50.0, 720.0, 300.0, 740.0]), "chỉ trang 2");
        assert!(!region.covers(2, &[50.0, 600.0, 300.0, 720.0]), "phủ chưa tới 60%");
        let block = |id: i64, y: f64, ignored: bool| Block {
            id,
            page: 2,
            kind: "paragraph".into(),
            ignored,
            layout: crate::model::Layout { bbox: Some([50.0, y, 300.0, y + 20.0]), ..Default::default() },
            ..Default::default()
        };
        let mut blocks = vec![block(1, 720.0, false), block(2, 100.0, false), block(3, 720.0, true)];
        assert_eq!(apply_skip(&mut blocks, &[region]), vec![1]);
        assert!(blocks[0].ignored && blocks[0].layout.skip && !blocks[1].ignored);
        assert!(blocks[2].ignored && !blocks[2].layout.skip, "bỏ qua tay giữ nguyên");
        assert_eq!(apply_skip(&mut blocks, &[]), vec![1]);
        assert!(!blocks[0].ignored && blocks[2].ignored);
    }
}
