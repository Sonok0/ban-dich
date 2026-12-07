import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { api, errorMessage } from "../api";
import { useShell } from "../App";
import { Button } from "./ui";
import { PromptDialog } from "./dialogs";
import { useJobActions } from "../useJobActions";

export function Sidebar({ onOpenSettings }: { onOpenSettings: () => void }) {
  const { view, navigate, notify, projectId } = useShell();
  const queryClient = useQueryClient();
  const projects = useQuery({ queryKey: ["projects"], queryFn: api.listProjects });
  const [creating, setCreating] = useState(false);
  const { importProject } = useJobActions();
  const activeId = view.name === "project" ? view.projectId : projectId;

  async function create(name: string) {
    try {
      const project = await api.createProject(name);
      await queryClient.invalidateQueries({ queryKey: ["projects"] });
      setCreating(false);
      await navigate({ name: "project", projectId: project.id });
    } catch (error) {
      notify(errorMessage(error), "error");
    }
  }

  return (
    <aside className="flex w-60 shrink-0 flex-col bg-nav px-3.5 py-4 text-light">
      <div className="mb-4 px-1 text-2xl font-bold text-lime">Bản Dịch</div>
      <Button variant="nav" className="justify-center" onClick={() => setCreating(true)}>
        ＋ Tạo dự án
      </Button>
      <div className="mt-5 mb-1.5 px-1 text-xs tracking-wide text-light/70 uppercase">Dự án</div>
      <nav className="-mx-1 min-h-0 flex-1 overflow-auto">
        {projects.data?.map((project) => (
          <button
            key={project.id}
            onClick={() => navigate({ name: "project", projectId: project.id })}
            className={`flex w-full items-center justify-between rounded-md px-2.5 py-2 text-left text-sm ${
              project.id === activeId ? "bg-nav-raised text-paper" : "text-light hover:bg-nav-raised/60"
            }`}
          >
            <span className="truncate">{project.name}</span>
            <span className="ml-2 text-xs text-light/60">{project.documentCount}</span>
          </button>
        ))}
      </nav>
      <Button variant="nav" className={`mt-3 justify-center ${view.name === "glossary" ? "bg-[#365f50]" : ""}`} onClick={() => navigate({ name: "glossary" })}>
        Kho thuật ngữ
      </Button>
      <Button variant="nav" className="mt-2 justify-center" onClick={() => importProject()}>
        Nhập dự án…
      </Button>
      <Button variant="nav" className="mt-2 justify-center" onClick={onOpenSettings}>
        Cài đặt
      </Button>
      <div className="mt-2 px-1 text-xs text-light/60">Tệp lưu trên máy này</div>
      {creating && <PromptDialog title="Tạo dự án" label="Tên dự án" onSubmit={create} onClose={() => setCreating(false)} />}
    </aside>
  );
}
