import type { Block, Span } from "./types";

/**
 * Giữ vị trí câu khi văn bản đổi từ `before` sang `after` (một chỗ sửa liền mạch, như khi gõ).
 * Gõ ngay cuối câu thì câu đó dài ra; xóa lấn sang câu bên cạnh thì ranh giới co lại.
 */
export function shiftSpans(spans: Span[] | null, before: string, after: string): Span[] | null {
  if (!spans || before === after) return spans;
  const max = Math.min(before.length, after.length);
  let prefix = 0;
  while (prefix < max && before[prefix] === after[prefix]) prefix++;
  let suffix = 0;
  while (suffix < max - prefix && before[before.length - 1 - suffix] === after[after.length - 1 - suffix]) suffix++;
  const oldEnd = before.length - suffix;
  const newEnd = after.length - suffix;
  const delta = after.length - before.length;
  const mapStart = (s: number) => (s <= prefix ? s : s >= oldEnd ? s + delta : newEnd);
  const mapEnd = (e: number) => (e < prefix ? e : e >= oldEnd ? e + delta : newEnd);
  let previous = 0;
  return spans.map(([s, e]) => {
    const start = Math.max(mapStart(s), previous);
    const end = Math.min(Math.max(mapEnd(e), start), after.length);
    previous = end;
    return [start, end];
  });
}

/** Câu (chỉ số) giao với khoảng [from, to]; khoảng rỗng thì lấy câu chứa vị trí đó. */
export function sentencesAt(spans: Span[], from: number, to: number): number[] {
  const hits = spans.flatMap(([s, e], i) => (from === to ? (from >= s && from <= e ? [i] : []) : s < to && e > from ? [i] : []));
  return from === to ? hits.slice(0, 1) : hits;
}

/** Vị trí câu trong văn bản gốc của khối. */
export function sourceSpans(block: Block): Span[] {
  return block.layout.sentences.map((s) => [s.start, s.end]);
}

/** Cắt văn bản thành các đoạn: đoạn thuộc câu i có `index = i`, phần xen giữa có `index = null`. */
export function pieces(text: string, spans: Span[] | null): { text: string; index: number | null }[] {
  if (!spans || spans.length === 0) return [{ text, index: null }];
  const output: { text: string; index: number | null }[] = [];
  let cursor = 0;
  spans.forEach(([s, e], i) => {
    if (s > cursor) output.push({ text: text.slice(cursor, s), index: null });
    output.push({ text: text.slice(Math.max(s, cursor), e), index: i });
    cursor = Math.max(cursor, e);
  });
  if (cursor < text.length) output.push({ text: text.slice(cursor), index: null });
  return output;
}
