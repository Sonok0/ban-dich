import type { ReactNode } from "react";
import { runs } from "../format";

/** Hiển thị dấu đậm (hai sao) và nghiêng (một sao) của bản dịch thành chữ đậm/nghiêng thật. */
export function Rich({ text }: { text: string }) {
  return (
    <>
      {runs(text).map((run, i) => {
        let node: ReactNode = run.text;
        if (run.italic) node = <em>{node}</em>;
        if (run.bold) node = <strong className="font-bold">{node}</strong>;
        return <span key={i}>{node}</span>;
      })}
    </>
  );
}

type Mark = { start: number; end: number; bold: boolean; italic: boolean };

/** Một đoạn của văn bản gốc (bắt đầu ở vị trí `offset`), tô đậm/nghiêng theo các mark của khối. */
export function Marked({ text, offset, marks }: { text: string; offset: number; marks: Mark[] }) {
  if (!marks.length) return <>{text}</>;
  const end = offset + text.length;
  const cuts = new Set([offset, end]);
  for (const m of marks) {
    if (m.start > offset && m.start < end) cuts.add(m.start);
    if (m.end > offset && m.end < end) cuts.add(m.end);
  }
  const points = [...cuts].sort((a, b) => a - b);
  return (
    <>
      {points.slice(0, -1).map((a, i) => {
        const b = points[i + 1];
        const mark = marks.find((m) => m.start <= a && m.end >= b);
        const piece = text.slice(a - offset, b - offset);
        if (!mark) return <span key={a}>{piece}</span>;
        return (
          <span key={a} className={`${mark.bold ? "font-bold" : ""} ${mark.italic ? "italic" : ""}`}>
            {piece}
          </span>
        );
      })}
    </>
  );
}
