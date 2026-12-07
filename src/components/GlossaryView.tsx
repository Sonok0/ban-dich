import { useEffect, useMemo, useState } from "react";
import { keepPreviousData, useQuery, useQueryClient } from "@tanstack/react-query";
import { ask, open, save } from "@tauri-apps/plugin-dialog";
import { api, errorMessage } from "../api";
import { useShell } from "../App";
import type { Glossary, ImportSummary, Term, TermQuery, TermStatus } from "../types";
import { TERM_STATUS } from "../types";
import { Button, Field, Modal, inputClass } from "./ui";
import { PromptDialog } from "./dialogs";

const PAGE = 200;
const STATUSES = Object.keys(TERM_STATUS) as TermStatus[];
const cell = "block w-full rounded border border-transparent bg-transparent px-1.5 py-1 text-sm hover:border-line focus:border-teal focus:bg-paper";

function blankTerm(glossaryId: string): Term {
  return { id: 0, glossaryId, source: "", target: "", variants: [], status: "preferred", caseSensitive: false, note: "", review: false, updated: "" };
}

/** Một dòng thuật ngữ sửa trực tiếp; lưu khi rời ô. */
function TermRow({ term, selected, onSelect, onSaved }: { term: Term; selected: boolean; onSelect: (on: boolean) => void; onSaved: (t: Term) => void }) {
  const { notify } = useShell();
  const [draft, setDraft] = useState(term);
  const [variants, setVariants] = useState(term.variants.join(", "));
  useEffect(() => {
    setDraft(term);
    setVariants(term.variants.join(", "));
  }, [term]);

  async function commit(next: Term) {
    const changed =
      next.source !== term.source || next.target !== term.target || next.status !== term.status || next.note !== term.note ||
      next.caseSensitive !== term.caseSensitive || next.review !== term.review || next.variants.join("\n") !== term.variants.join("\n");
    if (!changed || !next.source.trim() || (!next.target.trim() && next.status !== "keep")) return;
    try {
      onSaved(await api.saveTerm(next));
    } catch (error) {
      notify(errorMessage(error), "error");
      setDraft(term);
    }
  }
  const field = (key: "source" | "target" | "note") => (
    <input className={cell} value={draft[key]} onChange={(e) => setDraft({ ...draft, [key]: e.target.value })} onBlur={() => commit(draft)} />
  );
  return (
    <tr className={`border-b border-line align-top ${term.review ? "bg-[#fdf6e3]" : ""}`}>
      <td className="px-2 py-1.5"><input type="checkbox" checked={selected} onChange={(e) => onSelect(e.target.checked)} aria-label="Chọn" /></td>
      <td className="min-w-40">{field("source")}</td>
      <td className="min-w-40">{field("target")}</td>
      <td className="min-w-28">
        <input className={cell} value={variants} placeholder="—" onChange={(e) => setVariants(e.target.value)}
          onBlur={() => commit({ ...draft, variants: variants.split(",").map((v) => v.trim()).filter(Boolean) })} />
      </td>
      <td>
        <select className={`${cell} !w-32 pr-1`} value={draft.status} title={TERM_STATUS[draft.status].hint}
          onChange={(e) => { const next = { ...draft, status: e.target.value as TermStatus }; setDraft(next); commit(next); }}>
          {STATUSES.map((s) => <option key={s} value={s}>{TERM_STATUS[s].label}</option>)}
        </select>
      </td>
      <td className="px-1 py-1.5 text-center">
        <input type="checkbox" checked={draft.caseSensitive} title="Phân biệt hoa thường (viết tắt, tên riêng)"
          onChange={(e) => { const next = { ...draft, caseSensitive: e.target.checked }; setDraft(next); commit(next); }} />
      </td>
      <td className="min-w-48" title={term.note}>{field("note")}</td>
    </tr>
  );
}

