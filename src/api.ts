import { invoke } from "@tauri-apps/api/core";
import type {
  AppliedImport, Block, DataLocation, ExportFormat, ExportReport, Glossary, Guide, Health, ImportSummary, Job, JobSummary, Project, RereadPlan, Settings, Span,
  SkipRegion, Term, TermCheck, TermPage, TermQuery,
} from "./types";

/** Lỗi do Rust trả về: { kind, message }. */
export interface AppError {
  kind: "missing" | "conflict" | "invalid" | "db" | "io" | "other";
  message: string;
}

export function errorMessage(error: unknown): string {
  if (typeof error === "string") return error;
  if (error && typeof error === "object" && "message" in error) return String((error as AppError).message);
  return "Đã có lỗi xảy ra.";
}

export function isConflict(error: unknown): boolean {
  return !!error && typeof error === "object" && (error as AppError).kind === "conflict";
}

export const api = {
  health: () => invoke<Health>("health"),
  pythonStatus: () => invoke<{ Ok?: string; Err?: string }>("python_status"),
  getSettings: () => invoke<Settings>("get_settings"),
  saveSettings: (settings: Settings) => invoke<Settings>("save_settings", { settings }),
  dataDir: () => invoke<string>("data_dir"),
  hasApiKey: () => invoke<boolean>("has_api_key"),
  dataLocation: () => invoke<DataLocation>("data_location"),
  changeDataDir: (mode: "copy" | "use" | "default", path: string | null) => invoke<string>("change_data_dir", { mode, path }),
  restartApp: () => invoke<void>("restart_app"),
  saveApiKey: (key: string) => invoke<void>("save_api_key", { key }),

  listProjects: () => invoke<Project[]>("list_projects"),
  createProject: (name: string) => invoke<Project>("create_project", { name }),
  renameProject: (projectId: string, name: string) => invoke<Project>("rename_project", { projectId, name }),
  deleteProject: (projectId: string) => invoke<void>("delete_project", { projectId }),
  getGuide: (projectId: string) => invoke<Guide>("get_guide", { projectId }),
  saveGuide: (projectId: string, guide: Guide) => invoke<Guide>("save_guide", { projectId, guide }),
  listGlossaries: () => invoke<Glossary[]>("list_glossaries"),
  createGlossary: (name: string, group: string) => invoke<Glossary>("create_glossary", { name, group }),
  updateGlossary: (id: string, name: string, group: string) => invoke<void>("update_glossary", { id, name, group }),
  deleteGlossary: (id: string) => invoke<void>("delete_glossary", { id }),
  queryTerms: (glossaryId: string, query: TermQuery) => invoke<TermPage>("query_terms", { glossaryId, query }),
  saveTerm: (term: Term) => invoke<Term>("save_term", { term }),
  deleteTerms: (glossaryId: string, ids: number[]) => invoke<number>("delete_terms", { glossaryId, ids }),
  updateTerms: (glossaryId: string, ids: number[], status: string | null, reviewed: boolean) =>
    invoke<number>("update_terms", { glossaryId, ids, status, reviewed }),
  previewTermImport: (path: string) => invoke<ImportSummary>("preview_term_import", { path }),
  applyTermImport: (glossaryId: string | null, name: string | null, overwrite: boolean) =>
    invoke<AppliedImport>("apply_term_import", { glossaryId, name, overwrite }),
  exportGlossary: (id: string, path: string) => invoke<number>("export_glossary", { id, path }),
  jobGlossaries: (jobId: string) => invoke<string[]>("job_glossaries", { jobId }),
  setJobGlossaries: (jobId: string, ids: string[]) => invoke<TermCheck>("set_job_glossaries", { jobId, ids }),
  checkTerms: (jobId: string) => invoke<TermCheck>("check_terms", { jobId }),
  retranslateTerms: (jobId: string) => invoke<number>("retranslate_terms", { jobId }),
  skipRegions: (jobId: string) => invoke<SkipRegion[]>("skip_regions", { jobId }),
  setSkipRegions: (jobId: string, regions: SkipRegion[]) =>
    invoke<{ skipped: number; untranslated: number }>("set_skip_regions", { jobId, regions }),
  retranslateConcise: (jobId: string, ids: number[]) => invoke<number>("retranslate_concise", { jobId, ids }),
  exportProject: (projectId: string, path: string) => invoke<number>("export_project", { projectId, path }),
  importProject: (path: string) => invoke<Project>("import_project", { path }),
  takePendingOpens: () => invoke<string[]>("take_pending_opens"),

  listJobs: (projectId: string) => invoke<JobSummary[]>("list_jobs", { projectId }),
  getJob: (jobId: string) => invoke<Job>("get_job", { jobId }),
  importPdf: (path: string, source: string, target: string, projectId: string) =>
    invoke<JobSummary>("import_pdf", { path, source, target, projectId }),
  moveJob: (jobId: string, projectId: string) => invoke<void>("move_job", { jobId, projectId }),
  deleteJob: (jobId: string) => invoke<void>("delete_job", { jobId }),
  resumeJob: (jobId: string) => invoke<void>("resume_job", { jobId }),

  editBlock: (jobId: string, blockId: number, value: string, revision: number, spans: Span[] | null) =>
    invoke<Block>("edit_block", { jobId, blockId, value, revision, spans }),
  retryBlock: (jobId: string, blockId: number) => invoke<Block>("retry_block", { jobId, blockId }),
  resolveCandidate: (jobId: string, blockId: number, revision: number, apply: boolean) =>
    invoke<Block>("resolve_candidate", { jobId, blockId, revision, apply }),
  setIgnored: (jobId: string, blockId: number, ignored: boolean) =>
    invoke<Block>("set_ignored", { jobId, blockId, ignored }),

  rereadJob: (jobId: string, apply: boolean) => invoke<RereadPlan>("reread_job", { jobId, apply }),
  exportJob: (jobId: string, path: string, format: ExportFormat, partial: boolean) =>
    invoke<ExportReport>("export_job", { jobId, path, format, partial }),
  pdfBytes: (jobId: string) => invoke<ArrayBuffer>("pdf_bytes", { jobId }),
  importLegacy: (folder: string) => invoke<number>("import_legacy", { folder }),
};
