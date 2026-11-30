import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Archive,
  ArchiveRestore,
  Building2,
  ChevronDown,
  ChevronUp,
  Filter,
  ImageOff,
  Inbox as InboxIcon,
  Link2,
  Paperclip,
  RefreshCw,
  Reply,
  Sparkles,
  Tag,
  Undo2,
  UserPlus,
} from "lucide-react";
import { api, unwrap, type Category, type MailView, type MessageSummary } from "../api";
import { DraftPanel } from "../components/DraftPanel";
import { MailFrame } from "../components/MailFrame";
import { Avatar, Button, cx, Empty, Kbd, Notice, PriorityTag, Spinner } from "../components/ui";
import { CATEGORY, fullDate, senderName, shortDate } from "../lib/format";
import { useNav } from "../lib/nav";
import { newCustomerFrom } from "./Customers";

const TITLES: Record<MailView, string> = { inbox: "Inbox", needsReply: "Needs reply", done: "Done" };

/** Mail that goes under "Other", like Outlook's Focused Inbox. */
const OTHER: Category[] = ["newsletter", "marketing"];
type Tab = "focused" | "other";

// ---- list width, dragged by the user and kept on this computer ----

const WIDTH_KEY = "ui.mailListWidth";
const MIN_W = 280;
const MAX_W = 640;

function useListWidth() {
  const [w, setW] = useState(() => {
    const n = Number(localStorage.getItem(WIDTH_KEY));
    return n >= MIN_W && n <= MAX_W ? n : 360;
  });
  const start = useCallback(
    (e: React.MouseEvent) => {
      e.preventDefault();
      const x0 = e.clientX;
      const w0 = w;
      let last = w0;
      const move = (ev: MouseEvent) => {
        last = Math.min(MAX_W, Math.max(MIN_W, w0 + ev.clientX - x0));
        setW(last);
      };
      const up = () => {
        window.removeEventListener("mousemove", move);
        window.removeEventListener("mouseup", up);
        document.body.style.cursor = "";
        localStorage.setItem(WIDTH_KEY, String(last));
      };
      document.body.style.cursor = "col-resize";
      window.addEventListener("mousemove", move);
      window.addEventListener("mouseup", up);
    },
    [w],
  );
  return [w, start] as const;
}

// ---- date groups, like Outlook ----

const DAY = 86_400_000;

function groupOf(ms: number, now = new Date()): string {
  const today = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  if (ms >= today) return "Today";
  if (ms >= today - DAY) return "Yesterday";
  const weekStart = today - ((now.getDay() + 6) % 7) * DAY; // Monday
  if (ms >= weekStart) return "This week";
  if (ms >= weekStart - 7 * DAY) return "Last week";
  const d = new Date(ms);
  if (d.getFullYear() === now.getFullYear() && d.getMonth() === now.getMonth()) return "Earlier this month";
  return d.toLocaleDateString(undefined, { month: "long", year: d.getFullYear() === now.getFullYear() ? undefined : "numeric" });
}