export function GlossaryView({ glossaryId }: { glossaryId?: string }) {
  const { notify, navigate } = useShell();
  const queryClient = useQueryClient();
  const glossaries = useQuery({ queryKey: ["glossaries"], queryFn: api.listGlossaries });
  const [query, setQuery] = useState<TermQuery>({ text: "", status: "", reviewOnly: false, offset: 0, limit: PAGE });
  const [selected, setSelected] = useState<Set<number>>(new Set());
  const [creating, setCreating] = useState(false);
  const [renaming, setRenaming] = useState(false);
  const [importing, setImporting] = useState<ImportSummary | null>(null);
  const [adding, setAdding] = useState<Term | null>(null);

  const current = glossaries.data?.find((g) => g.id === glossaryId) ?? glossaries.data?.[0];
  useEffect(() => {
    setSelected(new Set());
    setQuery((q) => ({ ...q, offset: 0 }));
  }, [current?.id]);

  const page = useQuery({
    queryKey: ["terms", current?.id, query],
    queryFn: () => api.queryTerms(current!.id, query),
    enabled: !!current,
    placeholderData: keepPreviousData,
  });
  const refresh = async () => {
    await queryClient.invalidateQueries({ queryKey: ["terms"] });
    await queryClient.invalidateQueries({ queryKey: ["glossaries"] });
  };

  const groups = useMemo(() => {
    const map = new Map<string, Glossary[]>();
    for (const g of glossaries.data ?? []) map.set(g.group, [...(map.get(g.group) ?? []), g]);
    return [...map.entries()];
  }, [glossaries.data]);

  async function run(work: () => Promise<void>) {
    try {
      await work();
    } catch (error) {
      notify(errorMessage(error), "error");
    }
  }

  async function chooseImport() {
    const path = await open({
      title: "Nhập thuật ngữ", multiple: false, directory: false,
      filters: [{ name: "Bảng thuật ngữ", extensions: ["md", "txt", "csv", "tsv", "xlsx"] }],
    });
    if (typeof path !== "string") return;
    await run(async () => {
      notify("Đang đọc tệp thuật ngữ…");
      setImporting(await api.previewTermImport(path));
    });
  }

  async function exportCurrent() {
    if (!current) return;
    const path = await save({
      title: "Xuất bộ thuật ngữ", defaultPath: `${current.name.replace(/[\\/:*?"<>|]/g, "-")}.csv`,
      filters: [{ name: "CSV (mở bằng Excel)", extensions: ["csv"] }, { name: "Markdown", extensions: ["md"] }],
    });
    if (!path) return;
    await run(async () => notify(`Đã xuất ${await api.exportGlossary(current.id, path)} thuật ngữ.`));
  }

  async function removeCurrent() {
    if (!current || !(await ask(`Xóa bộ "${current.name}" và ${current.count} thuật ngữ? Các tài liệu đang dùng bộ này sẽ không còn dùng nó.`,
      { title: "Xóa bộ thuật ngữ", kind: "warning", okLabel: "Xóa", cancelLabel: "Hủy" }))) return;
    await run(async () => {
      await api.deleteGlossary(current.id);
      await refresh();
      await navigate({ name: "glossary" });
    });
  }

  async function bulk(action: "delete" | "reviewed" | TermStatus) {
    if (!current || !selected.size) return;
    const ids = [...selected];
    if (action === "delete" && !(await ask(`Xóa ${ids.length} thuật ngữ đã chọn?`, { title: "Xóa thuật ngữ", kind: "warning", okLabel: "Xóa", cancelLabel: "Hủy" }))) return;
    await run(async () => {
      if (action === "delete") await api.deleteTerms(current.id, ids);
      else if (action === "reviewed") await api.updateTerms(current.id, ids, null, true);
      else await api.updateTerms(current.id, ids, action, false);
      setSelected(new Set());
      await refresh();
    });
  }

  const terms = page.data?.terms ?? [];
  const total = page.data?.total ?? 0;
  const allSelected = terms.length > 0 && terms.every((t) => selected.has(t.id));

  return (
    <div className="flex h-full min-h-0 gap-4">
      <div className="flex w-56 shrink-0 flex-col">
        <h1 className="mb-3 text-xl font-semibold">Kho thuật ngữ</h1>
        <div className="mb-3 flex flex-col gap-2">
          <Button onClick={() => setCreating(true)}>＋ Tạo bộ mới</Button>
          <Button onClick={chooseImport}>Nhập tệp…</Button>
        </div>
        <div className="min-h-0 flex-1 overflow-auto rounded-lg border border-line bg-paper">
          {glossaries.data?.length === 0 && <p className="p-3 text-sm text-muted">Chưa có bộ nào. Tạo bộ mới hoặc nhập tệp .md, .txt, .csv, .xlsx.</p>}
          {groups.map(([group, items]) => (
            <div key={group}>
              {group && <div className="px-3 pt-2.5 pb-1 text-xs font-semibold tracking-wide text-muted uppercase">{group}</div>}
              {items.map((g) => (
                <button key={g.id} onClick={() => navigate({ name: "glossary", glossaryId: g.id })}
                  className={`flex w-full items-center justify-between px-3 py-2 text-left text-sm ${g.id === current?.id ? "bg-lime" : "hover:bg-well"}`}>
                  <span className="truncate">{g.name}</span>
                  <span className="ml-2 shrink-0 text-xs text-muted">{g.count}{g.review ? ` · ${g.review}⚑` : ""}</span>
                </button>
              ))}
            </div>
          ))}
        </div>
      </div>

      {current ? (
        <div className="flex min-w-0 flex-1 flex-col">
          <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
            <div className="min-w-0">
              <h2 className="truncate text-lg font-semibold">{current.name}</h2>
              <p className="text-sm text-muted">
                {current.count} thuật ngữ{current.group ? ` · nhóm ${current.group}` : ""}
                {current.review ? ` · ${current.review} mục cần xem lại` : ""}
              </p>
            </div>
            <div className="flex gap-2">
              <Button onClick={() => setRenaming(true)}>Đổi tên, nhóm</Button>
              <Button onClick={exportCurrent}>Xuất…</Button>
              <Button variant="danger" onClick={removeCurrent}>Xóa bộ</Button>
            </div>
          </div>

          <div className="mb-2 flex flex-wrap items-center gap-2">
            <input className={`${inputClass} !w-64`} placeholder="Tìm tiếng Anh, tiếng Việt, ghi chú…" value={query.text}
              onChange={(e) => setQuery({ ...query, text: e.target.value, offset: 0 })} />
            <select className={`${inputClass} !w-40`} value={query.status} onChange={(e) => setQuery({ ...query, status: e.target.value as TermQuery["status"], offset: 0 })}>
              <option value="">Mọi trạng thái</option>
              {STATUSES.map((s) => <option key={s} value={s}>{TERM_STATUS[s].label}</option>)}
            </select>
            <label className="flex items-center gap-1.5 text-sm">
              <input type="checkbox" checked={query.reviewOnly} onChange={(e) => setQuery({ ...query, reviewOnly: e.target.checked, offset: 0 })} />
              Chỉ mục cần xem lại
            </label>
            <Button className="ml-auto" variant="accent" onClick={() => setAdding(blankTerm(current.id))}>＋ Thêm thuật ngữ</Button>
          </div>

          {selected.size > 0 && (
            <div className="mb-2 flex flex-wrap items-center gap-2 rounded-md bg-well px-3 py-2 text-sm">
              <span className="font-medium">Đã chọn {selected.size}</span>
              <select className={`${inputClass} !w-44`} value="" onChange={(e) => e.target.value && bulk(e.target.value as TermStatus)}>
                <option value="">Đổi trạng thái…</option>
                {STATUSES.map((s) => <option key={s} value={s}>{TERM_STATUS[s].label}</option>)}
              </select>
              <Button onClick={() => bulk("reviewed")}>Đã xem lại</Button>
              <Button variant="danger" onClick={() => bulk("delete")}>Xóa</Button>
              <Button variant="ghost" onClick={() => setSelected(new Set())}>Bỏ chọn</Button>
            </div>
          )}

          <div className="min-h-0 flex-1 overflow-auto rounded-lg border border-line bg-paper">
            <table className="w-full border-collapse">
              <thead className="sticky top-0 z-10 bg-well text-left text-xs font-semibold text-muted">
                <tr>
                  <th className="w-8 px-2 py-2">
                    <input type="checkbox" checked={allSelected} aria-label="Chọn cả trang"
                      onChange={(e) => setSelected(e.target.checked ? new Set(terms.map((t) => t.id)) : new Set())} />
                  </th>
                  <th className="px-1.5">Tiếng Anh</th>
                  <th className="px-1.5">Tiếng Việt</th>
                  <th className="px-1.5">Cách viết khác</th>
                  <th className="w-32 px-1.5">Trạng thái</th>
                  <th className="px-1 text-center" title="Phân biệt hoa thường">Aa</th>
                  <th className="px-1.5">Ghi chú</th>
                </tr>
              </thead>
              <tbody>
                {terms.map((term) => (
                  <TermRow key={term.id} term={term} selected={selected.has(term.id)}
                    onSelect={(on) => setSelected((set) => { const next = new Set(set); if (on) next.add(term.id); else next.delete(term.id); return next; })}
                    onSaved={() => refresh()} />
                ))}
              </tbody>
            </table>
            {page.isSuccess && terms.length === 0 && <p className="p-4 text-sm text-muted">Không có thuật ngữ nào khớp.</p>}
          </div>
          <div className="mt-2 flex items-center justify-between text-sm text-muted">
            <span>{total ? `${query.offset + 1}–${Math.min(query.offset + PAGE, total)} / ${total}` : ""} · Hàng nền vàng: app tự tách khi nhập, cần xem lại.</span>
            <span className="flex gap-2">
              <Button disabled={query.offset === 0} onClick={() => setQuery({ ...query, offset: Math.max(0, query.offset - PAGE) })}>‹ Trước</Button>
              <Button disabled={query.offset + PAGE >= total} onClick={() => setQuery({ ...query, offset: query.offset + PAGE })}>Sau ›</Button>
            </span>
          </div>
        </div>
      ) : (
        <div className="flex-1" />
      )}

      {creating && (
        <PromptDialog title="Tạo bộ thuật ngữ" label="Tên bộ" onClose={() => setCreating(false)}
          onSubmit={(name) => run(async () => {
            const g = await api.createGlossary(name, "");
            await refresh();
            setCreating(false);
            await navigate({ name: "glossary", glossaryId: g.id });
          })} />
      )}
      {renaming && current && <RenameDialog glossary={current} onClose={() => setRenaming(false)} onDone={refresh} />}
      {adding && <AddTermDialog term={adding} onClose={() => setAdding(null)} onDone={refresh} />}
      {importing && (
        <ImportDialog summary={importing} glossaries={glossaries.data ?? []}
          onClose={() => setImporting(null)}
          onDone={async (id) => { setImporting(null); await refresh(); await navigate({ name: "glossary", glossaryId: id }); }} />
      )}
    </div>
  );
}

