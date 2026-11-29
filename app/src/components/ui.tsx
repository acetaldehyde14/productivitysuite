import type { ReactNode } from "react";
import { CATEGORY, initials, PRIORITY } from "../lib/format";
import type { Category } from "../api";

export function cx(...c: (string | false | null | undefined)[]) {
  return c.filter(Boolean).join(" ");
}

/** The bar at the top of every page. */
export function TopBar({ title, sub, children }: { title: ReactNode; sub?: ReactNode; children?: ReactNode }) {
  return (
    <header className="flex h-12 shrink-0 items-center gap-3 border-b border-line px-5">
      <h1 className="text-[13px] font-semibold">{title}</h1>
      {sub && <span className="text-muted">{sub}</span>}
      <div className="ml-auto flex items-center gap-1.5">{children}</div>
    </header>
  );
}

export function PageHeader({ title, children }: { title: string; children?: ReactNode }) {
  return (
    <header className="mb-6">
      <h1 className="text-lg font-semibold tracking-tight">{title}</h1>
      {children && <p className="mt-1 text-ink-2">{children}</p>}
    </header>
  );
}

export function Section({ title, hint, children }: { title: string; hint?: ReactNode; children: ReactNode }) {
  return (
    <section className="mb-5 max-w-2xl rounded-xl border border-line bg-panel">
      <div className="border-b border-line-soft px-5 py-3">
        <h2 className="text-[13px] font-semibold">{title}</h2>
        {hint && <p className="mt-0.5 text-xs text-muted">{hint}</p>}
      </div>
      <div className="flex flex-col gap-4 px-5 py-4">{children}</div>
    </section>
  );
}

export function Field({ label, hint, children }: { label: string; hint?: ReactNode; children: ReactNode }) {
  return (
    <label className="flex flex-col gap-1.5">
      <span className="text-xs font-medium text-ink-2">{label}</span>
      {children}
      {hint && <span className="text-xs text-muted">{hint}</span>}
    </label>
  );
}

export const inputClass =
  "h-8 rounded-md border border-line bg-panel px-2.5 text-[13px] text-ink outline-none placeholder:text-muted focus:border-accent focus:ring-2 focus:ring-accent/20 disabled:opacity-50";

type ButtonProps = React.ButtonHTMLAttributes<HTMLButtonElement> & {
  variant?: "primary" | "secondary" | "ghost" | "danger";
  size?: "sm" | "md";
};

export function Button({ children, variant = "primary", size = "md", className, ...props }: ButtonProps) {
  const styles = {
    primary: "bg-accent text-accent-ink hover:opacity-90",
    secondary: "border border-line bg-panel text-ink hover:bg-hover",
    ghost: "text-ink-2 hover:bg-hover hover:text-ink",
    danger: "border border-line bg-panel text-danger hover:bg-hover",
  }[variant];
  const sizes = { sm: "h-7 px-2 text-xs gap-1", md: "h-8 px-3 text-[13px] gap-1.5" }[size];
  return (
    <button
      type="button"
      {...props}
      className={cx(
        "inline-flex shrink-0 items-center justify-center rounded-md font-medium transition-colors disabled:pointer-events-none disabled:opacity-50",
        styles,
        sizes,
        className,
      )}
    >
      {children}
    </button>
  );
}

export function Kbd({ children }: { children: ReactNode }) {
  return (
    <kbd className="inline-flex h-[18px] min-w-[18px] items-center justify-center rounded border border-line bg-sunken px-1 font-sans text-[10px] font-medium text-muted">
      {children}
    </kbd>
  );
}

export function Toggle({ checked, onChange, label, hint }: { checked: boolean; onChange: (v: boolean) => void; label: string; hint?: string }) {
  return (
    <div className="flex items-start justify-between gap-6">
      <div>
        <div className="font-medium">{label}</div>
        {hint && <p className="mt-0.5 text-xs text-muted">{hint}</p>}
      </div>
      <button
        type="button"
        role="switch"
        aria-checked={checked}
        aria-label={label}
        onClick={() => onChange(!checked)}
        className={cx("relative mt-0.5 h-5 w-9 shrink-0 rounded-full transition-colors", checked ? "bg-accent" : "bg-line")}
      >
        <span
          className={cx(
            "absolute top-0.5 h-4 w-4 rounded-full bg-white shadow-sm transition-all",
            checked ? "left-[18px]" : "left-0.5",
          )}
        />
      </button>
    </div>
  );
}

export function Notice({ kind, children }: { kind: "ok" | "error" | "info"; children: ReactNode }) {
  const tone = { ok: "text-ok", error: "text-danger", info: "text-ink-2" }[kind];
  return (
    <p role={kind === "error" ? "alert" : "status"} className={cx("text-xs", tone)}>
      {children}
    </p>
  );
}

export function CategoryTag({ category }: { category: Category }) {
  const c = CATEGORY[category];
  return (
    <span className="inline-flex items-center gap-1.5 rounded-full border border-line-soft bg-sunken px-2 py-0.5 text-[11px] font-medium text-ink-2">
      <span className={cx("h-1.5 w-1.5 rounded-full", c.dot)} />
      {c.label}
    </span>
  );
}

export function PriorityTag({ priority }: { priority: number }) {
  const p = PRIORITY[priority] ?? PRIORITY[2];
  if (priority === 2) return null;
  return <span className={cx("text-[11px] font-semibold", p.tone)}>{p.label}</span>;
}

export function Avatar({ name, size = 28 }: { name: string; size?: number }) {
  // A stable soft color per sender.
  let h = 0;
  for (const ch of name) h = (h * 31 + ch.charCodeAt(0)) % 360;
  return (
    <span
      className="inline-flex shrink-0 items-center justify-center rounded-full text-[11px] font-semibold text-white"
      style={{ width: size, height: size, background: `hsl(${h} 45% 55%)` }}
      aria-hidden
    >
      {initials(name)}
    </span>
  );
}

export function Empty({ icon, title, children }: { icon?: ReactNode; title: string; children?: ReactNode }) {
  return (
    <div className="flex flex-col items-center justify-center gap-2 px-6 py-16 text-center">
      {icon && <div className="mb-1 text-muted">{icon}</div>}
      <div className="font-medium">{title}</div>
      {children && <div className="max-w-sm text-ink-2">{children}</div>}
    </div>
  );
}

export function Spinner() {
  return <span className="inline-block h-3.5 w-3.5 animate-spin rounded-full border-2 border-line border-t-accent" aria-label="Loading" />;
}
