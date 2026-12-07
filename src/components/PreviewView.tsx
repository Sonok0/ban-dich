import { useEffect, useMemo, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import * as pdfjs from "pdfjs-dist";
import type { PageViewport, PDFDocumentLoadingTask, PDFDocumentProxy, RenderTask } from "pdfjs-dist";
import workerUrl from "pdfjs-dist/build/pdf.worker.min.mjs?url";
import { api, errorMessage } from "../api";
import { type Focus, useShell } from "../App";
import type { Block, Rect, SkipRegion } from "../types";
import { highlightRects, keysForRects, pageContents, type Part, sentenceKey, targetActive } from "../pageContents";
import { pieces } from "../spans";
import { Rich } from "./Rich";
import { Button, Modal } from "./ui";

pdfjs.GlobalWorkerOptions.workerSrc = workerUrl;

/** Tải PDF một lần cho mỗi tài liệu; pdf.js chạy trong web worker nên không chặn giao diện. */
function usePdf(jobId: string) {
  const [doc, setDoc] = useState<PDFDocumentProxy | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let cancelled = false;
    let task: PDFDocumentLoadingTask | null = null;
    api
      .pdfBytes(jobId)
      .then((buffer) => {
        if (cancelled) return null;
        task = pdfjs.getDocument({
          data: new Uint8Array(buffer),
          cMapUrl: "/pdfjs/cmaps/",
          cMapPacked: true,
          standardFontDataUrl: "/pdfjs/standard_fonts/",
          wasmUrl: "/pdfjs/wasm/",
          iccUrl: "/pdfjs/iccs/",
          // App tự đặt kích thước canvas: dựng trang ngay trên luồng giao diện như pdf.js 5.
          disableWorkerRendering: true,
        });
        return task.promise;
      })
      .then((value) => {
        if (value && !cancelled) setDoc(value);
      })
      .catch((e) => !cancelled && setError(errorMessage(e)));
    return () => {
      cancelled = true;
      // pdf.js 6: hủy qua tác vụ tải (PDFDocumentProxy không còn destroy()).
      void task?.destroy();
    };
  }, [jobId]);
  return { doc, error };
}

function boxStyle(viewport: PageViewport, rect: Rect) {
  const [x1, y1] = viewport.convertToViewportPoint(rect[0], rect[1]);
  const [x2, y2] = viewport.convertToViewportPoint(rect[2], rect[3]);
  return { left: Math.min(x1, x2) - 2, top: Math.min(y1, y2) - 2, width: Math.abs(x2 - x1) + 4, height: Math.abs(y2 - y1) + 4 };
}

/** Đổi các ô chữ nhật trên màn hình (vùng bôi đen) sang hệ tọa độ PDF. */
function toPdfRects(viewport: PageViewport, origin: DOMRect, rects: DOMRect[]): Rect[] {
  return rects
    .filter((r) => r.width > 0 && r.height > 0)
    .map((r) => {
      const [ax, ay] = viewport.convertToPdfPoint(r.left - origin.left, r.top - origin.top);
      const [bx, by] = viewport.convertToPdfPoint(r.right - origin.left, r.bottom - origin.top);
      return [Math.min(ax, bx), Math.min(ay, by), Math.max(ax, bx), Math.max(ay, by)] as Rect;
    });
}

function TranslatedPart({ part, keys }: { part: Part; keys: Set<string> }) {
  const { block } = part;
  if (part.missing || !part.spans) {
    const key = sentenceKey(block, null);
    const lit = targetActive(keys, block, null);
    return (
      <span data-k={key} className={`${lit ? "rounded-sm bg-[#cfe6a0]" : ""} ${part.missing ? "text-warn" : ""}`}>
        {part.missing ? part.text : <Rich text={part.text} />}
      </span>
    );
  }
  return (
    <>
      {pieces(part.text, part.spans).map((piece, i) =>
        piece.index === null ? (
          <span key={i}>
            <Rich text={piece.text} />
          </span>
        ) : (
          <span key={i} data-k={sentenceKey(block, piece.index)} className={targetActive(keys, block, piece.index) ? "rounded-sm bg-[#cfe6a0]" : ""}>
            <Rich text={piece.text} />
          </span>
        ),
      )}
    </>
  );
}

function Parts({ parts, keys }: { parts: Part[]; keys: Set<string> }) {
  return (
    <>
      {parts.map((part, i) => (
        <span key={part.block.id}>
          {i > 0 && " "}
          <TranslatedPart part={part} keys={keys} />
        </span>
      ))}
    </>
  );
}

