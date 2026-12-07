import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { ask } from "@tauri-apps/plugin-dialog";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { api, errorMessage, isConflict } from "../api";
import { useShell } from "../App";
import type { Block, ExportReport, Job, Span } from "../types";
import { KIND_LABEL, LANG, currentText, formatUsd, isActive, needsAttention } from "../types";
import { Marked } from "./Rich";
import { pieces, sentencesAt, shiftSpans, sourceSpans } from "../spans";
import { useJobActions } from "../useJobActions";
import { Button, Progress, StatusBadge } from "./ui";
import { CandidateDialog, MoveDialog } from "./dialogs";
import { JobTermsDialog } from "./JobTermsDialog";
import { ExportDialog, OverflowDialog } from "./ExportDialog";

interface Draft {
  blockId: number;
  text: string;
  revision: number;
  spans: Span[] | null;
}

type Note = { tone: "info" | "warn"; text: string; conflict?: boolean } | null;

const MARK = "rounded-sm bg-[#cfe6a0] text-ink";

function replaceBlock(job: Job | undefined, block: Block): Job | undefined {
  return job && { ...job, blocks: job.blocks.map((b) => (b.id === block.id ? block : b)) };
}

/** Các câu (chỉ số) có phần tử [data-s] nằm trong vùng đang bôi đen bên trong `root`. */
function selectedIndices(root: HTMLElement): number[] | null {
  const selection = window.getSelection();
  if (!selection || selection.rangeCount === 0 || !root.contains(selection.anchorNode)) return null;
  const range = selection.getRangeAt(0);
  const nodes = [...root.querySelectorAll<HTMLElement>("[data-s]")];
  if (range.collapsed) {
    const element = (range.startContainer.nodeType === 1 ? range.startContainer : range.startContainer.parentElement) as HTMLElement | null;
    const hit = element?.closest<HTMLElement>("[data-s]");
    return hit ? [Number(hit.dataset.s)] : [];
  }
  return nodes.filter((n) => range.intersectsNode(n)).map((n) => Number(n.dataset.s));
}

