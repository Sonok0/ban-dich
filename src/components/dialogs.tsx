import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { api } from "../api";
import { Button, Field, Modal, inputClass } from "./ui";

export function PromptDialog({ title, label, initial = "", onSubmit, onClose }: {
  title: string; label: string; initial?: string; onSubmit: (value: string) => void; onClose: () => void;
}) {
  const [value, setValue] = useState(initial);
  const valid = value.trim().length >= 1 && value.trim().length <= 80;
  return (
    <Modal
      title={title}
      onClose={onClose}
      footer={
        <>
          <Button onClick={onClose}>Hủy</Button>
          <Button variant="accent" disabled={!valid} onClick={() => onSubmit(value)}>Lưu</Button>
        </>
      }
    >
      <Field label={label} hint="Từ 1 đến 80 ký tự.">
        <input className={inputClass} value={value} maxLength={80} onChange={(e) => setValue(e.target.value)}
          onKeyDown={(e) => e.key === "Enter" && valid && onSubmit(value)} />
      </Field>
    </Modal>
  );
}

export function UploadDialog({ fileName, projectName, busy, onSubmit, onClose }: {
  fileName: string; projectName: string; busy: boolean; onSubmit: (source: string, target: string) => void; onClose: () => void;
}) {
  const [direction, setDirection] = useState("en-vi");
  const [source, target] = direction.split("-");
  return (
    <Modal
      title="Dịch tài liệu PDF"
      onClose={onClose}
      footer={
        <>
          <Button onClick={onClose}>Hủy</Button>
          <Button variant="accent" disabled={busy} onClick={() => onSubmit(source, target)}>
            {busy ? "Đang tải lên…" : "Dịch tài liệu"}
          </Button>
        </>
      }
    >
      <p className="font-semibold break-all">{fileName}</p>
      <p className="mb-4 text-sm text-muted">{projectName}</p>
      <Field label="Chiều dịch">
        <select className={inputClass} value={direction} onChange={(e) => setDirection(e.target.value)}>
          <option value="en-vi">Tiếng Anh → Tiếng Việt</option>
          <option value="vi-en">Tiếng Việt → Tiếng Anh</option>
        </select>
      </Field>
    </Modal>
  );
}

export function MoveDialog({ currentProjectId, onSubmit, onClose }: {
  currentProjectId: string; onSubmit: (projectId: string) => void; onClose: () => void;
}) {
  const projects = useQuery({ queryKey: ["projects"], queryFn: api.listProjects });
  const options = (projects.data ?? []).filter((p) => p.id !== currentProjectId);
  const [selected, setSelected] = useState<string>("");
  const target = selected || options[0]?.id || "";
  return (
    <Modal
      title="Chuyển tài liệu"
      onClose={onClose}
      footer={
        <>
          <Button onClick={onClose}>Hủy</Button>
          <Button variant="accent" disabled={!target} onClick={() => onSubmit(target)}>Chuyển</Button>
        </>
      }
    >
      {options.length === 0 ? (
        <p className="text-sm text-muted">Tạo thêm một dự án để chuyển tài liệu.</p>
      ) : (
        <Field label="Dự án đích">
          <select className={inputClass} value={target} onChange={(e) => setSelected(e.target.value)}>
            {options.map((p) => <option key={p.id} value={p.id}>{p.name}</option>)}
          </select>
        </Field>
      )}
    </Modal>
  );
}

export function CandidateDialog({ current, candidate, onResolve, onClose }: {
  current: string; candidate: string; onResolve: (apply: boolean) => void; onClose: () => void;
}) {
  return (
    <Modal
      wide
      title="Bản dịch mới"
      onClose={onClose}
      footer={
        <>
          <Button onClick={() => onResolve(false)}>Giữ bản hiện tại</Button>
          <Button variant="accent" onClick={() => onResolve(true)}>Áp dụng bản mới</Button>
        </>
      }
    >
      <div className="grid grid-cols-2 gap-3 text-sm">
        <div>
          <div className="mb-1 font-semibold">Bản bạn đã sửa</div>
          <div className="selectable max-h-72 overflow-auto rounded-md bg-well p-3 whitespace-pre-wrap">{current}</div>
        </div>
        <div>
          <div className="mb-1 font-semibold">Bản dịch lại</div>
          <div className="selectable max-h-72 overflow-auto rounded-md border border-line p-3 whitespace-pre-wrap">{candidate}</div>
        </div>
      </div>
    </Modal>
  );
}
