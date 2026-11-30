import { useState } from "react";
import { useMutation, useQuery } from "@tanstack/react-query";
import { FileCheck2, HelpCircle, Search } from "lucide-react";
import { api, unwrap, type Lookup, type LookupKind } from "../api";
import { FileHints, LookupLine, QuestionCard, useReviewRefresh } from "../components/Questions";
import { Badge, Button, cx, Empty, inputClass, Notice, Segmented, selectClass, Spinner, TopBar } from "../components/ui";
import { ago } from "../lib/format";
import { useNav } from "../lib/nav";

/**
 * Everything waiting on the user: reply drafts to check, and questions the
 * app could not answer from the product list, earlier answers or files.
 * Also a box to look up a price or fact by hand.
 */
export function ReviewPage() {
  const nav = useNav();
  const drafts = useQuery({ queryKey: ["drafts"], queryFn: () => unwrap(api.listDrafts()) });
  const open = useQuery({ queryKey: ["questions", "open"], queryFn: () => unwrap(api.listQuestions("open")) });
  const [showAnswered, setShowAnswered] = useState(false);
  const answered = useQuery({
    queryKey: ["questions", "answered"],
    queryFn: () => unwrap(api.listQuestions("answered")),
    enabled: showAnswered,
  });

  return (
    <>
      <TopBar title="Review" sub={drafts.data && open.data ? `${drafts.data.length} ${drafts.data.length === 1 ? "draft" : "drafts"} · ${open.data.length} ${open.data.length === 1 ? "question" : "questions"}` : undefined} />
      <div className="flex min-h-0 flex-1">
        <div className="min-w-0 flex-1 overflow-y-auto">
          <div className="mx-auto w-full max-w-[760px] px-8 py-8">
            <Finder />

            <section className="mt-8">
              <h2 className="mb-2 flex items-center gap-1.5 text-[11px] font-semibold uppercase tracking-wide text-muted">
                <HelpCircle size={13} /> Questions for you
              </h2>
              {open.isLoading && <Spinner />}
              {open.data?.length === 0 && <p className="text-xs text-muted">No open questions. When the app cannot find a price or fact, it asks here.</p>}
              <div className="flex flex-col gap-2">
                {(open.data ?? []).map((q) => (
                  <QuestionCard key={q.id} q={q} />
                ))}
              </div>
              <button className="mt-3 text-xs text-accent hover:underline" onClick={() => setShowAnswered((v) => !v)}>
                {showAnswered ? "Hide your earlier answers" : "Show your earlier answers"}
              </button>
              {showAnswered && (
                <div className="mt-2 flex flex-col gap-2">
                  {answered.data?.length === 0 && <p className="text-xs text-muted">No answers yet.</p>}
                  {(answered.data ?? []).map((q) => (
                    <QuestionCard key={q.id} q={q} />
                  ))}
                </div>
              )}
            </section>
          </div>
        </div>

        <aside className="w-[360px] shrink-0 overflow-y-auto border-l border-line">
          <div className="border-b border-line-soft px-5 py-3">
            <h3 className="text-[11px] font-semibold uppercase tracking-wide text-muted">Reply drafts</h3>
            <p className="mt-1 text-xs text-muted">Drafts wait here until you approve and send them, or throw them away.</p>
          </div>
          {drafts.data?.length === 0 && (
            <Empty icon={<FileCheck2 size={22} />} title="No drafts waiting">
              Open a message and click Reply to have the AI draft one.
            </Empty>
          )}
          {(drafts.data ?? []).map((d) => {
            const open = d.lookups.filter((l) => !l.product && !l.answer).length;
            return (
              <button key={d.id} onClick={() => nav.go("inbox", d.messageId)} className="block w-full border-b border-line-soft px-5 py-3 text-left hover:bg-hover">
                <div className="flex items-center gap-2">
                  <span className="min-w-0 flex-1 truncate font-medium">{d.to[0]?.name || d.to[0]?.addr || "No recipient"}</span>
                  <span className="shrink-0 text-[11px] text-muted">{ago(d.updatedAt)}</span>
                </div>
                <div className="truncate text-ink-2">{d.subject}</div>
                <div className="mt-1 line-clamp-2 text-xs text-muted">{d.body}</div>
                <div className="mt-1.5 flex gap-1.5">
                  {d.status === "approved" ? <Badge tone="accent">Approved</Badge> : d.status === "sending" ? <Badge tone="warn">Check sending</Badge> : <Badge>Draft</Badge>}
                  {open > 0 && <Badge tone="warn">{open} to fill</Badge>}
                </div>
              </button>
            );
          })}
        </aside>
      </div>
    </>
  );
}