export function EditorView({ jobId, initialPage }: { jobId: string; initialPage?: number }) {
  const { navigate, setLeaveGuard, notify } = useShell();
  const queryClient = useQueryClient();
  const actions = useJobActions();
  const jobQuery = useQuery({ queryKey: ["job", jobId], queryFn: () => api.getJob(jobId) });
  const job = jobQuery.data;

  const [page, setPage] = useState(initialPage ? String(initialPage) : "all");
  const [attentionOnly, setAttentionOnly] = useState(false);
  const [selectedId, setSelectedId] = useState<number | null>(null);
  const [draft, setDraftState] = useState<Draft | null>(null);
  const [note, setNote] = useState<Note>(null);
  const [active, setActive] = useState<number[]>([]);
  const [candidateOpen, setCandidateOpen] = useState(false);
  const [moving, setMoving] = useState(false);
  const [termsOpen, setTermsOpen] = useState(false);
  const [exportOpen, setExportOpen] = useState(false);
  const [overflow, setOverflow] = useState<ExportReport | null>(null);
  const draftRef = useRef<Draft | null>(null);
  const saving = useRef<Promise<boolean>>(Promise.resolve(true));
  const sourcePane = useRef<HTMLDivElement>(null);
  const textarea = useRef<HTMLTextAreaElement>(null);
  const backdrop = useRef<HTMLDivElement>(null);

  const setDraft = useCallback((value: Draft | null) => {
    draftRef.current = value;
    setDraftState(value);
  }, []);

  const blocks = job?.blocks ?? [];
  const rows = useMemo(
    () => blocks.filter((b) => (page === "all" || String(b.page) === page) && (!attentionOnly || needsAttention(b))),
    [blocks, page, attentionOnly],
  );
  const selected = blocks.find((b) => b.id === selectedId) ?? null;

  useEffect(() => {
    if (!draftRef.current && (selectedId === null || !rows.some((b) => b.id === selectedId))) {
      setSelectedId(rows[0]?.id ?? null);
    }
  }, [rows, selectedId]);

  /** Lưu nháp ngay. Trả về false nếu lưu thất bại (nháp được giữ lại). */
  const flush = useCallback((): Promise<boolean> => {
    saving.current = saving.current.then(async () => {
      const pending = draftRef.current;
      if (!pending) return true;
      try {
        const block = await api.editBlock(jobId, pending.blockId, pending.text, pending.revision, pending.spans);
        queryClient.setQueryData<Job>(["job", jobId], (old) => replaceBlock(old, block));
        const latest = draftRef.current;
        // Người dùng gõ tiếp trong lúc lưu: giữ phần mới, cập nhật số phiên bản.
        setDraft(latest && latest !== pending && latest.blockId === pending.blockId ? { ...latest, revision: block.revision } : null);
        setNote({ tone: block.warning ? "warn" : "info", text: block.warning || "Đã lưu chỉnh sửa" });
        return true;
      } catch (error) {
        setNote({ tone: "warn", text: errorMessage(error), conflict: isConflict(error) });
        return false;
      }
    });
    return saving.current;
  }, [jobId, queryClient, setDraft]);

  useEffect(() => {
    if (!draft) return;
    const timer = window.setTimeout(() => void flush(), 600);
    return () => window.clearTimeout(timer);
  }, [draft, flush]);

  const leaveGuard = useCallback(async () => {
    if (await flush()) return true;
    const discard = await ask("Chưa lưu được chỉnh sửa của đoạn đang mở. Bỏ chỉnh sửa này và tiếp tục?", {
      title: "Chỉnh sửa chưa lưu", kind: "warning", okLabel: "Bỏ chỉnh sửa", cancelLabel: "Ở lại",
    });
    if (discard) setDraft(null);
    return discard;
  }, [flush, setDraft]);

  useEffect(() => {
    setLeaveGuard(leaveGuard);
    return () => setLeaveGuard(null);
  }, [leaveGuard, setLeaveGuard]);

  useEffect(() => {
    const unlisten = getCurrentWindow().onCloseRequested(async (event) => {
      if (!(await leaveGuard())) event.preventDefault();
    });
    return () => {
      unlisten.then((stop) => stop());
    };
  }, [leaveGuard]);

  async function select(id: number) {
    if (id === selectedId) return;
    if (!(await flush())) return;
    setSelectedId(id);
    setActive([]);
    setNote(null);
  }

  function reload() {
    setDraft(null);
    setNote(null);
    void jobQuery.refetch();
  }

  async function run<T>(task: () => Promise<T>, done?: (value: T) => void) {
    if (!(await flush())) return;
    try {
      const value = await task();
      done?.(value);
    } catch (error) {
      notify(errorMessage(error), "error");
    }
  }

  const updateBlock = (block: Block) => queryClient.setQueryData<Job>(["job", jobId], (old) => replaceBlock(old, block));

  if (jobQuery.isError) {
    return (
      <div className="p-6 text-warn">
        {errorMessage(jobQuery.error)} <Button onClick={() => navigate({ name: "project", projectId: "default" })}>Về danh sách</Button>
      </div>
    );
  }
  if (!job) return <div className="p-6 text-muted">Đang mở tài liệu…</div>;

  const busy = isActive(job.status);
  const done = blocks.filter((b) => b.state !== "pending").length;
  const attention = blocks.filter(needsAttention).length;
  const canResume = job.status === "error" || (job.status === "partial" && blocks.some((b) => b.state === "error" || b.state === "pending"));
  const editable = !!selected && !selected.fixed && selected.kind !== "unreadable" && selected.state !== "pending";
  const ownDraft = selected && draft?.blockId === selected.id ? draft : null;
  const targetText = selected
    ? ownDraft
      ? ownDraft.text
      : selected.kind === "unreadable"
        ? "Vùng ảnh: khi xuất Word/Markdown, hình được chèn nguyên từ PDF gốc. Chữ nằm trong ảnh (nếu có) chưa được dịch."
        : currentText(selected)
    : "";
  const targetSpans: Span[] | null = selected && selected.kind !== "unreadable" ? (ownDraft ? ownDraft.spans : selected.spans) : null;
  const sentenceCount = selected?.layout.sentences.length ?? 0;
  const wholeOnly = !!selected && sentenceCount > 0 && !targetSpans && active.length > 0;
  const blockNote: Note = note ?? (selected
    ? selected.retrying
      ? { tone: "info", text: "Đang dịch lại…" }
      : selected.kind === "unreadable" && selected.ignored
        ? { tone: "info", text: "Đã xem: giữ nguyên ảnh khi xuất, không tính là cần rà soát." }
        : selected.ignored
          ? { tone: "info", text: "Nằm trong vùng bỏ qua: không dịch, không xuất. Gỡ vùng ở màn Xem trước → Vùng bỏ qua." }
        : selected.retryError || selected.warning
          ? { tone: "warn", text: selected.retryError || selected.warning }
          : { tone: "info", text: selected.revision ? "Đã lưu chỉnh sửa" : selected.fixed ? "Giữ nguyên như bản gốc" : "Bản dịch máy" }
    : null);

  function onSourceSelect() {
    if (!sourcePane.current) return;
    const indices = selectedIndices(sourcePane.current);
    if (indices !== null) setActive(indices);
  }

  function onTargetSelect() {
    const element = textarea.current;
    if (!element || !selected || document.activeElement !== element) return;
    if (targetSpans) setActive(sentencesAt(targetSpans, element.selectionStart, element.selectionEnd));
    else if (sentenceCount > 0) setActive(element.selectionStart !== element.selectionEnd ? selected.layout.sentences.map((_, i) => i) : []);
  }

  function onTargetChange(value: string) {
    if (!selected) return;
    const before = ownDraft ? ownDraft.text : currentText(selected);
    const spans = ownDraft ? ownDraft.spans : selected.spans;
    setDraft({
      blockId: selected.id,
      text: value,
      revision: ownDraft ? ownDraft.revision : selected.revision,
      spans: shiftSpans(spans, before, value),
    });
  }

  return (
    <section className="flex h-full flex-col">
      <div className="mb-3 flex items-start justify-between gap-4">
        <div className="min-w-0">
          <button className="text-sm text-teal hover:underline" onClick={() => navigate({ name: "project", projectId: job.projectId })}>
            ← Danh sách tài liệu
          </button>
          <h1 className="truncate text-xl font-bold">{job.name}</h1>
          <p className="text-sm text-muted">
            {LANG[job.source]} → {LANG[job.target]}
            {job.cost > 0 && <> · Chi phí {formatUsd(job.cost)} ({(job.tokensIn + job.tokensOut).toLocaleString("vi-VN")} token)</>}
          </p>
        </div>
        <div className="flex shrink-0 flex-wrap justify-end gap-2">
          <Button variant="danger" onClick={() => run(() => actions.deleteJob(jobId, job.projectId))}>Xóa tài liệu</Button>
          <Button onClick={() => run(async () => setMoving(true))}>Chuyển dự án</Button>
          <Button onClick={() => setTermsOpen(true)} title="Chọn bộ thuật ngữ cho tài liệu này">Thuật ngữ</Button>
          <Button disabled={busy || !blocks.length || isActive(job.status)} onClick={() => run(() => actions.rereadJob(jobId))}>
            Đọc lại định dạng
          </Button>
          <Button onClick={() => navigate({ name: "preview", jobId, page: selected?.page ?? 1 })} disabled={!job.pages}>Xem trước</Button>
          <Button variant="accent" disabled={busy || !blocks.length} onClick={() => setExportOpen(true)}>Xuất…</Button>
        </div>
      </div>

      {job.status === "awaiting" && (
        <div className="mb-3 flex items-center gap-3 rounded-lg border border-[#e6d28a] bg-[#fdf6dc] px-4 py-2.5 text-sm">
          <span>
            Đã đọc xong PDF ({job.pages} trang, {blocks.length} khối). Ước tính chi phí dịch khoảng <b>{formatUsd(job.estimate)}</b> — thường thấp hơn, vì app ước tính dư.
          </span>
          <span className="flex-1" />
          <Button variant="accent" onClick={() => run(() => actions.resume(jobId))}>Bắt đầu dịch</Button>
        </div>
      )}

      <div className="mb-2 flex flex-wrap items-center gap-3 text-sm">
        <label className="flex items-center gap-1.5">
          Trang
          <select className="rounded-md border border-[#b9ccbf] bg-paper px-2 py-1" value={page} onChange={(e) => run(async () => setPage(e.target.value))}>
            <option value="all">Mọi trang</option>
            {Array.from({ length: job.pages }, (_, i) => <option key={i + 1} value={String(i + 1)}>{i + 1}</option>)}
          </select>
        </label>
        <label className="flex items-center gap-1.5">
          <input type="checkbox" checked={attentionOnly} onChange={(e) => run(async () => setAttentionOnly(e.target.checked))} />
          Cần rà soát
        </label>
        <StatusBadge status={job.status} />
        <span className="text-muted">
          {job.error || (busy ? `${done}/${blocks.length} khối đã xử lý` : `${job.pages} trang · ${attention} khối cần rà soát`)}
        </span>
        {canResume && <Button onClick={() => run(() => actions.resume(jobId))}>Tiếp tục dịch</Button>}
      </div>
      {busy && <div className="mb-2"><Progress value={done} max={blocks.length} /></div>}

      <div className="flex min-h-0 flex-1 gap-3">
        <div className="w-56 shrink-0 overflow-auto rounded-lg border border-line bg-paper" role="listbox" aria-label="Danh sách khối">
          {rows.length === 0 && <p className="p-3 text-sm text-muted">{blocks.length ? "Không có khối phù hợp bộ lọc." : "Đang đọc PDF…"}</p>}
          {rows.map((block) => (
            <button
              key={block.id}
              role="option"
              aria-selected={block.id === selectedId}
              onClick={() => select(block.id)}
              className={`flex w-full items-center gap-2 border-b border-line px-3 py-2 text-left text-sm ${block.id === selectedId ? "bg-[#dceee1]" : "hover:bg-well"}`}
            >
              <span className="w-8 shrink-0 text-center text-xs text-muted">{block.page}</span>
              <span className={`truncate ${block.ignored ? "text-muted line-through" : ""}`}>
                {KIND_LABEL[block.kind]}
                {block.kind === "cell" && block.row !== null && block.col !== null && ` ${block.row + 1}.${block.col + 1}`}
              </span>
              {needsAttention(block) && <span className="ml-auto text-warn" title="Cần rà soát">!</span>}
              {block.state === "pending" && <span className="ml-auto text-xs text-muted">…</span>}
            </button>
          ))}
        </div>

        <div className="flex min-w-0 flex-1 flex-col">
          <div className="mb-2 flex items-center gap-2 text-sm font-semibold">
            <span>{selected ? `Trang ${selected.page} / ${KIND_LABEL[selected.kind]}` : "Chưa chọn khối"}</span>
            {selected?.context && selected.context !== selected.source && <span className="truncate font-normal text-muted">· {selected.context}</span>}
            {selected?.layout.cont && (
              <span className="font-normal text-muted" title="Câu đầu khối này là phần sau của câu ở cuối trang trước; câu đó được dịch nguyên câu ở khối trước.">
                · nối tiếp trang trước
              </span>
            )}
            {selected?.layout.carry && (
              <span className="font-normal text-muted" title={`Câu cuối được dịch nguyên câu, gồm cả phần ở đầu trang sau: “${selected.layout.carry}”`}>
                · câu cuối nối sang trang sau
              </span>
            )}
            <span className="flex-1" />
            <span className="font-normal text-muted">
              {active.length > 0
                ? wholeOnly ? "Đoạn này chỉ đối chiếu được cả khối" : `Đang đối chiếu ${active.length} câu`
                : sentenceCount > 1 ? "Bôi đen hoặc bấm vào một câu để thấy câu tương ứng" : ""}
            </span>
          </div>
          <div className="grid min-h-0 flex-1 grid-cols-2 gap-3">
            <div className="flex min-h-0 flex-col rounded-lg border border-line bg-paper">
              <div className="px-3 pt-2.5 pb-1.5 text-sm font-semibold">Văn bản gốc</div>
              <div
                ref={sourcePane}
                onMouseUp={onSourceSelect}
                onKeyUp={onSourceSelect}
                className={`selectable mx-2 mb-2 flex-1 overflow-auto rounded-md bg-well p-3 text-[15px] leading-relaxed whitespace-pre-wrap ${selected?.layout.bold ? "font-semibold" : ""} ${selected?.layout.italic ? "italic" : ""}`}
              >
                {selected && selected.source
                  ? (() => {
                      let offset = 0;
                      const marks = selected.layout.marks ?? [];
                      return pieces(selected.source, sourceSpans(selected)).map((piece, i) => {
                        const start = offset;
                        offset += piece.text.length;
                        const body = <Marked text={piece.text} offset={start} marks={marks} />;
                        return piece.index === null ? (
                          <span key={i}>{body}</span>
                        ) : (
                          <span key={i} data-s={piece.index} className={active.includes(piece.index) || wholeOnly ? MARK : ""}>{body}</span>
                        );
                      });
                    })()
                  : selected?.kind === "unreadable" ? "Trang/vùng này không có lớp chữ." : ""}
              </div>
            </div>
            <div className="flex min-h-0 flex-col rounded-lg border border-line bg-paper">
              <div className="flex items-baseline justify-between px-3 pt-2.5 pb-1.5 text-sm font-semibold">
                <span>Bản dịch</span>
                {(selected?.layout.marks?.length || targetText.includes("*")) ? (
                  <span className="text-xs font-normal text-muted">**đậm** · *nghiêng*</span>
                ) : null}
              </div>
              <div className="relative mx-2 mb-2 flex-1 overflow-hidden rounded-md border border-line focus-within:outline-2 focus-within:outline-teal">
                {/* Lớp nền vẽ phần sáng của câu, nằm dưới ô nhập trong suốt. */}
                <div
                  ref={backdrop}
                  aria-hidden
                  className="pointer-events-none absolute inset-0 overflow-hidden p-3 text-[15px] leading-relaxed break-words whitespace-pre-wrap text-transparent"
                >
                  {pieces(targetText, targetSpans).map((piece, i) => {
                    const lit = piece.index === null ? wholeOnly && !targetSpans : active.includes(piece.index);
                    return <span key={i} className={lit ? "rounded-sm bg-[#cfe6a0]" : ""}>{piece.text}</span>;
                  })}
                  {"\n"}
                </div>
                <textarea
                  ref={textarea}
                  className="relative h-full w-full resize-none bg-transparent p-3 text-[15px] leading-relaxed break-words outline-none disabled:text-muted"
                  value={targetText}
                  disabled={!editable || note?.conflict}
                  aria-label="Bản dịch"
                  onChange={(e) => onTargetChange(e.target.value)}
                  onSelect={onTargetSelect}
                  onScroll={(e) => backdrop.current && (backdrop.current.scrollTop = e.currentTarget.scrollTop)}
                  onKeyDown={(e) => {
                    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "s") {
                      e.preventDefault();
                      void flush();
                    }
                  }}
                />
              </div>
            </div>
          </div>

          <div className="mt-3 flex flex-wrap items-center gap-2">
            <Button
              disabled={!selected}
              onClick={() => selected && run(() => navigate({ name: "preview", jobId, page: selected.page, focus: { blockId: selected.id, sentences: active } }))}
            >
              {active.length ? "Xem câu này trên PDF" : "Xem trang PDF"}
            </Button>
            {selected?.kind === "unreadable" ? (
              <Button onClick={() => run(() => api.setIgnored(jobId, selected.id, !selected.ignored), updateBlock)}>
                {selected.ignored ? "Bỏ đánh dấu đã xem" : "Đã xem, giữ nguyên ảnh"}
              </Button>
            ) : (
              <Button disabled={!selected || selected.fixed || selected.retrying || busy} onClick={() => selected && run(() => api.retryBlock(jobId, selected.id), updateBlock)}>
                Dịch lại khối
              </Button>
            )}
            {selected?.candidate && <Button variant="accent" onClick={() => run(async () => setCandidateOpen(true))}>Bản dịch mới</Button>}
            {draft && <span className="text-sm text-muted">Chưa lưu…</span>}
          </div>
          {blockNote && (
            <div className={`mt-2 flex items-center gap-2 text-sm ${blockNote.tone === "warn" ? "text-warn" : "text-muted"}`}>
              <span>{blockNote.text}</span>
              {blockNote.conflict && <Button onClick={reload}>Tải lại (bỏ chỉnh sửa chưa lưu)</Button>}
            </div>
          )}
        </div>
      </div>

      {candidateOpen && selected?.candidate && (
        <CandidateDialog
          current={currentText(selected)}
          candidate={selected.candidate}
          onClose={() => setCandidateOpen(false)}
          onResolve={(apply) => {
            setCandidateOpen(false);
            void run(() => api.resolveCandidate(jobId, selected.id, selected.revision, apply), updateBlock);
          }}
        />
      )}
      {exportOpen && (
        <ExportDialog onClose={() => setExportOpen(false)}
          onPick={(format) => { setExportOpen(false); void run(() => actions.exportJob(jobId, format, setOverflow)); }} />
      )}
      {overflow && (
        <OverflowDialog report={overflow} blocks={blocks} busy={busy || isActive(job.status)} onClose={() => setOverflow(null)}
          onGo={(id) => { setOverflow(null); void select(id); }}
          onConcise={(ids) => run(async () => {
            const n = await api.retranslateConcise(jobId, ids);
            setOverflow(null);
            await queryClient.invalidateQueries({ queryKey: ["job", jobId] });
            notify(`Đang dịch gọn lại ${n} đoạn. Xong thì xuất PDF lại.`);
          })} />
      )}
      {termsOpen && <JobTermsDialog jobId={jobId} busy={busy || isActive(job.status)} onClose={() => setTermsOpen(false)} />}
      {moving && (
        <MoveDialog currentProjectId={job.projectId} onClose={() => setMoving(false)} onSubmit={(target) => { setMoving(false); void actions.moveJob(jobId, target); }} />
      )}
    </section>
  );
}
