import type { Block, Rect, Span } from "./types";
import { currentText, missing } from "./types";

/** Một khối trong bản dịch của trang, kèm vị trí câu để đối chiếu. */
export interface Part {
  block: Block;
  text: string;
  spans: Span[] | null;
  missing: boolean;
}

export type PageRecord =
  | {
      type: "text";
      kind: Block["kind"];
      marker: string | null;
      level: number;
      bold: boolean;
      italic: boolean;
      font: string;
      align: string;
      parts: Part[];
    }
  | { type: "table"; rows: Part[][][] };

function part(block: Block): Part {
  const gap = block.kind === "unreadable" || missing(block);
  const label = block.kind === "unreadable" ? "[Hình ảnh — giữ nguyên khi xuất]" : "[Chưa có bản dịch]";
  return { block, text: gap ? label : currentText(block), spans: gap ? null : block.spans, missing: gap };
}

/** Dựng nội dung bản dịch của một trang, cùng quy tắc gom nhóm với phần xuất phía Rust. */
export function pageContents(blocks: Block[]): PageRecord[] {
  // Khối chữ bị bỏ qua (vùng đầu/chân trang…) không xuất nên cũng không hiện.
  const visible = blocks.filter((b) => b.kind === "unreadable" || !b.ignored);
  const output: PageRecord[] = [];
  let i = 0;
  while (i < visible.length) {
    const first = visible[i];
    let end = i;
    if (first.kind === "cell") {
      while (end < visible.length && visible[end].kind === "cell" && visible[end].table === first.table) end++;
      const cells = visible.slice(i, end);
      const rows = Math.max(...cells.map((c) => c.row ?? 0)) + 1;
      const cols = Math.max(...cells.map((c) => c.col ?? 0)) + 1;
      const grid: Part[][][] = Array.from({ length: rows }, () => Array.from({ length: cols }, () => []));
      for (const cell of cells) grid[cell.row ?? 0][cell.col ?? 0].push(part(cell));
      output.push({ type: "table", rows: grid });
    } else {
      while (end < visible.length && visible[end].kind !== "cell" && visible[end].group === first.group) end++;
      output.push({
        type: "text",
        kind: first.kind,
        marker: first.marker,
        level: first.layout.level || 2,
        bold: first.layout.bold,
        italic: first.layout.italic,
        font: first.layout.font ?? "",
        align: first.layout.align ?? "",
        parts: visible.slice(i, end).map(part),
      });
    }
    i = end;
  }
  return output;
}

// ---------- Khóa đối chiếu: "<id khối>:<số câu>" hoặc "<id khối>:*" (cả khối) ----------

export const sentenceKey = (block: Block, index: number | null) => `${block.id}:${index ?? "*"}`;

/** Câu dịch i của khối có đang được chọn không. */
export function targetActive(keys: Set<string>, block: Block, index: number | null): boolean {
  if (keys.has(`${block.id}:*`)) return true;
  if (index === null) return [...keys].some((k) => k.startsWith(`${block.id}:`));
  return keys.has(`${block.id}:${index}`);
}

/** Câu gốc i của khối có đang được chọn không (khối chưa có vị trí câu dịch thì sáng cả khối). */
export function sourceActive(keys: Set<string>, block: Block, index: number): boolean {
  return keys.has(`${block.id}:${index}`) || keys.has(`${block.id}:*`) || (!block.spans && [...keys].some((k) => k.startsWith(`${block.id}:`)));
}

/** Các khung trên trang PDF ứng với những câu đang chọn. */
export function highlightRects(keys: Set<string>, blocks: Block[]): Rect[] {
  const rects: Rect[] = [];
  for (const block of blocks) {
    const sentences = block.layout.sentences;
    const all = sentences.length ? sentences.flatMap((s) => s.rects) : block.layout.bbox ? [block.layout.bbox] : [];
    if (keys.has(`${block.id}:*`) || (!block.spans && [...keys].some((k) => k.startsWith(`${block.id}:`)))) {
      rects.push(...all);
      continue;
    }
    sentences.forEach((s, i) => {
      if (keys.has(`${block.id}:${i}`)) rects.push(...(s.rects.length ? s.rects : block.layout.bbox ? [block.layout.bbox] : []));
    });
  }
  return rects;
}

function overlaps(a: Rect, b: Rect, pad = 1): boolean {
  return a[0] < b[2] + pad && b[0] < a[2] + pad && a[1] < b[3] + pad && b[1] < a[3] + pad;
}

/** Các câu có khung giao với những vùng được bôi đen trên PDF. */
export function keysForRects(selection: Rect[], blocks: Block[]): string[] {
  const keys: string[] = [];
  for (const block of blocks) {
    const sentences = block.layout.sentences;
    if (sentences.length === 0) {
      if (block.layout.bbox && selection.some((r) => overlaps(r, block.layout.bbox!))) keys.push(sentenceKey(block, null));
      continue;
    }
    sentences.forEach((s, i) => {
      const rects = s.rects.length ? s.rects : block.layout.bbox ? [block.layout.bbox] : [];
      if (rects.some((rect) => selection.some((r) => overlaps(r, rect)))) keys.push(sentenceKey(block, i));
    });
  }
  return keys;
}