/** Looks up a price or fact by hand. Asks you when it finds nothing. */
function Finder() {
  const refresh = useReviewRefresh();
  const [kind, setKind] = useState<LookupKind>("price");
  const [item, setItem] = useState("");
  const [count, setCount] = useState("1");
  const [customer, setCustomer] = useState("");
  const customers = useQuery({ queryKey: ["customers", ""], queryFn: () => unwrap(api.listCustomers(null)) });
  const run = useMutation({
    mutationFn: () => unwrap(api.lookup(kind, item.trim(), Math.max(1, Math.floor(Number(count) || 1)), customer || null)),
    onSuccess: refresh,
  });
  const r: Lookup | undefined = run.data;
  const question = useQuery({
    queryKey: ["questions", "byIds", [r?.questionId]],
    queryFn: () => unwrap(api.questionsByIds([r!.questionId!])),
    enabled: !!r?.questionId,
  });

  return (
    <section>
      <div className="mb-3 flex items-center gap-3">
        <h2 className="text-[15px] font-semibold">Find a price or fact</h2>
        <Segmented
          value={kind}
          onChange={setKind}
          options={[
            { value: "price", label: "Price" },
            { value: "info", label: "Other fact" },
          ]}
        />
      </div>
      <form
        className="flex flex-wrap items-center gap-2"
        onSubmit={(e) => {
          e.preventDefault();
          if (item.trim()) run.mutate();
        }}
      >
        <div className="flex h-9 min-w-[260px] flex-1 items-center gap-2 rounded-lg border border-line bg-panel px-3 focus-within:border-accent">
          <Search size={14} className="text-muted" />
          <input
            autoFocus
            value={item}
            onChange={(e) => setItem(e.target.value)}
            placeholder={kind === "price" ? "Product, code or description, such as “PMP-200” or “M8 stainless bolts”" : "Such as “delivery to Tuas” or “warranty on pumps”"}
            aria-label="What to look up"
            className="flex-1 bg-transparent text-[13px] outline-none placeholder:text-muted"
          />
        </div>
        {kind === "price" && (
          <>
            <input value={count} onChange={(e) => setCount(e.target.value)} inputMode="numeric" aria-label="Quantity" className={cx(inputClass, "h-9 w-20")} />
            <select value={customer} onChange={(e) => setCustomer(e.target.value)} aria-label="Customer" className={cx(selectClass, "h-9 max-w-[180px]")}>
              <option value="">Any customer</option>
              {(customers.data ?? []).map((c) => (
                <option key={c.id} value={c.id}>
                  {c.company || c.name}
                </option>
              ))}
            </select>
          </>
        )}
        <Button type="submit" className="h-9" disabled={!item.trim() || run.isPending}>
          {run.isPending ? <Spinner /> : "Look up"}
        </Button>
      </form>
      <p className="mt-2 text-xs text-muted">
        Checks your product list and price rules first, then your earlier answers, then the folders and drives on the Files page. If nothing settles it, it asks you below.
      </p>
      {run.isError && <Notice kind="error">{run.error.message}</Notice>}

      {r && (
        <div className="mt-4 rounded-lg border border-line bg-panel px-4 py-3">
          <LookupLine l={r} />
          {r.answer && <p className="mt-1 text-[11px] text-muted">You told the app this {ago(r.answer.answeredAt)}.</p>}
          {!r.product && !r.answer && (
            <>
              {r.files.length === 0 && <p className="mt-1 text-xs text-ink-2">Nothing in your product list, earlier answers or indexed files.</p>}
              {question.data?.[0] ? (
                <div className="mt-2">
                  <QuestionCard q={question.data[0]} compact />
                </div>
              ) : (
                <FileHints hints={r.files} />
              )}
            </>
          )}
        </div>
      )}
    </section>
  );
}