export function InboxPage({
  view,
  selectedId,
  onSelect,
}: {
  view: MailView;
  selectedId: string | null;
  onSelect: (id: string | null) => void;
}) {
  const qc = useQueryClient();
  const [category, setCategory] = useState<Category | null>(null);
  const [tab, setTab] = useState<Tab>("focused");
  const [listWidth, startDrag] = useListWidth();
  const list = useQuery({
    queryKey: ["messages", view, category],
    queryFn: () => unwrap(api.listMessages({ view, category, search: null, limit: 300, offset: 0 })),
  });
  const accounts = useQuery({ queryKey: ["accounts"], queryFn: () => unwrap(api.listAccounts()) });
  const sync = useMutation({ mutationFn: () => unwrap(api.syncNow()) });
  const nav = useNav();

  // Focused and Other only split the inbox and done views, and only when
  // no category filter is picked.
  const tabs = view !== "needsReply" && !category;
  const all = list.data ?? [];
  const isOther = (m: MessageSummary) => !!m.triage && OTHER.includes(m.triage.category);
  const rows = tabs ? all.filter((m) => (tab === "other" ? isOther(m) : !isOther(m))) : all;
  const otherUnread = all.filter((m) => isOther(m) && !m.seen).length;
  const index = rows.findIndex((m) => m.id === selectedId);

  // A message picked elsewhere may sit under the other tab: show that tab.
  // Otherwise pick the first message when the selection is not in this list.
  useEffect(() => {
    if (index !== -1) return;
    const picked = selectedId ? all.find((m) => m.id === selectedId) : undefined;
    if (tabs && picked) {
      const want: Tab = isOther(picked) ? "other" : "focused";
      if (want !== tab) {
        setTab(want);
        return;
      }
    }
    if (rows.length) onSelect(rows[0].id);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [rows, index, selectedId, tabs, tab, onSelect]);

  const handled = useMutation({
    mutationFn: ({ id, done }: { id: string; done: boolean }) => unwrap(api.setHandled(id, done)),
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: ["messages"] });
      qc.invalidateQueries({ queryKey: ["counts"] });
    },
  });

  const toggleDone = (m: MessageSummary | undefined) => {
    if (!m) return;
    // Move the selection on before the row leaves the list.
    const next = rows[index + 1] ?? rows[index - 1];
    handled.mutate({ id: m.id, done: !m.handled });
    onSelect(next?.id ?? null);
  };

  // j and k move, e marks done, like most fast mail clients.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const t = e.target as HTMLElement;
      if (t.tagName === "INPUT" || t.tagName === "TEXTAREA" || t.tagName === "SELECT" || e.metaKey || e.ctrlKey || e.altKey) return;
      if (e.key === "j" || e.key === "ArrowDown") {
        e.preventDefault();
        const n = rows[Math.min(rows.length - 1, index + 1)];
        if (n) onSelect(n.id);
      } else if (e.key === "k" || e.key === "ArrowUp") {
        e.preventDefault();
        const n = rows[Math.max(0, index - 1)];
        if (n) onSelect(n.id);
      } else if (e.key === "e") {
        toggleDone(rows[index]);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  const categories = useMemo(() => Object.keys(CATEGORY) as Category[], []);
  const noAccount = accounts.data && accounts.data.length === 0;

  // Rows with a date group header in front of the first of each group.
  const grouped: { header?: string; m: MessageSummary }[] = [];
  let lastGroup = "";
  for (const m of rows) {
    const g = groupOf(m.date);
    grouped.push(g !== lastGroup ? { header: g, m } : { m });
    lastGroup = g;
  }

  return (
    <div className="flex min-h-0 flex-1">
      {/* Message list */}
      <div className="flex shrink-0 flex-col border-r border-line bg-panel" style={{ width: listWidth }}>
        <div className="flex h-12 shrink-0 items-center gap-2 border-b border-line px-4">
          <h1 className="text-[15px] font-semibold">{TITLES[view]}</h1>
          {list.data && <span className="text-xs text-muted">{rows.length}</span>}
          <div className="ml-auto flex items-center gap-1">
            <label className="relative" title="Filter by category">
              <Filter size={13} className={cx("pointer-events-none absolute left-2 top-1/2 -translate-y-1/2", category ? "text-accent" : "text-muted")} />
              <select
                aria-label="Filter by category"
                value={category ?? ""}
                onChange={(e) => setCategory((e.target.value || null) as Category | null)}
                className="h-7 w-[118px] appearance-none rounded-md border border-line bg-panel pl-7 pr-2 text-xs text-ink-2 outline-none hover:bg-hover"
              >
                <option value="">All</option>
                {categories.map((c) => (
                  <option key={c} value={c}>
                    {CATEGORY[c].label}
                  </option>
                ))}
              </select>
            </label>
            <Button variant="ghost" size="sm" onClick={() => sync.mutate()} disabled={sync.isPending} title="Check for new mail">
              <RefreshCw size={13} className={sync.isPending ? "animate-spin" : ""} />
            </Button>
          </div>
        </div>

        {tabs && (
          <div className="flex shrink-0 gap-5 border-b border-line px-4" role="tablist">
            {(["focused", "other"] as Tab[]).map((t) => (
              <button
                key={t}
                role="tab"
                aria-selected={tab === t}
                onClick={() => setTab(t)}
                className={cx(
                  "-mb-px border-b-2 py-2 text-[13px]",
                  tab === t ? "border-accent font-semibold text-ink" : "border-transparent text-ink-2 hover:text-ink",
                )}
              >
                {t === "focused" ? "Focused" : "Other"}
                {t === "other" && otherUnread > 0 && <span className="ml-1.5 text-xs font-normal text-muted">{otherUnread}</span>}
              </button>
            ))}
          </div>
        )}

        {list.isError && (
          <div className="p-4">
            <Notice kind="error">Could not load mail: {list.error.message}</Notice>
          </div>
        )}
        <ul className="min-h-0 flex-1 overflow-y-auto" role="listbox" aria-label={TITLES[view]}>
          {grouped.map(({ header, m }) => (
            <li key={m.id} role="presentation">
              {header && (
                <div className="sticky top-0 z-[1] border-b border-line-soft bg-sunken/95 px-4 py-1 text-[11px] font-semibold text-ink-2 backdrop-blur">
                  {header}
                </div>
              )}
              <Row m={m} active={m.id === selectedId} onClick={() => onSelect(m.id)} />
            </li>
          ))}
        </ul>
        {list.data && rows.length === 0 && (
          <Empty
            icon={<InboxIcon size={22} />}
            title={noAccount ? "No mail account yet" : view === "needsReply" ? "All caught up" : tabs && tab === "other" ? "No newsletters or marketing" : "Nothing here"}
          >
            {noAccount ? (
              <>
                Add your company mail account in{" "}
                <button className="text-accent underline" onClick={() => nav.go("settings")}>
                  Settings
                </button>
                .
              </>
            ) : view === "needsReply" ? (
              "No open mail is waiting on a reply."
            ) : null}
          </Empty>
        )}
        <div className="flex items-center gap-3 border-t border-line px-4 py-1.5 text-[11px] text-muted">
          <span className="flex items-center gap-1">
            <Kbd>J</Kbd>
            <Kbd>K</Kbd> move
          </span>
          <span className="flex items-center gap-1">
            <Kbd>E</Kbd> {view === "done" ? "back to inbox" : "done"}
          </span>
        </div>
      </div>

      {/* Drag to resize the list */}
      <div
        role="separator"
        aria-orientation="vertical"
        aria-label="Resize message list"
        onMouseDown={startDrag}
        className="-ml-[3px] w-[5px] shrink-0 cursor-col-resize hover:bg-accent/30"
      />

      {/* Reading pane */}
      <div className="flex min-w-0 flex-1 flex-col bg-canvas">
        {selectedId && index !== -1 ? (
          <Reader id={selectedId} onToggleDone={(m) => toggleDone(m)} />
        ) : (
          list.data && rows.length > 0 && <Empty title="Pick a message to read" />
        )}
      </div>
    </div>
  );
}

