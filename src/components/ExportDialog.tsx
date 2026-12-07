import { useState } from "react";
import type { Block, ExportFormat, ExportReport } from "../types";
import { currentText } from "../types";
import { Button, Modal } from "./ui";

const CHOICES: { value: ExportFormat; label: string; hint: string }[] = [
  { value: "docx", label: "Word (.docx)", hint: "Sửa tiếp được; dựng lại tiêu đề, danh sách, bảng, hình. Bố cục trang theo Word." },
  { value: "pdf", label: "PDF giữ bố cục", hint: "Giữ nguyên trang gốc (ảnh, cột, vị trí chữ), thay chữ bằng bản dịch. Cần PyMuPDF." },
  { value: "pdf-bilingual", label: "PDF song ngữ", hint: "Mỗi trang gốc kèm ngay sau là trang dịch giữ bố cục. Tiện để đối chiếu, in." },
  { value: "md", label: "Markdown (.md)", hint: "Văn bản thuần kèm thư mục hình; dùng cho wiki, ghi chú." },
];

export function ExportDialog({ onClose, onPick }: { onClose: () => void; onPick: (format: ExportFormat) => void }) {
  const [format, setFormat] = useState<ExportFormat>(() => {
    const saved = localStorage.getItem("exportFormat") as ExportFormat | null;
    return saved && CHOICES.some((c) => c.value === saved) ? saved : "docx";
  });
  return (
    <Modal title="Xuất bản dịch" onClose={onClose}
      footer={<>
        <Button onClick={onClose}>Hủy</Button>
        <Button variant="accent" onClick={() => { localStorage.setItem("exportFormat", format); onPick(format); }}>Chọn nơi lưu…</Button>
      </>}>
      <div className="flex flex-col gap-2">
        {CHOICES.map((choice) => (
          <label key={choice.value}
            className={`flex cursor-pointer gap-3 rounded-md border px-3 py-2.5 ${format === choice.value ? "border-teal bg-well" : "border-line hover:bg-well"}`}>
            <input type="radio" name="export-format" className="mt-1" checked={format === choice.value} onChange={() => setFormat(choice.value)} />
            <span>
              <span className="block text-sm font-semibold">{choice.label}</span>
              <span className="block text-xs text-muted">{choice.hint}</span>
            </span>
          </label>
        ))}
      </div>
    </Modal>
  );
}

/** Các đoạn quá dài so với khung trên trang PDF: xem từng đoạn hoặc cho dịch lại gọn hơn. */
export function OverflowDialog({ report, blocks, busy, onGo, onConcise, onClose }: {
  report: ExportReport; blocks: Block[]; busy: boolean;
  onGo: (id: number) => void; onConcise: (ids: number[]) => void; onClose: () => void;
}) {
  const rows = report.overflow.map((o) => ({ ...o, block: blocks.find((b) => b.id === o.id) }));
  const auto = rows.filter((r) => r.block && r.block.edited == null).map((r) => r.id);
  const edited = rows.length - auto.length;
  return (
    <Modal wide title="Đoạn quá dài so với khung" onClose={onClose}
      footer={<>
        <Button onClick={onClose}>Đóng</Button>
        <Button variant="accent" disabled={busy || auto.length === 0} onClick={() => onConcise(auto)}>Dịch gọn lại {auto.length} đoạn</Button>
      </>}>
      <p className="mb-3 text-sm text-muted">
        Các đoạn dưới đây dài hơn chỗ trống trên trang nên chữ bị co nhỏ hơn 80% cỡ gốc. Có thể rút gọn tay, hoặc cho mô hình dịch lại gọn hơn rồi xuất lại.
        {edited > 0 && ` ${edited} đoạn bạn đã sửa tay sẽ không bị dịch lại.`}
      </p>
      <div className="max-h-80 overflow-auto rounded-md border border-line">
        {rows.map((row) => (
          <div key={row.id} className="flex items-start gap-3 border-b border-line px-3 py-2 text-sm last:border-b-0">
            <span className="w-14 shrink-0 text-xs text-muted">Trang {row.page}</span>
            <span className="flex-1">
              <span className="line-clamp-2">{row.block ? currentText(row.block) : "—"}</span>
              <span className="text-xs text-warn">Cỡ chữ còn {Math.round(row.scale * 100)}%{row.block?.edited != null ? " · đã sửa tay" : ""}</span>
            </span>
            <Button onClick={() => onGo(row.id)}>Xem</Button>
          </div>
        ))}
      </div>
    </Modal>
  );
}
