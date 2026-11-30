import { useEffect, useState, type ReactNode } from "react";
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

export const selectClass =
  "h-8 rounded-md border border-line bg-panel px-2 text-[13px] text-ink outline-none focus:border-accent focus:ring-2 focus:ring-accent/20 disabled:opacity-50";

/** Small pill: a tier, a status, a source. */
export function Badge({ tone = "neutral", children, title }: { tone?: "neutral" | "accent" | "ok" | "warn" | "danger"; children: ReactNode; title?: string }) {
  const t = {
    neutral: "border-line-soft bg-sunken text-ink-2",
    accent: "border-transparent bg-accent-soft text-accent",
    ok: "border-transparent bg-ok/10 text-ok",
    warn: "border-transparent bg-warn/10 text-warn",
    danger: "border-transparent bg-danger/10 text-danger",
  }[tone];
  return (
    <span title={title} className={cx("inline-flex h-5 shrink-0 items-center gap-1 rounded-full border px-2 text-[11px] font-medium", t)}>
      {children}
    </span>
  );
}

/** A segmented switch, like Motion's view tabs. */
export function Segmented<T extends string>({ value, options, onChange }: { value: T; options: { value: T; label: string }[]; onChange: (v: T) => void }) {
  return (
    <div role="tablist" className="inline-flex h-7 items-center rounded-md bg-sunken p-0.5">
      {options.map((o) => (
        <button
          key={o.value}
          role="tab"
          aria-selected={o.value === value}
          onClick={() => onChange(o.value)}
          className={cx(
            "h-6 rounded-[5px] px-2.5 text-xs font-medium",
            o.value === value ? "bg-panel text-ink shadow-[0_0_0_1px_var(--c-line)]" : "text-muted hover:text-ink-2",
          )}
        >
          {o.label}
        </button>
      ))}
    </div>
  );
}

export function SearchBox({ value, onChange, placeholder, autoFocus }: { value: string; onChange: (v: string) => void; placeholder: string; autoFocus?: boolean }) {
  return (
    <div className="flex h-7 items-center gap-1.5 rounded-md border border-line bg-panel px-2 focus-within:border-accent">
      <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" className="text-muted" aria-hidden>
        <circle cx="11" cy="11" r="7" />
        <path d="m20 20-3.5-3.5" />
      </svg>
      <input
        value={value}
        autoFocus={autoFocus}
        onChange={(e) => onChange(e.target.value)}
        placeholder={placeholder}
        aria-label={placeholder}
        className="w-44 bg-transparent text-xs outline-none placeholder:text-muted"
      />
    </div>
  );
}

/** A delete button that asks once, inline, instead of a blocking dialog. */
export function ConfirmButton({ label, confirm, onConfirm, disabled }: { label: ReactNode; confirm: string; onConfirm: () => void; disabled?: boolean }) {
  const [armed, setArmed] = useState(false);
  useEffect(() => {
    if (!armed) return;
    const t = setTimeout(() => setArmed(false), 4000);
    return () => clearTimeout(t);
  }, [armed]);
  return (
    <Button
      variant="danger"
      size="sm"
      disabled={disabled}
      onClick={() => {
        if (armed) {
          setArmed(false);
          onConfirm();
        } else setArmed(true);
      }}
    >
      {armed ? confirm : label}
    </Button>
  );
}

/** A labelled block inside a side panel. */
export function PanelSection({ title, action, children }: { title: string; action?: ReactNode; children: ReactNode }) {
  return (
    <section className="border-b border-line-soft px-6 py-4">
      <div className="mb-2.5 flex items-center gap-2">
        <h3 className="text-[11px] font-semibold uppercase tracking-wide text-muted">{title}</h3>
        <div className="ml-auto flex items-center gap-1.5">{action}</div>
      </div>
      {children}
    </section>
  );
}

/** Mini stat for page headers. */
export function MiniStat({ label, value, tone }: { label: string; value: ReactNode; tone?: "danger" | "accent" }) {
  return (
    <div className="flex items-baseline gap-1.5">
      <span className={cx("text-[13px] font-semibold tabular-nums", tone === "danger" ? "text-danger" : tone === "accent" ? "text-accent" : "text-ink")}>{value}</span>
      <span className="text-xs text-muted">{label}</span>
    </div>
  );
}