function Row({ m, active, onClick }: { m: MessageSummary; active: boolean; onClick: () => void }) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (active) ref.current?.scrollIntoView({ block: "nearest" });
  }, [active]);
  const t = m.triage;
  const unread = !m.seen;
  return (
    <div
      ref={ref}
      role="option"
      aria-selected={active}
      onClick={onClick}
      className={cx(
        "relative flex cursor-default gap-3 border-b border-line-soft py-2.5 pl-4 pr-3",
        active ? "bg-accent-soft" : "hover:bg-hover/60",
      )}
    >
      {/* Outlook marks unread mail with a bar on the left. */}
      {unread && <span className="absolute inset-y-0 left-0 w-[3px] bg-accent" aria-label="Unread" />}
      <Avatar name={senderName(m.from)} size={32} />
      <div className="min-w-0 flex-1">
        <div className="flex items-baseline gap-2">
          <span className={cx("min-w-0 flex-1 truncate", unread ? "font-semibold text-ink" : "text-ink")}>{senderName(m.from)}</span>
          {m.hasAttachments && <Paperclip size={12} className="shrink-0 text-muted" />}
          <span className={cx("shrink-0 text-[11px] tabular-nums", unread ? "font-semibold text-accent" : "text-muted")}>{shortDate(m.date)}</span>
        </div>
        <div className={cx("truncate text-[13px]", unread ? "font-semibold text-accent" : "text-ink-2")}>{m.subject}</div>
        <div className="mt-0.5 truncate text-xs text-muted">{t?.summary ?? m.snippet}</div>
        {t && (
          <div className="mt-1 flex items-center gap-2">
            <span className="inline-flex items-center gap-1.5 rounded-sm bg-sunken px-1.5 py-px text-[10.5px] text-ink-2">
              <span className={cx("h-1.5 w-1.5 rounded-full", CATEGORY[t.category].dot)} />
              {CATEGORY[t.category].label}
            </span>
            {t.priority === 1 && <PriorityTag priority={t.priority} />}
            {t.needsReply && !m.answered && <span className="text-[11px] font-medium text-accent">Reply</span>}
            {m.answered && <span className="text-[11px] text-ok">Replied</span>}
          </div>
        )}
      </div>
    </div>
  );
}

