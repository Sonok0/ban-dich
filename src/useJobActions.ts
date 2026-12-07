import { ask, open, save } from "@tauri-apps/plugin-dialog";
import { useQueryClient } from "@tanstack/react-query";
import { api, errorMessage } from "./api";
import { useShell } from "./App";
import { formatUsd, isActive, missingText } from "./types";
import type { ExportFormat, ExportReport } from "./types";

const FORMATS: Record<ExportFormat, { name: string; ext: string; suffix: string }> = {
  docx: { name: "Tệp Word", ext: "docx", suffix: "ban-dich" },
  pdf: { name: "Tệp PDF", ext: "pdf", suffix: "ban-dich" },
  "pdf-bilingual": { name: "Tệp PDF", ext: "pdf", suffix: "song-ngu" },
  md: { name: "Tệp Markdown", ext: "md", suffix: "ban-dich" },
};

/** Chỉ cho một thao tác có hộp thoại chạy tại một thời điểm, tránh bấm/Enter hai lần mở hai hộp thoại. */
let dialogBusy = false;
function single<A extends unknown[]>(run: (...args: A) => Promise<void>) {
  return async (...args: A) => {
    if (dialogBusy) return;
    dialogBusy = true;
    try {
      await run(...args);
    } finally {
      dialogBusy = false;
    }
  };
}

