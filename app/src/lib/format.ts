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