function Reader({ id, onToggleDone }: { id: string; onToggleDone: (m: MessageSummary) => void }) {
  const qc = useQueryClient();
  const msg = useQuery({ queryKey: ["message", id], queryFn: () => unwrap(api.getMessage(id)) });
  const settings = useQuery({ queryKey: ["settings"], queryFn: () => unwrap(api.getSettings()) });
  const [showRemote, setShowRemote] = useState(false);
  const remote = showRemote || !!settings.data?.mail.remoteImages;
  const html = useQuery({
    queryKey: ["messageHtml", id, remote],
    queryFn: () => unwrap(api.messageHtml(id, remote)),
    enabled: !!msg.data?.bodyHtml,
  });
  const [hover, setHover] = useState<string | null>(null);
  const [summaryOpen, setSummaryOpen] = useState(true);
  const openLink = useMutation({ mutationFn: (url: string) => unwrap(api.openMailLink(url)) });
  const replyRef = useRef<HTMLDivElement>(null);
  const [startDraft, setStartDraft] = useState(0);
  const reply = () => {
    replyRef.current?.scrollIntoView({ behavior: "smooth", block: "start" });
    setStartDraft((n) => n + 1);
  };
  const resort = useMutation({
    mutationFn: () => unwrap(api.retriage(id)),
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: ["message", id] });
      qc.invalidateQueries({ queryKey: ["messages"] });
    },
  });

  // A new message starts with pictures off again.
  useEffect(() => {
    setShowRemote(false);
    setHover(null);
    openLink.reset();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [id]);

  if (msg.isError) return <div className="p-6"><Notice kind="error">{msg.error.message}</Notice></div>;
  if (!msg.data) return <div className="p-6"><Spinner /></div>;
  const m = msg.data;
  const t = m.triage;
  const byRule = t?.model === "rule";

  return (
    <div className="relative flex min-h-0 flex-1 flex-col">
      {/* Command bar */}
      <div className="flex h-12 shrink-0 items-center gap-1 border-b border-line bg-panel px-4">
        <Button variant="primary" size="sm" onClick={reply} title="Draft a reply with AI. Nothing is sent until you approve it.">
          <Reply size={13} /> Reply
        </Button>
        <div className="mx-1 h-5 w-px bg-line" />
        <Button variant="ghost" size="sm" onClick={() => onToggleDone(m)}>
          {m.handled ? <ArchiveRestore size={13} /> : <Archive size={13} />}
          {m.handled ? "Move to inbox" : "Mark done"}
        </Button>
        <Button variant="ghost" size="sm" onClick={() => resort.mutate()} disabled={resort.isPending}>
          <Sparkles size={13} />
          {resort.isPending ? "Sorting…" : "Sort again"}
        </Button>
        {resort.isError && <Notice kind="error">{resort.error.message}</Notice>}
      </div>

      <div className="min-h-0 flex-1 overflow-y-auto">
        <div className="mx-auto max-w-[1100px] px-6 pb-8 pt-5">
          {/* Header */}
          <h2 className="selectable text-[20px] font-semibold leading-snug tracking-tight">{m.subject}</h2>
          <div className="mt-3 flex items-start gap-3">
            <Avatar name={senderName(m.from)} size={40} />
            <div className="min-w-0 flex-1">
              <div className="selectable flex flex-wrap items-baseline gap-x-2">
                <span className="font-semibold">{senderName(m.from)}</span>
                {m.from.name && <span className="text-[13px] text-muted">&lt;{m.from.addr}&gt;</span>}
              </div>
              <div className="selectable mt-0.5 truncate text-xs text-ink-2">
                To: {m.to.map((a) => a.name || a.addr).join("; ") || "me"}
                {m.cc.length > 0 && <> · Cc: {m.cc.map((a) => a.name || a.addr).join("; ")}</>}
              </div>
              <SenderCustomer from={m.from} />
            </div>
            <div className="shrink-0 pt-0.5 text-xs text-muted">{fullDate(m.date)}</div>
          </div>

          {/* Info bars */}
          <div className="mt-4 flex flex-col gap-2">
            {byRule && t && (
              <div className="flex items-center gap-2 rounded-md border border-line bg-panel px-3 py-2 text-xs text-ink-2">
                <Filter size={13} className="text-muted" /> {t.summary} Change rules in Settings.
              </div>
            )}
            {t && !byRule && (
              <div className="rounded-md border border-line bg-panel">
                <button
                  className="flex w-full items-center gap-2 px-3 py-2 text-left text-xs"
                  onClick={() => setSummaryOpen((o) => !o)}
                  aria-expanded={summaryOpen}
                >
                  <Sparkles size={13} className="text-accent" />
                  <span className="font-medium text-ink-2">AI summary</span>
                  <span className="inline-flex items-center gap-1.5 text-ink-2">
                    <span className={cx("h-1.5 w-1.5 rounded-full", CATEGORY[t.category].dot)} />
                    {CATEGORY[t.category].label}
                  </span>
                  <PriorityTag priority={t.priority} />
                  <span className="text-muted">{m.answered ? "Replied" : t.needsReply ? "Needs a reply" : "No reply needed"}</span>
                  <span className="ml-auto text-muted">{summaryOpen ? <ChevronUp size={13} /> : <ChevronDown size={13} />}</span>
                </button>
                {summaryOpen && (
                  <div className="border-t border-line-soft px-3 py-2">
                    <p className="selectable leading-relaxed">{t.summary}</p>
                    <p className="mt-1 text-[11px] text-muted">Sorted by {t.model}. A suggestion; check the mail itself.</p>
                  </div>
                )}
              </div>
            )}
            {!t && (
              <div className="rounded-md border border-dashed border-line px-3 py-2 text-xs text-muted">
                Not sorted yet. It is sorted once an AI provider is set up in Settings.
              </div>
            )}
            {html.data?.blockedRemote && !remote && (
              <div className="flex items-center gap-2 rounded-md border border-line bg-panel px-3 py-2 text-xs text-ink-2">
                <ImageOff size={13} className="text-muted" />
                Pictures were blocked to protect your privacy.
                <button className="font-medium text-accent hover:underline" onClick={() => setShowRemote(true)}>
                  Show pictures
                </button>
              </div>
            )}
            {openLink.isError && <Notice kind="error">{openLink.error.message}</Notice>}
          </div>

          {m.attachments.length > 0 && (
            <div className="mt-3 flex flex-wrap gap-2">
              {m.attachments.map((a, i) => (
                <span key={i} className="inline-flex items-center gap-1.5 rounded-md border border-line bg-panel px-2 py-1 text-xs text-ink-2">
                  <Paperclip size={12} />
                  {a.name}
                  <span className="text-muted">{Math.max(1, Math.round(a.size / 1024))} KB</span>
                </span>
              ))}
            </div>
          )}

          {/* Body */}
          <div className="mt-4">
            {m.bodyHtml ? (
              html.data ? (
                <MailFrame html={html.data.html} remoteImages={remote} onLink={(url) => openLink.mutate(url)} onHover={setHover} />
              ) : html.isError ? (
                <Notice kind="error">{html.error.message}</Notice>
              ) : (
                <Spinner />
              )
            ) : (
              <pre className="selectable whitespace-pre-wrap break-words rounded-md border border-line bg-white px-6 py-5 font-sans text-[14px] leading-relaxed text-[#1d1c1a]">
                {m.bodyText}
              </pre>
            )}
          </div>

          <DraftPanel key={id} ref={replyRef} messageId={id} startSignal={startDraft} />
        </div>
      </div>

      {m.handled && (
        <div className="flex items-center gap-2 border-t border-line bg-sunken px-5 py-2 text-xs text-ink-2">
          <Undo2 size={13} /> Marked done in this app. The message is unchanged on the mail server.
        </div>
      )}

      {/* Where a link really goes, like a browser's status bar. */}
      {hover && (
        <div className="pointer-events-none absolute bottom-2 left-3 flex max-w-[70%] items-center gap-1.5 truncate rounded-md border border-line bg-panel px-2 py-1 text-[11px] text-ink-2 shadow-pop">
          <Link2 size={11} className="shrink-0" />
          <span className="truncate">{hover}</span>
        </div>
      )}
    </div>
  );
}