function RenameDialog({ glossary, onClose, onDone }: { glossary: Glossary; onClose: () => void; onDone: () => Promise<void> }) {
  const { notify } = useShell();
  const [name, setName] = useState(glossary.name);
  const [group, setGroup] = useState(glossary.group);
  return (
    <Modal title="Đổi tên, nhóm" onClose={onClose}
      footer={<>
        <Button onClick={onClose}>Hủy</Button>
        <Button variant="accent" disabled={!name.trim()} onClick={async () => {
          try { await api.updateGlossary(glossary.id, name, group); await onDone(); onClose(); } catch (e) { notify(errorMessage(e), "error"); }
        }}>Lưu</Button>
      </>}>
      <Field label="Tên bộ"><input className={inputClass} value={name} maxLength={80} onChange={(e) => setName(e.target.value)} /></Field>
      <Field label="Nhóm" hint="Để xếp gọn danh sách, ví dụ Sách, Kỹ thuật. Để trống nếu không cần.">
        <input className={inputClass} value={group} maxLength={40} onChange={(e) => setGroup(e.target.value)} />
      </Field>
    </Modal>
  );
}

function AddTermDialog({ term, onClose, onDone }: { term: Term; onClose: () => void; onDone: () => Promise<void> }) {
  const { notify } = useShell();
  const [draft, setDraft] = useState(term);
  const [variants, setVariants] = useState("");
  const valid = draft.source.trim() && (draft.target.trim() || draft.status === "keep");
  return (
    <Modal title="Thêm thuật ngữ" onClose={onClose}
      footer={<>
        <Button onClick={onClose}>Hủy</Button>
        <Button variant="accent" disabled={!valid} onClick={async () => {
          try {
            await api.saveTerm({ ...draft, variants: variants.split(",").map((v) => v.trim()).filter(Boolean) });
            await onDone();
            onClose();
          } catch (e) { notify(errorMessage(e), "error"); }
        }}>Thêm</Button>
      </>}>
      <Field label="Tiếng Anh"><input className={inputClass} value={draft.source} onChange={(e) => setDraft({ ...draft, source: e.target.value })} /></Field>
      <Field label="Tiếng Việt" hint={draft.status === "forbidden" ? "Cách dịch không được dùng." : draft.status === "keep" ? "Để trống: giữ nguyên chữ gốc." : undefined}>
        <input className={inputClass} value={draft.target} onChange={(e) => setDraft({ ...draft, target: e.target.value })} />
      </Field>
      <Field label="Cách viết khác" hint="Cách nhau bằng dấu phẩy, ví dụ: DOF, depth-of-field">
        <input className={inputClass} value={variants} onChange={(e) => setVariants(e.target.value)} />
      </Field>
      <Field label="Trạng thái" hint={TERM_STATUS[draft.status].hint}>
        <select className={inputClass} value={draft.status} onChange={(e) => setDraft({ ...draft, status: e.target.value as TermStatus })}>
          {STATUSES.map((s) => <option key={s} value={s}>{TERM_STATUS[s].label}</option>)}
        </select>
      </Field>
      <label className="flex items-center gap-2 text-sm">
        <input type="checkbox" checked={draft.caseSensitive} onChange={(e) => setDraft({ ...draft, caseSensitive: e.target.checked })} />
        Phân biệt hoa thường (viết tắt, tên riêng)
      </label>
    </Modal>
  );
}

