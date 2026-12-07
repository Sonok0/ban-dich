import { useState } from "react";
import { ask } from "@tauri-apps/plugin-dialog";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { api, errorMessage } from "../api";
import { useShell } from "../App";
import { LANG, formatUsd, isActive } from "../types";
import { useJobActions } from "../useJobActions";
import { Button, Progress, StatusBadge } from "./ui";
import { MoveDialog, PromptDialog, UploadDialog } from "./dialogs";
import { GuideDialog } from "./GuideDialog";

export function ProjectView({ projectId }: { projectId: string }) {
  const { navigate, notify } = useShell();
  const queryClient = useQueryClient();
  const actions = useJobActions();
  const projects = useQuery({ queryKey: ["projects"], queryFn: api.listProjects });
  const jobs = useQuery({ queryKey: ["jobs", projectId], queryFn: () => api.listJobs(projectId) });
  const project = projects.data?.find((p) => p.id === projectId);
  const [selected, setSelected] = useState<string | null>(null);
  const [renaming, setRenaming] = useState(false);
  const [moving, setMoving] = useState(false);
  const [upload, setUpload] = useState<{ path: string; busy: boolean } | null>(null);
  const [guideOpen, setGuideOpen] = useState(false);
  const guide = useQuery({ queryKey: ["guide", projectId], queryFn: () => api.getGuide(projectId) });

  const list = jobs.data ?? [];
  const current = list.find((j) => j.id === selected) ?? list[0];

  async function chooseFile() {
    const path = await actions.upload();
    if (path) setUpload({ path, busy: false });
  }

  async function startUpload(source: string, target: string) {
    if (!upload) return;
    setUpload({ ...upload, busy: true });
    try {
      const job = await api.importPdf(upload.path, source, target, projectId);
      setUpload(null);
      await queryClient.invalidateQueries();
      await navigate({ name: "editor", jobId: job.id });
    } catch (error) {
      setUpload({ ...upload, busy: false });
      notify(errorMessage(error), "error");
    }
  }

  async function rename(name: string) {
    try {
      await api.renameProject(projectId, name);
      await queryClient.invalidateQueries({ queryKey: ["projects"] });
      setRenaming(false);
    } catch (error) {
      notify(errorMessage(error), "error");
    }
  }

  async function removeProject() {
    if (!(await ask("Xóa dự án trống này?", { title: "Xóa dự án", kind: "warning", okLabel: "Xóa", cancelLabel: "Hủy" }))) return;
    try {
      await api.deleteProject(projectId);
      await queryClient.invalidateQueries({ queryKey: ["projects"] });
      await navigate({ name: "project", projectId: "default" });
    } catch (error) {
      notify(errorMessage(error), "error");
    }
  }

  return (
    <section className="flex h-full flex-col">
      <div className="mb-4 flex items-start justify-between gap-4">
        <div className="min-w-0">
          <h1 className="truncate text-2xl font-bold">{project?.name ?? "Dự án"}</h1>
          <p className="text-sm text-muted">{list.length} tài liệu</p>
        </div>
        <div className="flex shrink-0 flex-wrap justify-end gap-2">
          <Button onClick={() => setGuideOpen(true)} title="Bảng thuật ngữ và hướng dẫn dịch dùng cho mọi tài liệu trong dự án">
            Hướng dẫn & thuật ngữ{guide.data?.glossaries.length ? ` (${guide.data.glossaries.length} bộ)` : ""}
          </Button>
          <Button
            disabled={list.length === 0 || list.some((j) => isActive(j.status))}
            title={list.some((j) => isActive(j.status)) ? "Đợi các tài liệu đang dịch hoàn tất" : "Lưu cả dự án thành một tệp .bandich để sao lưu hoặc chuyển máy"}
            onClick={() => actions.exportProject(projectId, project?.name ?? "du-an")}
          >
            Xuất dự án
          </Button>
          <Button onClick={() => setRenaming(true)}>Đổi tên</Button>
          {projectId !== "default" && (
            <Button variant="danger" disabled={list.length > 0} title={list.length ? "Chuyển hết tài liệu trước khi xóa" : ""} onClick={removeProject}>
              Xóa dự án
            </Button>
          )}
          <Button variant="accent" onClick={chooseFile}>Tải PDF</Button>
        </div>
      </div>

      <div className="min-h-0 flex-1 overflow-auto rounded-lg border border-line bg-paper">
        {list.length === 0 ? (
          <div className="flex h-full flex-col items-center justify-center gap-3 p-10 text-center text-muted">
            <p>Dự án chưa có tài liệu.</p>
            <Button variant="accent" onClick={chooseFile}>Tải PDF đầu tiên</Button>
          </div>
        ) : (
          <table className="w-full text-sm">
            <thead className="sticky top-0 bg-[#eaf3eb] text-left">
              <tr>
                <th className="px-3 py-2.5 font-semibold">Tài liệu</th>
                <th className="w-48 px-3 py-2.5 font-semibold">Ngôn ngữ</th>
                <th className="w-16 px-3 py-2.5 text-center font-semibold">Trang</th>
                <th className="w-56 px-3 py-2.5 font-semibold">Trạng thái</th>
              </tr>
            </thead>
            <tbody>
              {list.map((job) => (
                <tr
                  key={job.id}
                  tabIndex={0}
                  onClick={() => setSelected(job.id)}
                  onDoubleClick={() => navigate({ name: "editor", jobId: job.id })}
                  onKeyDown={(e) => e.key === "Enter" && navigate({ name: "editor", jobId: job.id })}
                  className={`cursor-default border-t border-line ${current?.id === job.id ? "bg-[#dceee1]" : "hover:bg-well"}`}
                >
                  <td className="truncate px-3 py-2.5">{job.name}</td>
                  <td className="px-3 py-2.5 whitespace-nowrap">{LANG[job.source]} → {LANG[job.target]}</td>
                  <td className="px-3 py-2.5 text-center">{job.pages || "—"}</td>
                  <td className="px-3 py-2.5">
                    <div className="flex items-center gap-2">
                      <StatusBadge status={job.status} />
                      {isActive(job.status) && job.total > 0 && <span className="w-20"><Progress value={job.done} max={job.total} /></span>}
                      {!isActive(job.status) && job.attention > 0 && <span className="text-xs text-warn">{job.attention} cần rà soát</span>}
                    </div>
                    {job.status === "error" && job.error && <div className="selectable mt-1 text-xs whitespace-pre-line text-warn">{job.error}</div>}
                    {job.status === "awaiting" && <div className="mt-1 text-xs text-muted">Ước tính {formatUsd(job.estimate)} · mở tài liệu để bắt đầu dịch</div>}
                    {job.cost > 0 && job.status !== "awaiting" && <div className="mt-1 text-xs text-muted">Chi phí {formatUsd(job.cost)}</div>}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </div>

      <div className="mt-3 flex gap-2">
        <Button disabled={!current} onClick={() => current && navigate({ name: "editor", jobId: current.id })}>Hiệu chỉnh</Button>
        <Button disabled={!current || current.pages === 0} onClick={() => current && navigate({ name: "preview", jobId: current.id, page: 1 })}>Xem trước PDF</Button>
        <Button disabled={!current} onClick={() => setMoving(true)}>Chuyển tài liệu</Button>
      </div>

      {guideOpen && <GuideDialog projectId={projectId} projectName={project?.name ?? ""} onClose={() => setGuideOpen(false)} />}
      {renaming && <PromptDialog title="Đổi tên dự án" label="Tên mới" initial={project?.name} onSubmit={rename} onClose={() => setRenaming(false)} />}
      {moving && current && (
        <MoveDialog currentProjectId={projectId} onClose={() => setMoving(false)} onSubmit={(target) => { setMoving(false); actions.moveJob(current.id, target); }} />
      )}
      {upload && (
        <UploadDialog fileName={upload.path.split(/[\\/]/).pop() ?? upload.path} projectName={project?.name ?? ""} busy={upload.busy}
          onSubmit={startUpload} onClose={() => !upload.busy && setUpload(null)} />
      )}
    </section>
  );
}