/** Shows which customer a sender belongs to, or offers to add them. */
function SenderCustomer({ from }: { from: { name: string; addr: string } }) {
  const nav = useNav();
  const c = useQuery({ queryKey: ["sender", from.addr], queryFn: () => unwrap(api.customerForEmail(from.addr)) });
  if (!c.isSuccess) return null;
  if (!c.data)
    return (
      <button
        onClick={() => newCustomerFrom(nav.go, from)}
        className="mt-1.5 inline-flex items-center gap-1.5 rounded-md border border-dashed border-line px-2 py-0.5 text-[11px] text-muted hover:border-accent hover:text-accent"
      >
        <UserPlus size={11} /> Not a known customer. Add them
      </button>
    );
  const k = c.data;
  return (
    <button
      onClick={() => nav.go("customers", k.id)}
      className="mt-1.5 inline-flex items-center gap-2 rounded-md border border-line bg-sunken px-2 py-0.5 text-[11px] hover:border-accent"
    >
      <Building2 size={11} className="text-accent" />
      <span className="font-medium">{k.company || k.name}</span>
      {k.tierName && (
        <span className="inline-flex items-center gap-1 text-accent">
          <Tag size={10} /> {k.tierName}
        </span>
      )}
      <span className="text-muted">{k.paymentTermsDays} day terms</span>
    </button>
  );
}
