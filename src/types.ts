export type Status = "queued" | "reading" | "translating" | "awaiting" | "ready" | "partial" | "error";

/** Hình chữ nhật trong hệ tọa độ PDF (gốc dưới-trái, point): [x0, y0, x1, y1]. */
export type Rect = [number, number, number, number];
/** Khoảng ký tự [đầu, cuối) theo UTF-16 — dùng trực tiếp với chuỗi JavaScript. */
export type Span = [number, number];

export interface Sentence {
  start: number;
  end: number;
  rects: Rect[];
}

export interface Layout {
  bbox: Rect | null;
  bold: boolean;
  italic: boolean;
  level: number;
  sentences: Sentence[];
  /** Đậm/nghiêng giữa câu của văn bản gốc (UTF-16). */
  marks?: { start: number; end: number; bold: boolean; italic: boolean }[];
  /** Kiểu chữ bản gốc: serif, sans, mono; không có = không rõ. */
  font?: "serif" | "sans" | "mono" | "";
  /** Căn lề: justify, center, right; không có = trái. */
  align?: "justify" | "center" | "right" | "";
  /** Khối bắt đầu bằng phần sau của câu từ trang trước (đã dịch cùng khối trước). */
  cont?: boolean;
  /** Phần đầu trang sau của câu cuối khối này, được dịch kèm. */
  carry?: string;
  /** Bị bỏ qua vì nằm trong vùng bỏ qua người dùng vẽ. */
  skip?: boolean;
}

export interface Block {
  id: number;
  page: number;
  kind: "heading" | "paragraph" | "bullet" | "numbered" | "cell" | "unreadable" | "caption";
  source: string;
  fixed: boolean;
  table: number | null;
  row: number | null;
  col: number | null;
  marker: string | null;
  context: string;
  group: number;
  state: "pending" | "translated" | "error" | "fixed" | "unreadable";
  machine: string | null;
  edited: string | null;
  revision: number;
  warning: string;
  retryError: string;
  retrying: boolean;
  candidate: string | null;
  ignored: boolean;
  layout: Layout;
  /** Vị trí từng câu dịch trong bản đang dùng; null: chỉ đối chiếu được cả khối. */
  spans: Span[] | null;
  candidateSpans: Span[] | null;
}

export interface Job {
  id: string;
  projectId: string;
  name: string;
  source: string;
  target: string;
  created: string;
  status: Status;
  pages: number;
  error: string;
  tokensIn: number;
  tokensOut: number;
  cost: number;
  estimate: number;
  blocks: Block[];
}

export interface JobSummary extends Omit<Job, "blocks" | "tokensIn" | "tokensOut"> {
  total: number;
  done: number;
  attention: number;
}

export interface Project {
  id: string;
  name: string;
  created: string;
  documentCount: number;
}

export interface Settings {
  apiBase: string;
  model: string;
  timeoutSecs: number;
  concurrency: number;
  priceInput: number;
  priceCached: number;
  priceOutput: number;
  confirmAboveUsd: number;
  maxUsdPerDoc: number;
  python: string;
}

export interface Health {
  keySet: boolean;
  connected: boolean;
  keyValid: boolean;
  balance: string;
  model: string;
  message: string;
}

/** Hướng dẫn dịch và các bộ thuật ngữ mặc định của một dự án. */
export interface Guide {
  instructions: string;
  glossaries: string[];
}

export interface Glossary {
  id: string;
  name: string;
  group: string;
  updated: string;
  count: number;
  review: number;
}

export type TermStatus = "preferred" | "reference" | "keep" | "forbidden";

export const TERM_STATUS: Record<TermStatus, { label: string; hint: string }> = {
  preferred: { label: "Bắt buộc", hint: "Phải dùng đúng bản dịch; cảnh báo khi sai" },
  reference: { label: "Tham khảo", hint: "Gửi kèm cho mô hình, không cảnh báo (từ phổ biến, nhiều nghĩa)" },
  keep: { label: "Giữ nguyên", hint: "Giữ đúng chữ gốc (tên riêng, nhãn hiệu)" },
  forbidden: { label: "Cấm", hint: "Cột tiếng Việt là cách dịch không được dùng" },
};

