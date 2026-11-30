import { useEffect, useMemo, useRef, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Archive, ArchiveRestore, Building2, ImageOff, Inbox as InboxIcon, Paperclip, RefreshCw, Reply, Sparkles, Tag, Undo2, UserPlus } from "lucide-react";
import { api, unwrap, type Category, type MailView, type MessageSummary } from "../api";
import { DraftPanel } from "../components/DraftPanel";
import { MailFrame } from "../components/MailFrame";
import { Avatar, Button, CategoryTag, cx, Empty, Kbd, Notice, PriorityTag, Spinner, TopBar } from "../components/ui";
import { CATEGORY, fullDate, senderName, shortDate } from "../lib/format";
import { useNav } from "../lib/nav";
import { newCustomerFrom } from "./Customers";

const TITLES: Record<MailView, string> = { inbox: "Inbox", needsReply: "Needs reply", done: "Done" };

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
  const list = useQuery({
    queryKey: ["messages", view, category],
    queryFn: () => unwrap(api.listMessages({ view, category, search: null, limit: 300, offset: 0 })),
  });
  const accounts = useQuery({ queryKey: ["accounts"], queryFn: () => unwrap(api.listAccounts()) });
  const sync = useMutation({ mutationFn: () => unwrap(api.syncNow()) });
  const nav = useNav();

  const rows = list.data ?? [];
  const index = rows.findIndex((m) => m.id === selectedId);

  // Pick the first message when nothing is selected.
  useEffect(() => {
    if (!selectedId && rows.length) onSelect(rows[0].id);
  }, [selectedId, rows, onSelect]);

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
      if (t.tagName === "INPUT" || t.tagName === "TEXTAREA" || e.metaKey || e.ctrlKey || e.altKey) return;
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

  return (
    <>
      <TopBar title={TITLES[view]} sub={list.data ? `${rows.length}` : undefined}>
        <select
          aria-label="Filter by category"
          value={category ?? ""}
          onChange={(e) => setCategory((e.target.value || null) as Category | null)}
          className="h-7 rounded-md border border-line bg-panel px-2 text-xs text-ink-2 outline-none"
        >
          <option value="">All categories</option>
          {categories.map((c) => (
            <option key={c} value={c}>
              {CATEGORY[c].label}
            </option>
          ))}
        </select>
        <Button variant="ghost" size="sm" onClick={() => sync.mutate()} disabled={sync.isPending} title="Check for new mail">
          <RefreshCw size={13} className={sync.isPending ? "animate-spin" : ""} />
          Sync
        </Button>
      </TopBar>

      <div className="flex min-h-0 flex-1">
        <div className="flex w-[380px] shrink-0 flex-col border-r border-line">
          {list.isError && (
            <div className="p-4">
              <Notice kind="error">Could not load mail: {list.error.message}</Notice>
            </div>
          )}
          <ul className="min-h-0 flex-1 overflow-y-auto" role="listbox" aria-label={TITLES[view]}>
            {rows.map((m) => (
              <Row key={m.id} m={m} active={m.id === selectedId} onClick={() => onSelect(m.id)} />
            ))}
          </ul>
          {list.data && rows.length === 0 && (
            <Empty icon={<InboxIcon size={22} />} title={noAccount ? "No mail account yet" : view === "needsReply" ? "All caught up" : "Nothing here"}>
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
          <div className="flex items-center gap-3 border-t border-line px-4 py-2 text-[11px] text-muted">
            <span className="flex items-center gap-1">
              <Kbd>J</Kbd>
              <Kbd>K</Kbd> move
            </span>
            <span className="flex items-center gap-1">
              <Kbd>E</Kbd> {view === "done" ? "back to inbox" : "done"}
            </span>
          </div>
        </div>
        <div className="flex min-w-0 flex-1 flex-col">
          {selectedId ? (
            <Reader id={selectedId} onToggleDone={(m) => toggleDone(m)} />
          ) : (
            list.data && rows.length > 0 && <Empty title="Pick a message" />
          )}
        </div>
      </div>
    </>
  );
}

function Row({ m, active, onClick }: { m: MessageSummary; active: boolean; onClick: () => void }) {
  const ref = useRef<HTMLLIElement>(null);
  useEffect(() => {
    if (active) ref.current?.scrollIntoView({ block: "nearest" });
  }, [active]);
  const t = m.triage;
  return (
    <li
      ref={ref}
      role="option"
      aria-selected={active}
      onClick={onClick}
      className={cx(
        "relative cursor-default border-b border-line-soft px-4 py-2.5",
        active ? "bg-accent-soft" : "hover:bg-hover/60",
      )}
    >
      {!m.seen && <span className="absolute left-1.5 top-[15px] h-1.5 w-1.5 rounded-full bg-accent" aria-label="Unread" />}
      <div className="flex items-baseline gap-2">
        <span className={cx("min-w-0 flex-1 truncate", m.seen ? "text-ink-2" : "font-semibold text-ink")}>{senderName(m.from)}</span>
        {m.hasAttachments && <Paperclip size={12} className="shrink-0 text-muted" />}
        <span className="shrink-0 text-[11px] tabular-nums text-muted">{shortDate(m.date)}</span>
      </div>
      <div className={cx("truncate", m.seen ? "text-ink-2" : "font-medium text-ink")}>{m.subject}</div>
      <div className="mt-0.5 truncate text-xs text-muted">{t?.summary ?? m.snippet}</div>
      {t && (
        <div className="mt-1.5 flex items-center gap-2">
          <span className="inline-flex items-center gap-1.5 text-[11px] text-ink-2">
            <span className={cx("h-1.5 w-1.5 rounded-full", CATEGORY[t.category].dot)} />
            {CATEGORY[t.category].label}
          </span>
          <PriorityTag priority={t.priority} />
          {t.needsReply && !m.answered && <span className="text-[11px] text-accent">Reply</span>}
          {m.answered && <span className="text-[11px] text-ok">Replied</span>}
        </div>
      )}
    </li>
  );
}

function Reader({ id, onToggleDone }: { id: string; onToggleDone: (m: MessageSummary) => void }) {
  const qc = useQueryClient();
  const msg = useQuery({ queryKey: ["message", id], queryFn: () => unwrap(api.getMessage(id)) });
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

  if (msg.isError) return <div className="p-6"><Notice kind="error">{msg.error.message}</Notice></div>;
  if (!msg.data) return <div className="p-6"><Spinner /></div>;
  const m = msg.data;
  const t = m.triage;

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex h-11 shrink-0 items-center gap-1.5 border-b border-line px-5">
        <Button variant="secondary" size="sm" onClick={() => onToggleDone(m)}>
          {m.handled ? <ArchiveRestore size={13} /> : <Archive size={13} />}
          {m.handled ? "Move to inbox" : "Mark done"}
        </Button>
        <Button variant="ghost" size="sm" onClick={() => resort.mutate()} disabled={resort.isPending}>
          <Sparkles size={13} />
          {resort.isPending ? "Sorting…" : "Sort again"}
        </Button>
        {resort.isError && <Notice kind="error">{resort.error.message}</Notice>}
        <Button variant="secondary" size="sm" className="ml-auto" onClick={reply} title="Draft a reply with AI. Nothing is sent until you approve it.">
          <Reply size={13} /> Reply
        </Button>
      </div>

      <div className="flex min-h-0 flex-1 flex-col overflow-y-auto">
        <div className="px-8 pb-4 pt-6">
          <h2 className="selectable text-[19px] font-semibold leading-snug tracking-tight">{m.subject}</h2>
          <div className="mt-4 flex items-center gap-3">
            <Avatar name={senderName(m.from)} size={34} />
            <div className="min-w-0 flex-1">
              <div className="selectable truncate">
                <span className="font-medium">{senderName(m.from)}</span>
                {m.from.name && <span className="text-muted"> &lt;{m.from.addr}&gt;</span>}
              </div>
              <div className="selectable truncate text-xs text-muted">
                To {m.to.map((a) => a.addr).join(", ") || "me"}
                {m.cc.length > 0 && <> · Cc {m.cc.map((a) => a.addr).join(", ")}</>}
              </div>
            </div>
            <div className="shrink-0 text-xs text-muted">{fullDate(m.date)}</div>
          </div>
          <SenderCustomer from={m.from} />

          {t ? (
            <div className="mt-5 rounded-lg border border-line bg-sunken px-4 py-3">
              <div className="mb-1.5 flex items-center gap-2 text-[11px] font-medium text-muted">
                <Sparkles size={12} className="text-accent" />
                AI summary
                <span className="ml-auto flex items-center gap-2">
                  <CategoryTag category={t.category} />
                  <PriorityTag priority={t.priority} />
                </span>
              </div>
              <p className="selectable leading-relaxed">{t.summary}</p>
              <p className="mt-1.5 text-[11px] text-muted">
                {m.answered ? "Already replied." : t.needsReply ? "Needs a reply." : "No reply needed."} Sorted by {t.model}. This is a suggestion; check the mail itself.
              </p>
            </div>
          ) : (
            <div className="mt-5 rounded-lg border border-dashed border-line px-4 py-3 text-xs text-muted">
              Not sorted yet. It is sorted once an AI provider is set up in Settings.
            </div>
          )}

          {m.attachments.length > 0 && (
            <div className="mt-4 flex flex-wrap gap-2">
              {m.attachments.map((a, i) => (
                <span key={i} className="inline-flex items-center gap-1.5 rounded-md border border-line px-2 py-1 text-xs text-ink-2">
                  <Paperclip size={12} />
                  {a.name}
                  <span className="text-muted">{Math.max(1, Math.round(a.size / 1024))} KB</span>
                </span>
              ))}
            </div>
          )}
        </div>

        <div className="flex min-h-[300px] flex-1 flex-col border-t border-line-soft px-8 py-5">
          {m.bodyHtml ? (
            <>
              <MailFrame html={m.bodyHtml} />
              <p className="mt-2 flex items-center gap-1.5 text-[11px] text-muted">
                <ImageOff size={12} /> Remote images, scripts and links in mail are turned off to protect your privacy.
              </p>
            </>
          ) : (
            <pre className="selectable whitespace-pre-wrap break-words font-sans text-[14px] leading-relaxed">{m.bodyText}</pre>
          )}
        </div>
        <DraftPanel key={id} ref={replyRef} messageId={id} startSignal={startDraft} />
      </div>
      {m.handled && (
        <div className="flex items-center gap-2 border-t border-line bg-sunken px-5 py-2 text-xs text-ink-2">
          <Undo2 size={13} /> Marked done in this app. The message is unchanged on the mail server.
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
        className="mt-3 inline-flex items-center gap-1.5 rounded-md border border-dashed border-line px-2 py-1 text-xs text-muted hover:border-accent hover:text-accent"
      >
        <UserPlus size={12} /> Not a known customer. Add them
      </button>
    );
  const k = c.data;
  return (
    <button
      onClick={() => nav.go("customers", k.id)}
      className="mt-3 inline-flex items-center gap-2 rounded-md border border-line bg-sunken px-2 py-1 text-xs hover:border-accent"
    >
      <Building2 size={12} className="text-accent" />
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