export function PreviewView({ jobId, initialPage, focus }: { jobId: string; initialPage: number; focus?: Focus }) {
  const { navigate, notify } = useShell();
  const queryClient = useQueryClient();
  const job = useQuery({ queryKey: ["job", jobId], queryFn: () => api.getJob(jobId) });
  const skips = useQuery({ queryKey: ["skip", jobId], queryFn: () => api.skipRegions(jobId) });
  const [drawing, setDrawing] = useState(false);
  const [drag, setDrag] = useState<{ x0: number; y0: number; x1: number; y1: number } | null>(null);
  const [newRegion, setNewRegion] = useState<Rect | null>(null);
  const { doc, error } = usePdf(jobId);
  const [page, setPage] = useState(initialPage);
  const [fit, setFit] = useState(true);
  const [width, setWidth] = useState(0);
  const [viewport, setViewport] = useState<PageViewport | null>(null);
  const [renderError, setRenderError] = useState<string | null>(null);
  const [keys, setKeys] = useState<Set<string>>(() => {
    if (!focus) return new Set();
    return new Set(focus.sentences.length ? focus.sentences.map((i) => `${focus.blockId}:${i}`) : [`${focus.blockId}:*`]);
  });
  const [scrollTarget, setScrollTarget] = useState<"pdf" | "text" | null>(focus ? "pdf" : null);
  const canvas = useRef<HTMLCanvasElement>(null);
  const textLayer = useRef<HTMLDivElement>(null);
  const pageBox = useRef<HTMLDivElement>(null);
  const container = useRef<HTMLDivElement>(null);
  const translation = useRef<HTMLDivElement>(null);
  const count = doc?.numPages ?? job.data?.pages ?? 0;
  const blocks: Block[] = useMemo(() => (job.data?.blocks ?? []).filter((b) => b.page === page), [job.data, page]);
  const records = useMemo(() => pageContents(blocks), [blocks]);
  const rects = useMemo(() => highlightRects(keys, blocks), [keys, blocks]);

  useEffect(() => {
    const element = container.current;
    if (!element) return;
    const observer = new ResizeObserver(([entry]) => setWidth(Math.floor(entry.contentRect.width)));
    observer.observe(element);
    return () => observer.disconnect();
  }, []);

  // Dựng trang: canvas + lớp chữ trong suốt để bôi đen được.
  useEffect(() => {
    if (!doc || !canvas.current || !textLayer.current || width === 0 || page < 1 || page > doc.numPages) return;
    let task: RenderTask | null = null;
    let layer: pdfjs.TextLayer | null = null;
    let cancelled = false;
    setRenderError(null);
    doc.getPage(page).then((pdfPage) => {
      if (cancelled || !canvas.current || !textLayer.current) return;
      const base = pdfPage.getViewport({ scale: 1 });
      const scale = fit ? Math.max(0.2, (width - 24) / base.width) : 1.5;
      const view = pdfPage.getViewport({ scale });
      const ratio = window.devicePixelRatio || 1;
      const element = canvas.current;
      element.width = Math.floor(view.width * ratio);
      element.height = Math.floor(view.height * ratio);
      element.style.width = `${Math.floor(view.width)}px`;
      element.style.height = `${Math.floor(view.height)}px`;
      task = pdfPage.render({ canvas: element, viewport: view, transform: ratio !== 1 ? [ratio, 0, 0, ratio, 0, 0] : undefined });
      task.promise.catch((e) => {
        if (!cancelled && e?.name !== "RenderingCancelledException") setRenderError(errorMessage(e));
      });
      const host = textLayer.current;
      host.replaceChildren();
      host.style.setProperty("--total-scale-factor", String(scale));
      host.style.setProperty("--scale-factor", String(scale));
      host.style.setProperty("--scale-round-x", "1px");
      host.style.setProperty("--scale-round-y", "1px");
      layer = new pdfjs.TextLayer({ textContentSource: pdfPage.streamTextContent(), container: host, viewport: view });
      layer.render().catch(() => {});
      setViewport(view);
    });
    return () => {
      cancelled = true;
      task?.cancel();
      layer?.cancel();
    };
  }, [doc, page, fit, width]);

  // Cuộn tới phần vừa được làm sáng ở bên còn lại.
  useEffect(() => {
    if (scrollTarget === "pdf" && viewport && rects.length && container.current) {
      const top = Math.min(...rects.map((r) => boxStyle(viewport, r).top));
      container.current.scrollTo({ top: Math.max(0, top - 80), behavior: "smooth" });
      setScrollTarget(null);
    } else if (scrollTarget === "text" && translation.current) {
      const first = [...keys][0];
      translation.current.querySelector(`[data-k="${first}"]`)?.scrollIntoView({ block: "center", behavior: "smooth" });
      setScrollTarget(null);
    }
  }, [scrollTarget, viewport, rects, keys]);

  function onTranslationSelect() {
    const selection = window.getSelection();
    if (!selection || selection.rangeCount === 0 || !translation.current?.contains(selection.anchorNode)) return;
    const range = selection.getRangeAt(0);
    let found: string[];
    if (range.collapsed) {
      const node = range.startContainer.nodeType === 1 ? (range.startContainer as HTMLElement) : range.startContainer.parentElement;
      const hit = node?.closest<HTMLElement>("[data-k]");
      found = hit ? [hit.dataset.k!] : [];
    } else {
      found = [...translation.current.querySelectorAll<HTMLElement>("[data-k]")].filter((n) => range.intersectsNode(n)).map((n) => n.dataset.k!);
    }
    setKeys(new Set(found));
    if (found.length) setScrollTarget("pdf");
  }

  function onPdfSelect(event: React.MouseEvent) {
    if (!viewport || !pageBox.current) return;
    const origin = pageBox.current.getBoundingClientRect();
    const selection = window.getSelection();
    let area: Rect[];
    if (selection && selection.rangeCount > 0 && !selection.isCollapsed && textLayer.current?.contains(selection.anchorNode)) {
      area = toPdfRects(viewport, origin, [...selection.getRangeAt(0).getClientRects()]);
    } else {
      // Bấm (không kéo): lấy câu dưới con trỏ.
      const [x, y] = viewport.convertToPdfPoint(event.clientX - origin.left, event.clientY - origin.top);
      area = [[x, y, x, y]];
    }
    const found = keysForRects(area, blocks);
    setKeys(new Set(found));
    if (found.length) setScrollTarget("text");
  }

  async function saveSkips(regions: SkipRegion[]) {
    try {
      const result = await api.setSkipRegions(jobId, regions);
      queryClient.setQueryData(["skip", jobId], regions);
      await queryClient.invalidateQueries({ queryKey: ["job", jobId] });
      notify(
        `${result.skipped} khối đang bị bỏ qua (không dịch, không xuất).` +
          (result.untranslated ? ` ${result.untranslated} khối trở lại chưa có bản dịch: bấm Tiếp tục dịch ở màn hiệu chỉnh.` : ""),
      );
    } catch (error) {
      notify(errorMessage(error), "error");
    }
  }

  function startDraw(event: React.MouseEvent) {
    if (!drawing || !pageBox.current) return;
    event.preventDefault();
    const origin = pageBox.current.getBoundingClientRect();
    const x = event.clientX - origin.left, y = event.clientY - origin.top;
    setDrag({ x0: x, y0: y, x1: x, y1: y });
  }
  function moveDraw(event: React.MouseEvent) {
    if (!drag || !pageBox.current) return;
    const origin = pageBox.current.getBoundingClientRect();
    setDrag({ ...drag, x1: event.clientX - origin.left, y1: event.clientY - origin.top });
  }
  function endDraw() {
    if (!drag || !viewport) return;
    setDrag(null);
    if (Math.abs(drag.x1 - drag.x0) < 6 || Math.abs(drag.y1 - drag.y0) < 6) return;
    const [ax, ay] = viewport.convertToPdfPoint(Math.min(drag.x0, drag.x1), Math.min(drag.y0, drag.y1));
    const [bx, by] = viewport.convertToPdfPoint(Math.max(drag.x0, drag.x1), Math.max(drag.y0, drag.y1));
    setNewRegion([Math.min(ax, bx), Math.min(ay, by), Math.max(ax, bx), Math.max(ay, by)]);
  }
  const pageSkips = (skips.data ?? []).map((r, index) => ({ ...r, index })).filter((r) => r.page === null || r.page === page);

  const go = (next: number) => {
    if (count && next >= 1 && next <= count) {
      setPage(next);
      setKeys(new Set());
    }
  };

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if ((event.target as HTMLElement).tagName === "INPUT") return;
      if (event.key === "PageDown" || event.key === "ArrowRight") go(page + 1);
      if (event.key === "PageUp" || event.key === "ArrowLeft") go(page - 1);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  let numberCursor: number | null = null;

  return (
    <section className="flex h-full flex-col">
      <div className="mb-3 flex items-start justify-between gap-4">
        <div className="min-w-0">
          <button className="text-sm text-teal hover:underline" onClick={() => job.data && navigate({ name: "project", projectId: job.data.projectId })}>
            ← Danh sách tài liệu
          </button>
          <h1 className="truncate text-xl font-bold">{job.data?.name ?? "…"}</h1>
          <p className={`text-sm ${drawing ? "text-warn" : "text-muted"}`}>
            {drawing
              ? "Kéo chuột trên trang PDF để khoanh vùng không dịch (đầu trang, chân trang, số trang…). Bấm ✕ trên vùng để gỡ."
              : "Bôi đen hoặc bấm vào một câu ở bên nào, câu tương ứng ở bên kia sẽ sáng lên."}
          </p>
        </div>
        <Button variant="accent" onClick={() => navigate({ name: "editor", jobId, page })}>Hiệu chỉnh trang này</Button>
      </div>

      <div className="mb-3 flex items-center gap-2 text-sm">
        <Button disabled={page <= 1} onClick={() => go(page - 1)}>‹ Trang trước</Button>
        <span>Trang</span>
        <input
          type="number" min={1} max={count || 1} value={page} aria-label="Số trang"
          className="w-16 rounded-md border border-[#b9ccbf] bg-paper px-2 py-1"
          onChange={(e) => go(Number(e.target.value))}
        />
        <span className="text-muted">/ {count || "…"}</span>
        <Button disabled={!count || page >= count} onClick={() => go(page + 1)}>Trang sau ›</Button>
        {keys.size > 0 && <Button variant="ghost" onClick={() => setKeys(new Set())}>Bỏ chọn</Button>}
        <span className="flex-1" />
        <Button variant={drawing ? "accent" : "default"} onClick={() => { setDrawing(!drawing); setKeys(new Set()); }}
          title="Kéo chuột trên trang PDF để khoanh vùng không cần dịch: đầu trang, chân trang, số trang, logo…">
          {drawing ? "Xong vẽ vùng bỏ qua" : `Vùng bỏ qua${skips.data?.length ? ` (${skips.data.length})` : ""}`}
        </Button>
        <select className="rounded-md border border-[#b9ccbf] bg-paper px-2 py-1" value={fit ? "fit" : "actual"} onChange={(e) => setFit(e.target.value === "fit")}>
          <option value="fit">Vừa chiều rộng</option>
          <option value="actual">Phóng to</option>
        </select>
      </div>

      <div className="grid min-h-0 flex-1 grid-cols-2 gap-3">
        <div className="flex min-h-0 flex-col rounded-lg border border-line bg-paper">
          <div className="px-3 pt-2.5 pb-1.5 text-sm font-semibold">PDF gốc</div>
          <div ref={container} className="mx-2 mb-2 flex-1 overflow-auto rounded-md bg-[#e4ebe4] p-3">
            {(error || renderError) && <p className="text-sm text-warn">Không hiển thị được trang PDF: {error || renderError}</p>}
            {!doc && !error && <p className="text-sm text-muted">Đang mở PDF…</p>}
            <div ref={pageBox} className={`relative mx-auto w-fit bg-paper shadow ${drawing ? "cursor-crosshair select-none" : ""}`}
              onMouseDown={startDraw} onMouseMove={moveDraw}
              onMouseUp={(e) => (drawing ? endDraw() : onPdfSelect(e))} onMouseLeave={() => drawing && endDraw()}>
              <canvas ref={canvas} className="block" />
              {viewport &&
                pageSkips.map((region) => (
                  <div key={region.index} className="absolute z-20 border border-dashed border-warn bg-[repeating-linear-gradient(45deg,rgba(136,71,32,.12)_0_6px,transparent_6px_12px)]"
                    style={boxStyle(viewport, region.rect)} title={region.page === null ? "Vùng bỏ qua (mọi trang)" : "Vùng bỏ qua (trang này)"}>
                    <span className="absolute -top-2.5 left-1 rounded bg-warn px-1 text-[10px] leading-4 text-white">{region.page === null ? "mọi trang" : "trang này"}</span>
                    {drawing && (
                      <button className="absolute -top-2.5 -right-2.5 h-5 w-5 rounded-full bg-warn text-xs text-white" aria-label="Gỡ vùng bỏ qua"
                        onMouseDown={(e) => e.stopPropagation()} onMouseUp={(e) => e.stopPropagation()}
                        onClick={() => saveSkips((skips.data ?? []).filter((_, i) => i !== region.index))}>✕</button>
                    )}
                  </div>
                ))}
              {drag && (
                <div className="pointer-events-none absolute z-30 border-2 border-warn bg-warn/10"
                  style={{ left: Math.min(drag.x0, drag.x1), top: Math.min(drag.y0, drag.y1), width: Math.abs(drag.x1 - drag.x0), height: Math.abs(drag.y1 - drag.y0) }} />
              )}
              {viewport &&
                rects.map((rect, i) => (
                  <div key={i} className="pointer-events-none absolute rounded-sm border border-teal/60 bg-teal/20" style={boxStyle(viewport, rect)} />
                ))}
              <div ref={textLayer} className={`textLayer ${drawing ? "pointer-events-none" : ""}`} />
            </div>
          </div>
        </div>
        <div className="flex min-h-0 flex-col rounded-lg border border-line bg-paper">
          <div className="px-3 pt-2.5 pb-1.5 text-sm font-semibold">Bản dịch theo trang nguồn</div>
          <div
            ref={translation}
            onMouseUp={onTranslationSelect}
            onKeyUp={onTranslationSelect}
            className="selectable mx-2 mb-2 flex-1 overflow-auto p-4 text-[15px] leading-relaxed"
          >
            {records.length === 0 && <p className="text-muted">Trang này chưa có bản dịch.</p>}
            {records.map((record, index) => {
              if (record.type === "table") {
                numberCursor = null;
                return (
                  <table key={index} className="mb-4 w-full table-fixed border-collapse text-sm">
                    <tbody>
                      {record.rows.map((row, r) => (
                        <tr key={r}>
                          {row.map((cell, c) => (
                            <td key={c} className={`border border-[#9fb3a6] px-2 py-1.5 align-top ${r === 0 ? "bg-[#e8f1e8] font-semibold" : ""}`}>
                              <Parts parts={cell} keys={keys} />
                            </td>
                          ))}
                        </tr>
                      ))}
                    </tbody>
                  </table>
                );
              }
              let prefix = "";
              if (record.kind === "bullet") prefix = "•  ";
              if (record.kind === "numbered") {
                const match = record.marker?.match(/^(\d+)([.)])$/);
                numberCursor = match ? Number(match[1]) : (numberCursor ?? 0) + 1;
                prefix = `${record.marker ?? `${numberCursor}.`}  `;
              } else {
                numberCursor = null;
              }
              const font = { serif: "font-serif", sans: "font-sans", mono: "font-mono text-[13.5px]" }[record.font] ?? "";
              const align = { justify: "text-justify", center: "text-center", right: "text-right" }[record.align] ?? "";
              const list = prefix ? "pl-7 -indent-7" : "";
              const caption = record.kind === "caption" ? "text-center text-sm italic text-muted" : "";
              const style = `${record.bold ? "font-semibold" : ""} ${record.italic ? "italic" : ""} ${font} ${align} ${list} ${caption}`;
              if (record.kind === "heading") {
                return (
                  <h3 key={index} className={`mb-2 font-bold ${record.level === 1 ? "text-lg" : "text-base"} ${font}`}>
                    <Parts parts={record.parts} keys={keys} />
                  </h3>
                );
              }
              return (
                <p key={index} className={`mb-2.5 whitespace-pre-wrap ${style}`}>
                  {prefix}
                  <Parts parts={record.parts} keys={keys} />
                </p>
              );
            })}
          </div>
        </div>
      </div>
      {newRegion && (
        <Modal title="Thêm vùng bỏ qua" onClose={() => setNewRegion(null)}
          footer={<>
            <Button onClick={() => setNewRegion(null)}>Hủy</Button>
            <Button onClick={() => { const rect = newRegion; setNewRegion(null); void saveSkips([...(skips.data ?? []), { page, rect }]); }}>Chỉ trang {page}</Button>
            <Button variant="accent" onClick={() => { const rect = newRegion; setNewRegion(null); void saveSkips([...(skips.data ?? []), { page: null, rect }]); }}>Mọi trang</Button>
          </>}>
          <p className="text-sm">Khối chữ nằm phần lớn trong vùng này sẽ không được dịch và không xuất ra Word, PDF, Markdown.</p>
          <p className="mt-2 text-sm text-muted">Chọn "Mọi trang" cho đầu trang, chân trang, số trang lặp lại cùng vị trí. Sách in hai mặt có thể cần vẽ riêng cho trang chẵn và trang lẻ.</p>
        </Modal>
      )}
    </section>
  );
}
