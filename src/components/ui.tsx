import { useEffect, useRef, type ButtonHTMLAttributes, type ReactNode } from "react";
import type { Status } from "../types";
import { STATUS_LABEL } from "../types";

type Variant = "default" | "accent" | "nav" | "danger" | "ghost";

const VARIANTS: Record<Variant, string> = {
  default: "bg-paper border border-[#b9ccbf] text-ink hover:bg-well",
  accent: "bg-teal border border-teal text-paper hover:bg-teal-dark",
  nav: "bg-nav-raised border border-[#52776a] text-light hover:bg-[#365f50]",
  danger: "bg-paper border border-[#d9b8a6] text-warn hover:bg-[#fbf3ee]",
  ghost: "bg-transparent border border-transparent text-ink hover:bg-well",
};

export function Button({ variant = "default", className = "", ...props }: ButtonHTMLAttributes<HTMLButtonElement> & { variant?: Variant }) {
  return (
    <button
      {...props}
      className={`inline-flex items-center gap-1.5 rounded-md px-3 py-1.5 text-sm font-medium whitespace-nowrap transition-colors disabled:cursor-not-allowed disabled:opacity-45 ${VARIANTS[variant]} ${className}`}
    />
  );
}

const STATUS_STYLE: Record<Status, string> = {
  queued: "bg-light text-muted",
  reading: "bg-light text-teal",
  translating: "bg-light text-teal",
  awaiting: "bg-[#fdf0c4] text-[#6b5310]",
  ready: "bg-lime text-ink",
  partial: "bg-[#f6e7d6] text-warn",
  error: "bg-[#f7d9cc] text-warn",
};

export function StatusBadge({ status }: { status: Status }) {
  return <span className={`rounded-full px-2 py-0.5 text-xs font-semibold ${STATUS_STYLE[status]}`}>{STATUS_LABEL[status]}</span>;
}

export function Progress({ value, max }: { value: number; max: number }) {
  const percent = max > 0 ? Math.round((value / max) * 100) : 0;
  return (
    <div className="h-1.5 w-full overflow-hidden rounded-full bg-line" role="progressbar" aria-valuenow={percent} aria-valuemin={0} aria-valuemax={100}>
      <div className="h-full bg-teal transition-[width]" style={{ width: `${percent}%` }} />
    </div>
  );
}

export function Modal({ title, children, footer, onClose, wide }: { title: string; children: ReactNode; footer: ReactNode; onClose: () => void; wide?: boolean }) {
  const panel = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => event.key === "Escape" && onClose();
    window.addEventListener("keydown", onKey);
    panel.current?.querySelector<HTMLElement>("input, select, textarea, button")?.focus();
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);
  return (
    <div className="fixed inset-0 z-40 flex items-center justify-center bg-ink/30 p-6" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div ref={panel} role="dialog" aria-modal="true" aria-label={title} className={`flex max-h-full w-full flex-col rounded-xl bg-paper shadow-xl ${wide ? "max-w-2xl" : "max-w-md"}`}>
        <h2 className="border-b border-line px-5 py-3.5 text-base font-semibold">{title}</h2>
        <div className="overflow-auto px-5 py-4">{children}</div>
        <div className="flex justify-end gap-2 border-t border-line px-5 py-3">{footer}</div>
      </div>
    </div>
  );
}

export function Field({ label, hint, children }: { label: string; hint?: string; children: ReactNode }) {
  return (
    <label className="mb-3 block">
      <span className="mb-1 block text-sm font-medium">{label}</span>
      {children}
      {hint && <span className="mt-1 block text-xs text-muted">{hint}</span>}
    </label>
  );
}

export const inputClass = "w-full rounded-md border border-[#b9ccbf] bg-paper px-2.5 py-1.5 text-sm";
