import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ArrowRight, CheckCircle2, RefreshCw, Sparkles } from "lucide-react";
import { api, unwrap, type DigestItem } from "../api";
import { Avatar, Button, CategoryTag, cx, Empty, Notice, Spinner, TopBar } from "../components/ui";
import { ago, greeting, senderName } from "../lib/format";
import { useNav } from "../lib/nav";

const GROUPS: { priority: number; title: string }[] = [
  { priority: 1, title: "Urgent" },
  { priority: 2, title: "Normal" },
  { priority: 3, title: "Low" },
];

export function TodayPage() {
  const qc = useQueryClient();
  const nav = useNav();
  const digest = useQuery({ queryKey: ["digest"], queryFn: () => unwrap(api.getDigest()) });
  const counts = useQuery({ queryKey: ["counts"], queryFn: () => unwrap(api.mailCounts()) });
  const settings = useQuery({ queryKey: ["settings"], queryFn: () => unwrap(api.getSettings()) });
  const rebuild = useMutation({
    mutationFn: () => unwrap(api.rebuildDigest()),
    onSuccess: (d) => qc.setQueryData(["digest"], d),
  });

  const d = digest.data;
  const now = new Date();
  const aiOff = settings.data?.ai.provider === "none";

  return (
    <>
      <TopBar title="Today">
        <Button variant="ghost" size="sm" onClick={() => rebuild.mutate()} disabled={rebuild.isPending}>
          <RefreshCw size={13} className={rebuild.isPending ? "animate-spin" : ""} />
          Refresh digest
        </Button>
      </TopBar>
      <div className="flex-1 overflow-y-auto">
        <div className="mx-auto max-w-[760px] px-8 py-10">
          <div className="text-xs font-medium text-muted">
            {now.toLocaleDateString(undefined, { weekday: "long", day: "numeric", month: "long" })}
          </div>
          <h1 className="mt-1 text-[26px] font-semibold tracking-tight">{greeting(now)}</h1>

          <div className="mt-6 grid grid-cols-3 gap-3">
            <Stat label="Need a reply" value={counts.data?.needsReply} accent onClick={() => nav.go("needsReply")} />
            <Stat label="Unread" value={counts.data?.unread} onClick={() => nav.go("inbox")} />
            <Stat label="Waiting to be sorted" value={counts.data?.untriaged} />
          </div>

          <div className="mt-6 rounded-xl border border-line bg-sunken px-5 py-4">
            <div className="mb-2 flex items-center gap-2 text-[11px] font-medium text-muted">
              <Sparkles size={12} className="text-accent" />
              Briefing
              {d && <span className="ml-auto">Updated {ago(d.createdAt)}</span>}
            </div>
            {digest.isLoading ? (
              <Spinner />
            ) : d ? (
              <p className="selectable text-[14px] leading-relaxed">{d.overview}</p>
            ) : (
              <p className="text-ink-2">No digest yet. It is built every morning, or press Refresh digest.</p>
            )}
            {aiOff && (
              <p className="mt-2 text-xs text-muted">
                AI is off, so mail is not sorted and this briefing is plain.{" "}
                <button className="text-accent underline" onClick={() => nav.go("settings")}>
                  Set up AI
                </button>
              </p>
            )}
            {rebuild.isError && <Notice kind="error">{rebuild.error.message}</Notice>}
          </div>

          {d && d.items.length === 0 && (
            <Empty icon={<CheckCircle2 size={24} />} title="You're all caught up">
              Nothing from the last two weeks is waiting on a reply.
            </Empty>
          )}

          {d &&
            GROUPS.map((g) => {
              const items = d.items.filter((i) => i.priority === g.priority);
              if (items.length === 0) return null;
              return (
                <section key={g.priority} className="mt-8">
                  <h2 className="mb-2 flex items-center gap-2 text-xs font-semibold text-ink-2">
                    <span className={cx("h-2 w-2 rounded-full", g.priority === 1 ? "bg-danger" : g.priority === 2 ? "bg-accent" : "bg-line")} />
                    {g.title}
                    <span className="font-normal text-muted">{items.length}</span>
                  </h2>
                  <ul className="overflow-hidden rounded-xl border border-line bg-panel">
                    {items.map((i) => (
                      <Item key={i.messageId} item={i} onOpen={() => nav.go("inbox", i.messageId)} />
                    ))}
                  </ul>
                </section>
              );
            })}
        </div>
      </div>
    </>
  );
}

function Stat({ label, value, accent, onClick }: { label: string; value?: number; accent?: boolean; onClick?: () => void }) {
  return (
    <button
      onClick={onClick}
      disabled={!onClick}
      className="rounded-xl border border-line bg-panel px-4 py-3 text-left enabled:hover:bg-hover/50"
    >
      <div className={cx("text-[22px] font-semibold tabular-nums tracking-tight", accent && "text-accent")}>{value ?? "–"}</div>
      <div className="text-xs text-muted">{label}</div>
    </button>
  );
}

function Item({ item, onOpen }: { item: DigestItem; onOpen: () => void }) {
  return (
    <li className="group flex cursor-default items-center gap-3 border-b border-line-soft px-4 py-3 last:border-b-0 hover:bg-hover/50" onClick={onOpen}>
      <Avatar name={senderName(item.from)} />
      <div className="min-w-0 flex-1">
        <div className="flex items-baseline gap-2">
          <span className="truncate font-medium">{senderName(item.from)}</span>
          <span className="truncate text-ink-2">{item.subject}</span>
        </div>
        <div className="mt-0.5 truncate text-xs text-muted">{item.summary}</div>
      </div>
      <CategoryTag category={item.category} />
      <span className={cx("w-16 shrink-0 text-right text-[11px] tabular-nums", item.ageDays >= 3 ? "font-medium text-warn" : "text-muted")}>
        {item.ageDays === 0 ? "Today" : item.ageDays === 1 ? "1 day" : `${item.ageDays} days`}
      </span>
      <ArrowRight size={14} className="shrink-0 text-muted opacity-0 group-hover:opacity-100" />
    </li>
  );
}
