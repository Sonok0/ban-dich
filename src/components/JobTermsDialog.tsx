import { useEffect, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { api, errorMessage } from "../api";
import { useShell } from "../App";
import type { TermCheck } from "../types";
import { formatUsd } from "../types";
import { Button, Modal } from "./ui";
import { GlossaryPicker } from "./GlossaryPicker";

/** Chọn bộ thuật ngữ cho một tài liệu; lưu xong kiểm tra lại bản dịch và cho dịch lại các đoạn sai thuật ngữ. */
export function JobTermsDialog({ jobId, busy, onClose }: { jobId: string; busy: boolean; onClose: () => void }) {
  const { notify } = useShell();
  const queryClient = useQueryClient();
  const saved = useQuery({ queryKey: ["jobGlossaries", jobId], queryFn: () => api.jobGlossaries(jobId) });
  const [ids, setIds] = useState<string[] | null>(null);
  const [check, setCheck] = useState<TermCheck | null>(null);
  const [working, setWorking] = useState(false);
  useEffect(() => {
    if (saved.data && ids === null) setIds(saved.data);
  }, [saved.data, ids]);
  useEffect(() => {
    api.checkTerms(jobId).then(setCheck).catch(() => undefined);
  }, [jobId]);

  const dirty = ids !== null && JSON.stringify(ids) !== JSON.stringify(saved.data ?? []);
  async function work(fn: () => Promise<void>) {
    setWorking(true);
    try { await fn(); } catch (e) { notify(errorMessage(e), "error"); } finally { setWorking(false); }
  }
  const apply = () => work(async () => {
    const result = await api.setJobGlossaries(jobId, ids ?? []);
    queryClient.setQueryData(["jobGlossaries", jobId], ids);
    await queryClient.invalidateQueries({ queryKey: ["job", jobId] });
    setCheck(result);
    notify(result.flagged ? `Đã áp dụng. ${result.flagged} đoạn chưa khớp thuật ngữ.` : "Đã áp dụng. Bản dịch hiện có khớp thuật ngữ.");
  });
  const retranslate = () => work(async () => {
    const n = await api.retranslateTerms(jobId);
    await queryClient.invalidateQueries({ queryKey: ["job", jobId] });
    notify(`Đang dịch lại ${n} đoạn theo thuật ngữ.`);
    onClose();
  });

  return (
    <Modal wide title="Thuật ngữ của tài liệu" onClose={onClose}
      footer={<>
        <Button onClick={onClose}>Đóng</Button>
        <Button variant="accent" disabled={!dirty || working} onClick={apply}>Áp dụng</Button>
      </>}>
      <p className="mb-2 text-sm text-muted">Tick các bộ dùng cho tài liệu này. Mỗi lượt dịch chỉ gửi kèm thuật ngữ xuất hiện trong đoạn đang dịch; bộ ở trên được ưu tiên khi trùng.</p>
      {ids === null ? <p className="text-sm text-muted">Đang tải…</p> : <GlossaryPicker value={ids} onChange={setIds} />}
      {check && !dirty && (
        <div className="mt-3 rounded-md bg-well p-3 text-sm">
          {check.flagged === 0 ? (
            "Bản dịch hiện có khớp các bộ thuật ngữ đã chọn."
          ) : (
            <div className="flex flex-wrap items-center gap-3">
              <span className="flex-1">
                {check.flagged} đoạn chưa khớp thuật ngữ (được đánh dấu cần rà soát).
                {check.retranslatable < check.flagged && ` ${check.flagged - check.retranslatable} đoạn bạn đã sửa tay sẽ không bị dịch lại.`}
              </span>
              {check.retranslatable > 0 && (
                <Button variant="accent" disabled={working || busy} onClick={retranslate}>
                  Dịch lại {check.retranslatable} đoạn (~{formatUsd(check.estimate)})
                </Button>
              )}
            </div>
          )}
        </div>
      )}
    </Modal>
  );
}