function ImportDialog({ summary, glossaries, onClose, onDone }: {
  summary: ImportSummary; glossaries: Glossary[]; onClose: () => void; onDone: (id: string) => Promise<void>;
}) {
  const { notify } = useShell();
  const [target, setTarget] = useState<string>("new");
  const [name, setName] = useState(summary.file);
  const [overwrite, setOverwrite] = useState(false);
  const [busy, setBusy] = useState(false);

  async function apply() {
    setBusy(true);
    try {
      const done = await api.applyTermImport(target === "new" ? null : target, target === "new" ? name : null, overwrite);
      const r = done.result;
      notify(`Đã nhập: thêm ${r.added}${r.updated ? `, cập nhật ${r.updated}` : ""}${r.skipped ? `, bỏ qua ${r.skipped} mục trùng` : ""}.`);
      await onDone(done.glossaryId);
    } catch (e) {
      notify(errorMessage(e), "error");
    } finally {
      setBusy(false);
    }
  }

  return (
    <Modal wide title={`Nhập thuật ngữ — ${summary.file}.${summary.format}`} onClose={onClose}
      footer={<>
        <Button onClick={onClose}>Hủy</Button>
        <Button variant="accent" disabled={busy || summary.total === 0 || (target === "new" && !name.trim())} onClick={apply}>
          {busy ? "Đang nhập…" : `Nhập ${summary.total} thuật ngữ`}
        </Button>
      </>}>
      <ul className="mb-3 space-y-0.5 text-sm">
        <li>Đọc được <b>{summary.lines}</b> dòng{summary.delimiter && summary.format === "txt" ? ` (dấu tách: ${summary.delimiter})` : ""} → <b>{summary.total}</b> thuật ngữ.</li>
        {summary.split > 0 && <li>{summary.split} mục được tách từ các dòng nhiều vế ("a / b", viết tắt trong ngoặc).</li>}
        {summary.review > 0 && <li className="text-warn">{summary.review} mục app tự tách vế rút gọn; được đánh dấu "cần xem lại" (nền vàng).</li>}
        {summary.common > 0 && <li>{summary.common} từ đơn phổ biến (time, stop, subject…) đặt "Tham khảo" để tránh cảnh báo sai.</li>}
        {summary.duplicates > 0 && <li>{summary.duplicates} thuật ngữ lặp trong tệp: giữ dòng sau cùng.</li>}
        {summary.problemCount > 0 && <li className="text-warn">{summary.problemCount} dòng không đọc được (xem bên dưới).</li>}
      </ul>
      <div className="mb-3 max-h-64 overflow-auto rounded border border-line">
        <table className="w-full text-sm">
          <thead className="sticky top-0 bg-well text-left text-xs text-muted">
            <tr><th className="px-2 py-1">Tiếng Anh</th><th className="px-2">Tiếng Việt</th><th className="px-2">Trạng thái</th><th className="px-2">Ghi chú</th></tr>
          </thead>
          <tbody>
            {summary.sample.slice(0, 150).map((t, i) => (
              <tr key={i} className={`border-t border-line ${t.review ? "bg-[#fdf6e3]" : ""}`}>
                <td className="px-2 py-1">{t.source}{t.variants.length ? <span className="text-muted"> ({t.variants.join(", ")})</span> : null}</td>
                <td className="px-2">{t.target}</td>
                <td className="px-2 whitespace-nowrap">{TERM_STATUS[t.status].label}</td>
                <td className="px-2 text-xs text-muted">{t.note}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      {summary.problems.length > 0 && (
        <details className="mb-3 text-sm">
          <summary className="cursor-pointer text-warn">Dòng không đọc được</summary>
          <ul className="mt-1 max-h-32 overflow-auto text-xs">
            {summary.problems.map((p, i) => <li key={i}>Dòng {p.line}: {p.reason}{p.text ? ` — ${p.text}` : ""}</li>)}
          </ul>
        </details>
      )}
      <Field label="Nhập vào">
        <select className={inputClass} value={target} onChange={(e) => setTarget(e.target.value)}>
          <option value="new">Bộ mới</option>
          {glossaries.map((g) => <option key={g.id} value={g.id}>{g.name} ({g.count})</option>)}
        </select>
      </Field>
      {target === "new" ? (
        <Field label="Tên bộ mới"><input className={inputClass} value={name} maxLength={80} onChange={(e) => setName(e.target.value)} /></Field>
      ) : (
        <Field label="Thuật ngữ đã có trong bộ">
          <select className={inputClass} value={overwrite ? "overwrite" : "keep"} onChange={(e) => setOverwrite(e.target.value === "overwrite")}>
            <option value="keep">Giữ bản đang có, bỏ qua dòng trùng</option>
            <option value="overwrite">Thay bằng bản trong tệp</option>
          </select>
        </Field>
      )}
    </Modal>
  );
}