export interface Term {
  id: number;
  glossaryId: string;
  source: string;
  target: string;
  variants: string[];
  status: TermStatus;
  caseSensitive: boolean;
  note: string;
  review: boolean;
  updated: string;
}

export interface TermQuery {
  text: string;
  status: "" | TermStatus;
  reviewOnly: boolean;
  offset: number;
  limit: number;
}

export interface TermPage {
  terms: Term[];
  total: number;
}

export interface ImportSummary {
  file: string;
  format: string;
  delimiter: string;
  lines: number;
  total: number;
  split: number;
  review: number;
  common: number;
  duplicates: number;
  problems: { line: number; text: string; reason: string }[];
  problemCount: number;
  sample: Term[];
}

export interface AppliedImport {
  glossaryId: string;
  result: { added: number; updated: number; skipped: number };
}

/** Kiểm tra thuật ngữ của một tài liệu (không gọi API). */
export interface TermCheck {
  flagged: number;
  retranslatable: number;
  estimate: number;
}

export interface DataLocation {
  dir: string;
  source: "argument" | "environment" | "chosen" | "default";
  defaultDir: string;
}

export type ExportFormat = "docx" | "pdf" | "pdf-bilingual" | "md";

export interface Overflow {
  id: number;
  page: number;
  scale: number;
}

export interface ExportReport {
  images: number;
  missingImages: number;
  shrunk: number;
  overflow: Overflow[];
}

export const ACTIVE: Status[] = ["queued", "reading", "translating"];
export const isActive = (status: Status) => ACTIVE.includes(status);

export const STATUS_LABEL: Record<Status, string> = {
  queued: "Đang chờ",
  reading: "Đang đọc PDF",
  translating: "Đang dịch",
  awaiting: "Chờ xác nhận",
  ready: "Đã dịch",
  partial: "Cần rà soát",
  error: "Gián đoạn",
};

export const LANG: Record<string, string> = { vi: "Tiếng Việt", en: "Tiếng Anh" };

export const KIND_LABEL: Record<Block["kind"], string> = {
  heading: "Tiêu đề",
  paragraph: "Đoạn văn",
  cell: "Ô bảng",
  bullet: "Danh sách",
  numbered: "Danh sách",
  unreadable: "Vùng ảnh",
  caption: "Chữ trên hình",
};

export function currentText(block: Block): string {
  return block.edited ?? block.machine ?? "";
}

/** Khối chỉ gồm phần sau của câu từ trang trước: bản dịch nằm ở khối trước. */
export const carriedOnly = (block: Block) => !!block.layout.cont && block.layout.sentences.length <= 1;

/** Giống Block::missing() phía Rust. */
/** Vùng bỏ qua trên trang (hệ tọa độ PDF); page = null: mọi trang. */
export interface SkipRegion {
  page: number | null;
  rect: Rect;
}

export function missing(block: Block): boolean {
  if (block.ignored) return false;
  if (block.kind === "unreadable") return true;
  if (carriedOnly(block)) return false;
  return !block.fixed && currentText(block).trim() === "";
}

export function formatUsd(value: number): string {
  return value < 0.01 ? `$${value.toFixed(4)}` : `$${value.toFixed(2)}`;
}

/** Thiếu bản dịch tính khi xuất: vùng ảnh không tính vì được chèn lại thành hình. */
export function missingText(block: Block): boolean {
  return block.kind !== "unreadable" && missing(block);
}

export const isMac = typeof navigator !== "undefined" && /Mac/i.test(navigator.userAgent);

export function needsAttention(block: Block): boolean {
  if (block.ignored) return false;
  return missing(block) || block.warning !== "" || block.retryError !== "";
}

/** Kế hoạch đọc lại PDF: giữ bao nhiêu khối, dịch lại bao nhiêu, chỉnh sửa tay nào không giữ được. */
export interface RereadPlan {
  kept: number;
  retranslate: number;
  lostEdits: number;
  estimate: number;
}
