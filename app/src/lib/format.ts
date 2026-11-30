import type { Category } from "../api";

const MIN = 60_000;
const HOUR = 60 * MIN;
const DAY = 24 * HOUR;

/** "9:41", "Yesterday", "Tue", "12 Nov" or "12 Nov 2025", like a mail client. */
export function shortDate(ms: number, now = Date.now()): string {
  const d = new Date(ms);
  const today = new Date(now);
  const startOfToday = new Date(today.getFullYear(), today.getMonth(), today.getDate()).getTime();
  if (ms >= startOfToday) return d.toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" });
  if (ms >= startOfToday - DAY) return "Yesterday";
  if (ms >= startOfToday - 6 * DAY) return d.toLocaleDateString(undefined, { weekday: "short" });
  if (d.getFullYear() === today.getFullYear()) return d.toLocaleDateString(undefined, { day: "numeric", month: "short" });
  return d.toLocaleDateString(undefined, { day: "numeric", month: "short", year: "numeric" });
}

export function fullDate(ms: number): string {
  return new Date(ms).toLocaleString(undefined, {
    weekday: "short",
    day: "numeric",
    month: "short",
    year: "numeric",
    hour: "numeric",
    minute: "2-digit",
  });
}

/** "just now", "5 min ago", "3 h ago", "2 days ago". */
export function ago(ms: number, now = Date.now()): string {
  const d = Math.max(0, now - ms);
  if (d < MIN) return "just now";
  if (d < HOUR) return `${Math.floor(d / MIN)} min ago`;
  if (d < DAY) return `${Math.floor(d / HOUR)} h ago`;
  const days = Math.floor(d / DAY);
  return days === 1 ? "1 day ago" : `${days} days ago`;
}

export function greeting(now = new Date()): string {
  const h = now.getHours();
  if (h < 12) return "Good morning";
  if (h < 18) return "Good afternoon";
  return "Good evening";
}

export const CATEGORY: Record<Category, { label: string; dot: string }> = {
  quoteRequest: { label: "Quote request", dot: "bg-violet-500" },
  order: { label: "Order", dot: "bg-sky-500" },
  invoice: { label: "Invoice", dot: "bg-amber-500" },
  support: { label: "Support", dot: "bg-rose-500" },
  supplier: { label: "Supplier", dot: "bg-teal-500" },
  newsletter: { label: "Newsletter", dot: "bg-zinc-400" },
  marketing: { label: "Marketing", dot: "bg-orange-400" },
  personal: { label: "Personal", dot: "bg-emerald-500" },
  other: { label: "Other", dot: "bg-zinc-400" },
};

export const PRIORITY: Record<number, { label: string; tone: string }> = {
  1: { label: "Urgent", tone: "text-danger" },
  2: { label: "Normal", tone: "text-ink-2" },
  3: { label: "Low", tone: "text-muted" },
};

export function senderName(a: { name: string; addr: string }): string {
  return a.name || a.addr || "Unknown sender";
}

export function initials(s: string): string {
  const parts = s.replace(/[<>"@.]/g, " ").trim().split(/\s+/).filter(Boolean);
  return ((parts[0]?.[0] ?? "?") + (parts[1]?.[0] ?? "")).toUpperCase();
}

/** True on macOS, where shortcuts use ⌘ instead of Ctrl. */
export const isMac = typeof navigator !== "undefined" && /Mac|iPhone|iPad/.test(navigator.platform);
export const mod = isMac ? "⌘" : "Ctrl";

/** "S$1,234.50" from cents. Display only; maths stays in Rust. */
export function money(cents: number, currency = "SGD"): string {
  const whole = Math.trunc(Math.abs(cents) / 100).toLocaleString("en-SG");
  const frac = String(Math.abs(cents) % 100).padStart(2, "0");
  const sign = cents < 0 ? "-" : "";
  const symbol = currency === "SGD" ? "S$" : `${currency} `;
  return `${sign}${symbol}${whole}.${frac}`;
}

/** Cents from what a person types: "12.5", "1,200", "S$3.99". Null if it is not a plain amount. */
export function parseCents(input: string): number | null {
  const s = input.trim().replace(/^(S\$|\$|SGD)\s*/i, "").replace(/[,\s]/g, "");
  const m = /^(\d*)(?:\.(\d{0,2}))?$/.exec(s);
  if (!m || (m[1] === "" && !m[2])) return null;
  const whole = m[1] === "" ? 0 : Number(m[1]);
  const frac = Number((m[2] ?? "").padEnd(2, "0"));
  const cents = whole * 100 + frac;
  return Number.isSafeInteger(cents) ? cents : null;
}

/** Cents back to an input value: 1250 becomes "12.50". */
export function centsInput(cents: number): string {
  return `${Math.trunc(cents / 100)}.${String(cents % 100).padStart(2, "0")}`;
}

/** Basis points from a percent string: "12.5" becomes 1250. */
export function parsePercent(input: string): number | null {
  const m = /^(\d{1,3})(?:\.(\d{0,2}))?$/.exec(input.trim().replace(/%$/, ""));
  if (!m) return null;
  const bp = Number(m[1]) * 100 + Number((m[2] ?? "").padEnd(2, "0"));
  return bp > 0 && bp <= 10000 ? bp : null;
}

export function percent(bp: number): string {
  const s = (bp / 100).toFixed(2).replace(/\.?0+$/, "");
  return `${s}%`;
}

export function qty(n: number): string {
  return n.toLocaleString("en-SG");
}

/** A date input value (yyyy-mm-dd) in local time. */
export function dateInput(ms: number | null): string {
  if (ms == null) return "";
  const d = new Date(ms);
  const p = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`;
}

/** Start (or end) of the local day for a date input value. */
export function fromDateInput(v: string, endOfDay = false): number | null {
  if (!v) return null;
  const [y, m, d] = v.split("-").map(Number);
  const t = endOfDay ? new Date(y, m - 1, d, 23, 59, 59, 999) : new Date(y, m - 1, d);
  return t.getTime();
}

export function bytes(n: number): string {
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${Math.round(n / 1024)} KB`;
  return `${(n / 1024 / 1024).toFixed(1)} MB`;
}
