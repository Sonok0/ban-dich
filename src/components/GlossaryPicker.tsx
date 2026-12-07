import { useQuery } from "@tanstack/react-query";
import { api } from "../api";
import type { Glossary } from "../types";

/** Danh sách bộ thuật ngữ có ô tick; bộ đã chọn đứng đầu theo thứ tự ưu tiên, đổi thứ tự bằng ↑ ↓. */
export function GlossaryPicker({ value, onChange }: { value: string[]; onChange: (ids: string[]) => void }) {
  const glossaries = useQuery({ queryKey: ["glossaries"], queryFn: api.listGlossaries });
  const all = glossaries.data ?? [];
  const chosen = value.map((id) => all.find((g) => g.id === id)).filter((g): g is Glossary => !!g);
  const others = all.filter((g) => !value.includes(g.id));
  const move = (index: number, step: number) => {
    const next = [...value];
    const [item] = next.splice(index, 1);
    next.splice(index + step, 0, item);
    onChange(next);
  };
  if (glossaries.isSuccess && all.length === 0) {
    return <p className="rounded-md border border-line bg-well p-3 text-sm text-muted">Chưa có bộ thuật ngữ nào. Vào "Kho thuật ngữ" ở thanh bên để tạo hoặc nhập tệp.</p>;
  }
  return (
    <div className="max-h-72 overflow-auto rounded-md border border-line">
      {chosen.map((g, i) => (
        <div key={g.id} className="flex items-center gap-2 border-b border-line bg-lime/40 px-3 py-2 text-sm">
          <input type="checkbox" checked onChange={() => onChange(value.filter((id) => id !== g.id))} aria-label={`Bỏ chọn ${g.name}`} />
          <span className="w-5 text-xs text-muted">{i + 1}</span>
          <span className="flex-1 truncate">{g.name}</span>
          <span className="text-xs text-muted">{g.count} mục</span>
          <button className="rounded px-1.5 hover:bg-paper disabled:opacity-30" disabled={i === 0} onClick={() => move(i, -1)} aria-label="Ưu tiên hơn">↑</button>
          <button className="rounded px-1.5 hover:bg-paper disabled:opacity-30" disabled={i === chosen.length - 1} onClick={() => move(i, 1)} aria-label="Ưu tiên kém hơn">↓</button>
        </div>
      ))}
      {others.map((g) => (
        <label key={g.id} className="flex cursor-pointer items-center gap-2 border-b border-line px-3 py-2 text-sm last:border-b-0 hover:bg-well">
          <input type="checkbox" checked={false} onChange={() => onChange([...value, g.id])} />
          <span className="w-5" />
          <span className="flex-1 truncate">{g.name}{g.group ? <span className="text-muted"> · {g.group}</span> : null}</span>
          <span className="text-xs text-muted">{g.count} mục</span>
        </label>
      ))}
    </div>
  );
}