/** Các thao tác trên tài liệu dùng chung cho màn danh sách và màn hiệu chỉnh. */
export function useJobActions() {
  const { notify, navigate } = useShell();
  const queryClient = useQueryClient();

  const refresh = () => queryClient.invalidateQueries();

  async function upload(): Promise<string | null> {
    const path = await open({ title: "Chọn PDF", multiple: false, directory: false, filters: [{ name: "Tệp PDF", extensions: ["pdf"] }] });
    return typeof path === "string" ? path : null;
  }

  async function exportJob(jobId: string, format: ExportFormat, onOverflow?: (report: ExportReport) => void) {
    const job = await api.getJob(jobId);
    if (isActive(job.status) || job.blocks.length === 0) {
      notify("Đợi lượt dịch đầu hoàn thành để xuất.");
      return;
    }
    const partial = job.blocks.some(missingText);
    if (partial && !(await ask("Còn khối chưa có bản dịch. Xuất phần đã hoàn thành? Chỗ thiếu sẽ được ghi rõ vị trí trang.", { title: "Xuất bản dịch một phần", kind: "warning", okLabel: "Xuất", cancelLabel: "Hủy" }))) {
      return;
    }
    const stem = job.name.replace(/\.pdf$/i, "");
    const kind = FORMATS[format];
    const path = await save({
      title: "Lưu bản dịch",
      defaultPath: `${stem}-${kind.suffix}.${kind.ext}`,
      filters: [{ name: kind.name, extensions: [kind.ext] }],
    });
    if (!path) return;
    try {
      if (format.startsWith("pdf")) notify("Đang dựng PDF…");
      const report = await api.exportJob(jobId, path, format, partial);
      const name = path.split(/[\\/]/).pop();
      if (format.startsWith("pdf")) {
        const shrunk = report.shrunk - report.overflow.length;
        const notes = [shrunk > 0 && `${shrunk} đoạn được co chữ nhẹ cho vừa khung`, report.overflow.length > 0 && `${report.overflow.length} đoạn quá dài so với khung`]
          .filter(Boolean).join("; ");
        notify(`Đã lưu ${name}${notes ? `. ${notes}.` : ""}`, report.overflow.length ? "error" : undefined);
        if (report.overflow.length) onOverflow?.(report);
        return;
      }
      const pictures = report.images ? ` (kèm ${report.images} hình)` : "";
      if (report.missingImages) {
        notify(`Đã lưu ${name}${pictures}. ${report.missingImages} hình không cắt được từ PDF — kiểm tra Python trong Cài đặt.`, "error");
      } else {
        notify(`Đã lưu ${name}${pictures}`);
      }
    } catch (error) {
      notify(errorMessage(error), "error");
    }
  }

  async function deleteJob(jobId: string, projectId: string) {
    if (!(await ask("Xóa PDF, bản dịch và mọi chỉnh sửa của tài liệu này?", { title: "Xóa tài liệu", kind: "warning", okLabel: "Xóa", cancelLabel: "Hủy" }))) {
      return;
    }
    try {
      await api.deleteJob(jobId);
      await refresh();
      await navigate({ name: "project", projectId });
      notify("Đã xóa tài liệu.");
    } catch (error) {
      notify(errorMessage(error), "error");
    }
  }

  async function moveJob(jobId: string, projectId: string) {
    try {
      await api.moveJob(jobId, projectId);
      await refresh();
      await navigate({ name: "project", projectId });
      notify("Đã chuyển tài liệu.");
    } catch (error) {
      notify(errorMessage(error), "error");
    }
  }

  async function resume(jobId: string) {
    try {
      await api.resumeJob(jobId);
      await refresh();
    } catch (error) {
      notify(errorMessage(error), "error");
    }
  }

  /** Đọc lại PDF bằng bộ đọc mới: cập nhật cấu trúc/định dạng, giữ bản dịch của các đoạn không đổi. */
  async function rereadJob(jobId: string) {
    const title = "Đọc lại định dạng";
    if (
      !(await ask(
        "Đọc lại PDF để cập nhật cấu trúc và định dạng (danh sách, tiêu đề, chữ đậm/nghiêng, kiểu chữ, căn lề)?\n\nBản dịch và chỉnh sửa của các đoạn có văn bản gốc không đổi được giữ nguyên. App sẽ báo số đoạn cần dịch lại và chi phí trước khi áp dụng.",
        { title, okLabel: "Đọc lại", cancelLabel: "Hủy" },
      ))
    ) {
      return;
    }
    try {
      notify("Đang đọc lại PDF…");
      const plan = await api.rereadJob(jobId, false);
      const lines = [`Giữ nguyên bản dịch: ${plan.kept} đoạn.`];
      if (plan.retranslate) lines.push(`Cần dịch lại: ${plan.retranslate} đoạn (ước tính ${formatUsd(plan.estimate)}).`);
      if (plan.lostEdits) lines.push(`${plan.lostEdits} đoạn đã sửa tay có văn bản gốc thay đổi; chỉnh sửa của các đoạn này sẽ không được giữ.`);
      if (!plan.retranslate && !plan.lostEdits) lines.push("Không có đoạn nào phải dịch lại.");
      const ok = await ask(lines.join("\n"), {
        title,
        kind: plan.lostEdits ? "warning" : "info",
        okLabel: plan.retranslate ? "Áp dụng và dịch" : "Áp dụng",
        cancelLabel: "Hủy",
      });
      if (!ok) return;
      await api.rereadJob(jobId, true);
      await refresh();
      notify(plan.retranslate ? `Đã cập nhật định dạng; đang dịch lại ${plan.retranslate} đoạn.` : "Đã cập nhật định dạng.");
    } catch (error) {
      notify(errorMessage(error), "error");
    }
  }

  /** Xuất cả dự án ra tệp .bandich (PDF gốc, bản dịch, chỉnh sửa, thuật ngữ). */
  async function exportProject(projectId: string, name: string) {
    const safe = name.replace(/[\\/:*?"<>|]+/g, " ").trim() || "du-an";
    const path = await save({ title: "Xuất dự án", defaultPath: `${safe}.bandich`, filters: [{ name: "Dự án Bản Dịch", extensions: ["bandich"] }] });
    if (!path) return;
    try {
      const count = await api.exportProject(projectId, path);
      notify(`Đã xuất ${count} tài liệu vào ${path.split(/[\\/]/).pop()}`);
    } catch (error) {
      notify(errorMessage(error), "error");
    }
  }

  /** Nhập tệp .bandich thành dự án mới. Không truyền đường dẫn thì hỏi người dùng chọn tệp. */
  async function importProject(path?: string) {
    let file = path;
    if (!file) {
      const picked = await open({ title: "Nhập dự án", multiple: false, directory: false, filters: [{ name: "Dự án Bản Dịch", extensions: ["bandich"] }] });
      if (typeof picked !== "string") return;
      file = picked;
    } else if (!(await ask(`Nhập dự án từ tệp "${file.split(/[\\/]/).pop()}"? Dự án sẽ được thêm mới, không ghi đè dữ liệu đang có.`, { title: "Nhập dự án", okLabel: "Nhập", cancelLabel: "Hủy" }))) {
      return;
    }
    try {
      const project = await api.importProject(file);
      await refresh();
      await navigate({ name: "project", projectId: project.id });
      notify(`Đã nhập dự án "${project.name}" (${project.documentCount} tài liệu).`);
    } catch (error) {
      notify(errorMessage(error), "error");
    }
  }

  return {
    upload,
    exportJob: single(exportJob),
    deleteJob,
    moveJob,
    resume,
    exportProject: single(exportProject),
    rereadJob: single(rereadJob),
    importProject: single(importProject),
  };
}
