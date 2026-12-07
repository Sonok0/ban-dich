import { createContext, useCallback, useContext, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { api } from "./api";
import { Sidebar } from "./components/Sidebar";
import { ProjectView } from "./components/ProjectView";
import { EditorView } from "./components/EditorView";
import { PreviewView } from "./components/PreviewView";
import { GlossaryView } from "./components/GlossaryView";
import { SettingsDialog } from "./components/SettingsDialog";
import { useJobActions } from "./useJobActions";

const LAST_VIEW = "bandich.lastView";

function rememberView(view: View) {
  try {
    localStorage.setItem(LAST_VIEW, JSON.stringify(view.name === "preview" ? { ...view, focus: undefined } : view));
  } catch {
    // Không lưu được (bộ nhớ trình duyệt bị chặn): bỏ qua, lần sau mở dự án mặc định.
  }
}

function lastView(): View | null {
  try {
    const value = JSON.parse(localStorage.getItem(LAST_VIEW) ?? "null");
    return value && typeof value === "object" && ["project", "editor", "preview", "glossary"].includes(value.name) ? (value as View) : null;
  } catch {
    return null;
  }
}

/** Nhập các tệp .bandich người dùng mở bằng app (nhấp đúp trong Finder/Explorer). */
function OpenFiles() {
  const { importProject } = useJobActions();
  const busy = useRef(false);
  useEffect(() => {
    const drain = async () => {
      if (busy.current) return;
      busy.current = true;
      try {
        for (const path of await api.takePendingOpens()) await importProject(path);
      } finally {
        busy.current = false;
      }
    };
    void drain();
    const unlisten = listen("open-files", () => void drain());
    return () => {
      unlisten.then((stop) => stop());
    };
  }, []);
  return null;
}

export type View =
  | { name: "project"; projectId: string }
  | { name: "editor"; jobId: string; page?: number }
  | { name: "preview"; jobId: string; page: number; focus?: Focus }
  | { name: "glossary"; glossaryId?: string };

/** Câu cần làm sáng khi mở màn xem trước từ màn hiệu chỉnh. */
export interface Focus {
  blockId: number;
  sentences: number[];
}

interface Shell {
  view: View;
  /** Chuyển màn; trả về false nếu màn hiện tại chưa cho rời (chỉnh sửa chưa lưu được). */
  navigate: (view: View) => Promise<boolean>;
  /** Màn hiệu chỉnh đăng ký hàm lưu nháp; App gọi trước khi chuyển màn. */
  setLeaveGuard: (guard: (() => Promise<boolean>) | null) => void;
  notify: (message: string, tone?: "info" | "error") => void;
  projectId: string;
}

const ShellContext = createContext<Shell | null>(null);

export function useShell(): Shell {
  const shell = useContext(ShellContext);
  if (!shell) throw new Error("useShell ngoài App");
  return shell;
}

export default function App() {
  const queryClient = useQueryClient();
  const [view, setView] = useState<View>({ name: "project", projectId: "default" });
  const [projectId, setProjectId] = useState("default");
  const [toast, setToast] = useState<{ message: string; tone: "info" | "error"; key: number } | null>(null);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const guard = useRef<(() => Promise<boolean>) | null>(null);

  // Rust báo tài liệu thay đổi → làm mới đúng dữ liệu liên quan, không cần hỏi định kỳ.
  useEffect(() => {
    const unlisten = listen<string>("job-changed", (event) => {
      queryClient.invalidateQueries({ queryKey: ["job", event.payload] });
      queryClient.invalidateQueries({ queryKey: ["jobs"] });
      queryClient.invalidateQueries({ queryKey: ["projects"] });
    });
    return () => {
      unlisten.then((stop) => stop());
    };
  }, [queryClient]);

  const health = useQuery({ queryKey: ["health"], queryFn: api.health, refetchInterval: 60_000 });

  const notify = useCallback((message: string, tone: "info" | "error" = "info") => {
    setToast({ message, tone, key: Date.now() });
  }, []);

  useEffect(() => {
    if (!toast) return;
    const timer = window.setTimeout(() => setToast(null), toast.tone === "error" ? 7000 : 3500);
    return () => window.clearTimeout(timer);
  }, [toast]);

  const navigate = useCallback(async (next: View) => {
    if (guard.current && !(await guard.current())) return false;
    guard.current = null;
    if (next.name === "project") setProjectId(next.projectId);
    setView(next);
    rememberView(next);
    return true;
  }, []);

  // Mở lại đúng dự án/tài liệu của lần trước; không còn thì về dự án mặc định.
  useEffect(() => {
    const saved = lastView();
    if (!saved) return;
    const restore = async () => {
      try {
        if (saved.name === "project") {
          const projects = await api.listProjects();
          if (!projects.some((p) => p.id === saved.projectId)) return;
          setProjectId(saved.projectId);
        } else if (saved.name !== "glossary") {
          const job = await api.getJob(saved.jobId);
          setProjectId(job.projectId);
        }
        setView(saved);
      } catch {
        // Tài liệu đã bị xóa hoặc đổi thư mục dữ liệu: giữ màn mặc định.
      }
    };
    void restore();
  }, []);

  const setLeaveGuard = useCallback((value: (() => Promise<boolean>) | null) => {
    guard.current = value;
  }, []);

  const shell: Shell = { view, navigate, setLeaveGuard, notify, projectId };

  return (
    <ShellContext.Provider value={shell}>
      <div className="flex h-full">
        <Sidebar onOpenSettings={() => setSettingsOpen(true)} />
        <main className="flex min-w-0 flex-1 flex-col px-6 py-4">
          <header className="mb-3 flex items-center justify-end gap-3 text-sm">
            <span className="flex items-center gap-2 text-muted" title={health.data?.message}>
              <span
                className={`inline-block h-2 w-2 rounded-full ${
                  health.data?.keyValid ? "bg-teal" : health.data?.connected ? "bg-[#d39b45]" : "bg-[#c0583a]"
                }`}
              />
              {health.isLoading ? "Đang kiểm tra API…" : health.data?.message ?? "Không kiểm tra được API"}
              {health.data && !health.data.keyValid && (
                <button className="text-teal underline" onClick={() => setSettingsOpen(true)}>Mở Cài đặt</button>
              )}
            </span>
          </header>
          <div className="min-h-0 flex-1">
            {view.name === "project" && <ProjectView key={view.projectId} projectId={view.projectId} />}
            {view.name === "editor" && <EditorView key={view.jobId} jobId={view.jobId} initialPage={view.page} />}
            {view.name === "preview" && <PreviewView key={view.jobId} jobId={view.jobId} initialPage={view.page} focus={view.focus} />}
            {view.name === "glossary" && <GlossaryView glossaryId={view.glossaryId} />}
          </div>
        </main>
      </div>
      {settingsOpen && <SettingsDialog onClose={() => setSettingsOpen(false)} />}
      <OpenFiles />
      {toast && (
        <div
          key={toast.key}
          role="status"
          className={`fixed bottom-5 left-1/2 z-50 max-w-xl -translate-x-1/2 rounded-lg px-4 py-2.5 text-sm shadow-lg ${
            toast.tone === "error" ? "bg-warn text-paper" : "bg-ink text-paper"
          }`}
        >
          {toast.message}
        </div>
      )}
    </ShellContext.Provider>
  );
}
