import { useEffect, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { api, errorMessage } from "../api";
import { useShell } from "../App";
import { Button, Modal, inputClass } from "./ui";
import { GlossaryPicker } from "./GlossaryPicker";

/** Hướng dẫn dịch và các bộ thuật ngữ mặc định của dự án. */
export function GuideDialog({ projectId, projectName, onClose }: { projectId: string; projectName: string; onClose: () => void }) {
  const { notify } = useShell();
  const queryClient = useQueryClient();
  const saved = useQuery({ queryKey: ["guide", projectId], queryFn: () => api.getGuide(projectId) });
  const [instructions, setInstructions] = useState<string | null>(null);
  const [glossaries, setGlossaries] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    if (saved.data && instructions === null) {
      setInstructions(saved.data.instructions);
      setGlossaries(saved.data.glossaries);
    }
  }, [saved.data, instructions]);

  async function save() {
    if (instructions === null) return;
    setBusy(true);
    try {
      const result = await api.saveGuide(projectId, { instructions, glossaries });
      queryClient.setQueryData(["guide", projectId], result);
      notify("Đã lưu. Bộ thuật ngữ mặc định được chọn sẵn cho tài liệu mới; tài liệu đã có đổi bộ ở màn hiệu chỉnh.");
      onClose();
    } catch (error) {
      notify(errorMessage(error), "error");
    } finally {
      setBusy(false);
    }
  }

  return (
    <Modal
      wide
      title={`Hướng dẫn & thuật ngữ — ${projectName}`}
      onClose={onClose}
      footer={
        <>
          <Button onClick={onClose}>Hủy</Button>
          <Button variant="accent" disabled={busy || instructions === null} onClick={save}>Lưu</Button>
        </>
      }
    >
      {instructions === null ? (
        <p className="text-sm text-muted">Đang tải…</p>
      ) : (
        <>
          <label className="mb-1 block text-sm font-semibold" htmlFor="guide-instructions">Hướng dẫn dịch</label>
          <textarea
            id="guide-instructions"
            className={`${inputClass} h-24 resize-y`}
            maxLength={2000}
            value={instructions}
            placeholder={"Ví dụ: Sách hướng dẫn nhiếp ảnh cho người mới. Văn phong gần gũi, xưng \"bạn\". Giữ nguyên tên máy ảnh, ống kính và thông số như f/2.8, ISO 200."}
            onChange={(e) => setInstructions(e.target.value)}
          />
          <p className="mt-1 mb-4 text-xs text-muted">Bối cảnh và văn phong cho mọi tài liệu trong dự án ({instructions.length}/2000 ký tự).</p>
          <div className="mb-1 text-sm font-semibold">Bộ thuật ngữ mặc định</div>
          <p className="mb-2 text-xs text-muted">Tài liệu mới tải vào dự án được chọn sẵn các bộ này. Bộ ở trên được ưu tiên khi cùng một thuật ngữ có hai cách dịch.</p>
          <GlossaryPicker value={glossaries} onChange={setGlossaries} />
        </>
      )}
    </Modal>
  );
}
