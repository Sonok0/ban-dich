import { useEffect, useState } from "react";
import { ask, open } from "@tauri-apps/plugin-dialog";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { api, errorMessage } from "../api";
import { useShell } from "../App";
import type { Settings } from "../types";
import { isMac } from "../types";
import { Button, Field, Modal, inputClass } from "./ui";

export function SettingsDialog({ onClose }: { onClose: () => void }) {
  const { notify } = useShell();
  const queryClient = useQueryClient();
  const saved = useQuery({ queryKey: ["settings"], queryFn: api.getSettings });
  const location = useQuery({ queryKey: ["dataLocation"], queryFn: api.dataLocation });
  const python = useQuery({ queryKey: ["python"], queryFn: api.pythonStatus });
  const hasKey = useQuery({ queryKey: ["hasKey"], queryFn: api.hasApiKey });
  const health = useQuery({ queryKey: ["health"], queryFn: api.health });
  const [form, setForm] = useState<Settings | null>(null);
  const [key, setKey] = useState("");
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    if (saved.data && !form) setForm(saved.data);
  }, [saved.data, form]);

  const refresh = () => Promise.all(["settings", "python", "health", "hasKey"].map((k) => queryClient.invalidateQueries({ queryKey: [k] })));

  async function saveKey(value: string) {
    setBusy(true);
    try {
      await api.saveApiKey(value);
      setKey("");
      await refresh();
      notify(value ? "Đã lưu API key vào Windows Credential Manager." : "Đã xóa API key.");
    } catch (error) {
      notify(errorMessage(error), "error");
    } finally {
      setBusy(false);
    }
  }

  async function choosePython() {
    const path = await open({ title: "Chọn chương trình Python", multiple: false, directory: false });
    if (typeof path === "string" && form) setForm({ ...form, python: path });
  }

  async function save() {
    if (!form) return;
    setBusy(true);
    try {
      await api.saveSettings(form);
      await refresh();
      notify("Đã lưu cài đặt.");
      onClose();
    } catch (error) {
      notify(errorMessage(error), "error");
    } finally {
      setBusy(false);
    }
  }

  async function changeDataDir(mode: "copy" | "use" | "default") {
    let path: string | null = null;
    if (mode !== "default") {
      const picked = await open({
        title: mode === "copy" ? "Chọn thư mục mới (trống) để chuyển dữ liệu sang" : "Chọn thư mục đã có dữ liệu Bản Dịch",
        directory: true,
      });
      if (typeof picked !== "string") return;
      path = picked;
    }
    setBusy(true);
    try {
      const target = await api.changeDataDir(mode, path);
      const note = mode === "copy" ? " Dữ liệu ở thư mục cũ vẫn được giữ nguyên; có thể xóa sau khi kiểm tra." : "";
      if (await ask(`Đã đặt thư mục dữ liệu: ${target}.${note}\n\nKhởi động lại Bản Dịch ngay để áp dụng?`, { title: "Đổi thư mục dữ liệu", okLabel: "Khởi động lại", cancelLabel: "Để sau" })) {
        await api.restartApp();
      } else {
        notify("Thư mục dữ liệu mới có hiệu lực từ lần mở app sau.");
      }
    } catch (error) {
      notify(errorMessage(error), "error");
    } finally {
      setBusy(false);
    }
  }

  async function importLegacy() {
    const folder = await open({ title: "Chọn thư mục dữ liệu của bản Python (có jobs.sqlite3)", directory: true });
    if (typeof folder !== "string") return;
    setBusy(true);
    try {
      const count = await api.importLegacy(folder);
      await queryClient.invalidateQueries();
      notify(count ? `Đã nhập ${count} tài liệu từ bản cũ.` : "Không có tài liệu mới để nhập.");
    } catch (error) {
      notify(errorMessage(error), "error");
    } finally {
      setBusy(false);
    }
  }

  const update = (patch: Partial<Settings>) => form && setForm({ ...form, ...patch });
  const number = (value: string) => (value.trim() === "" ? NaN : Number(value));

  return (
    <Modal
      wide
      title="Cài đặt"
      onClose={onClose}
      footer={
        <>
          <Button onClick={onClose}>Đóng</Button>
          <Button variant="accent" disabled={!form || busy} onClick={save}>Lưu cài đặt</Button>
        </>
      }
    >
      {form && (
        <>
          <h3 className="mb-2 text-sm font-semibold">API dịch</h3>
          <Field label="API key" hint="Khóa được lưu trong Windows Credential Manager, không nằm trong tệp cài đặt.">
            <div className="flex gap-2">
              <input
                type="password" autoComplete="off" className={inputClass} value={key}
                placeholder={hasKey.data ? "•••••••• (đã lưu, nhập khóa mới để thay)" : "sk-…"}
                onChange={(e) => setKey(e.target.value)}
              />
              <Button variant="accent" disabled={busy || !key.trim()} onClick={() => saveKey(key)}>Lưu khóa</Button>
              {hasKey.data && <Button variant="danger" disabled={busy} onClick={() => saveKey("")}>Xóa</Button>}
            </div>
          </Field>
          <p className={`-mt-1 mb-3 text-xs ${health.data?.keyValid ? "text-teal" : "text-warn"}`}>{health.data?.message}</p>
          <div className="grid grid-cols-2 gap-x-3">
            <Field label="Địa chỉ API" hint="Chuẩn OpenAI. DeepSeek: https://api.deepseek.com">
              <input className={inputClass} value={form.apiBase} onChange={(e) => update({ apiBase: e.target.value })} />
            </Field>
            <Field label="Model" hint="deepseek-flash (nhanh, rẻ) hoặc deepseek-v4-pro">
              <input className={inputClass} value={form.model} onChange={(e) => update({ model: e.target.value })} />
            </Field>
            <Field label="Thời gian chờ mỗi lô (giây)">
              <input type="number" min={30} max={3600} className={inputClass} value={form.timeoutSecs} onChange={(e) => update({ timeoutSecs: number(e.target.value) })} />
            </Field>
            <Field label="Số lô chạy song song">
              <input type="number" min={1} max={16} className={inputClass} value={form.concurrency} onChange={(e) => update({ concurrency: number(e.target.value) })} />
            </Field>
          </div>

          <h3 className="mt-3 mb-2 text-sm font-semibold">Chi phí (USD / 1 triệu token)</h3>
          <div className="grid grid-cols-3 gap-x-3">
            <Field label="Đầu vào">
              <input type="number" step="0.001" min={0} className={inputClass} value={form.priceInput} onChange={(e) => update({ priceInput: number(e.target.value) })} />
            </Field>
            <Field label="Đầu vào (cache)">
              <input type="number" step="0.001" min={0} className={inputClass} value={form.priceCached} onChange={(e) => update({ priceCached: number(e.target.value) })} />
            </Field>
            <Field label="Đầu ra">
              <input type="number" step="0.001" min={0} className={inputClass} value={form.priceOutput} onChange={(e) => update({ priceOutput: number(e.target.value) })} />
            </Field>
          </div>
          <p className="-mt-1 mb-3 text-xs text-muted">
            Mặc định là giá giờ cao điểm của deepseek-flash. Ngoài giờ cao điểm DeepSeek tính một nửa, nên chi phí thực thường thấp hơn số app hiển thị.
          </p>
          <div className="grid grid-cols-2 gap-x-3">
            <Field label="Hỏi trước khi dịch nếu ước tính vượt (USD)">
              <input type="number" step="0.1" min={0} className={inputClass} value={form.confirmAboveUsd} onChange={(e) => update({ confirmAboveUsd: number(e.target.value) })} />
            </Field>
            <Field label="Hạn mức mỗi tài liệu (USD)">
              <input type="number" step="0.5" min={0} className={inputClass} value={form.maxUsdPerDoc} onChange={(e) => update({ maxUsdPerDoc: number(e.target.value) })} />
            </Field>
          </div>

          <h3 className="mt-3 mb-2 text-sm font-semibold">Bộ đọc PDF (Python)</h3>
          <Field
            label="Python"
            hint={`Để trống để app tự tìm (${isMac ? "~/.bandich-venv, Homebrew, pyenv, conda" : "~\\.bandich-venv, py -3, python"}). Python cần có pdfplumber.`}
          >
            <div className="flex gap-2">
              <input className={inputClass} value={form.python} placeholder="Tự động" onChange={(e) => update({ python: e.target.value })} />
              <Button onClick={choosePython}>Chọn…</Button>
            </div>
          </Field>
          <p className={`selectable mb-4 text-xs whitespace-pre-line ${python.data?.Err ? "text-warn" : "text-muted"}`}>
            {python.isLoading ? "Đang kiểm tra Python…" : python.data?.Ok ? `Đang dùng: ${python.data.Ok}` : python.data?.Err}
          </p>

          <h3 className="mt-3 mb-2 text-sm font-semibold">Thư mục dữ liệu</h3>
          <p className="selectable mb-1 text-xs break-all">
            {location.data?.dir}
            {location.data?.source === "default" && <span className="text-muted"> (mặc định)</span>}
          </p>
          {location.data && ["argument", "environment"].includes(location.data.source) ? (
            <p className="mb-3 text-xs text-warn">Đang được đặt bằng tham số --data hoặc biến môi trường BANDICH_DATA, nên không đổi được ở đây.</p>
          ) : (
            <>
              <p className="mb-2 text-xs text-muted">
                Chứa dự án, bản dịch và PDF gốc. Nên đặt trên ổ trong của máy; không đặt trong {isMac ? "iCloud Drive" : "OneDrive"} hay ổ ngoài định dạng exFAT/NTFS vì cơ sở dữ liệu dễ hỏng. Muốn mang sang máy khác, hãy dùng "Xuất dự án".
              </p>
              <div className="mb-3 flex flex-wrap gap-2">
                <Button disabled={busy} onClick={() => changeDataDir("copy")}>Chuyển dữ liệu sang thư mục khác…</Button>
                <Button disabled={busy} onClick={() => changeDataDir("use")}>Dùng thư mục có sẵn…</Button>
                {location.data?.source === "chosen" && <Button disabled={busy} onClick={() => changeDataDir("default")}>Về thư mục mặc định</Button>}
              </div>
            </>
          )}
          <Button disabled={busy} onClick={importLegacy}>Nhập dữ liệu từ bản Python…</Button>
        </>
      )}
    </Modal>
  );
}
