import { useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Check, ExternalLink, FileText, HelpCircle, X } from "lucide-react";
import { api, unwrap, type Lookup, type Question } from "../api";
import { ago, money, qty } from "../lib/format";
import { Badge, Button, cx, inputClass, Notice } from "./ui";

/** Refreshes everything a question or draft change can touch. */
export function useReviewRefresh() {
  const qc = useQueryClient();
  return () => {
    for (const k of ["questions", "drafts", "draft", "reviewCounts"]) qc.invalidateQueries({ queryKey: [k] });
  };
}

/** File passages that may hold the answer. Clicking opens the file. */
export function FileHints({ hints }: { hints: Lookup["files"] }) {
  const openDoc = useMutation({ mutationFn: (id: string) => unwrap(api.openDocument(id)) });
  if (hints.length === 0) return null;
  return (
    <div className="mt-2 flex flex-col gap-1">
      <span className="text-[11px] text-muted">Found in your files. Check it before you use it:</span>
      {hints.map((h, i) => (
        <button
          key={i}
          onClick={() => openDoc.mutate(h.documentId)}
          className="group rounded-md border border-line-soft bg-panel px-2.5 py-1.5 text-left hover:border-accent"
          title={`Open ${h.name}`}
        >
          <div className="flex items-center gap-1.5 text-xs font-medium">
            <FileText size={12} className="text-muted" />
            <span className="truncate">{h.name}</span>
            <ExternalLink size={11} className="ml-auto shrink-0 text-muted opacity-0 group-hover:opacity-100" />
          </div>
          <p className="selectable mt-0.5 line-clamp-2 text-xs leading-relaxed text-ink-2">{h.snippet}</p>
        </button>
      ))}
      {openDoc.isError && <Notice kind="error">{openDoc.error.message}</Notice>}
    </div>
  );
}

/** One question from the app, with a box to answer it. */
export function QuestionCard({ q, compact }: { q: Question; compact?: boolean }) {
  const refresh = useReviewRefresh();
  const [text, setText] = useState(q.answer ?? "");
  const [editing, setEditing] = useState(q.status === "open");
  const answer = useMutation({
    mutationFn: () => unwrap(api.answerQuestion(q.id, text)),
    onSuccess: () => {
      setEditing(false);
      refresh();
    },
  });
  const dismiss = useMutation({ mutationFn: () => unwrap(api.dismissQuestion(q.id)), onSuccess: refresh });

  return (
    <div className={cx("rounded-lg border px-3 py-2.5", q.status === "open" ? "border-warn/40 bg-warn/5" : "border-line-soft bg-sunken")}>
      <div className="flex items-start gap-2">
        <HelpCircle size={14} className={cx("mt-0.5 shrink-0", q.status === "open" ? "text-warn" : "text-muted")} />
        <div className="min-w-0 flex-1">
          <p className="selectable font-medium leading-snug">{q.question}</p>
          {!compact && <p className="mt-0.5 text-[11px] text-muted">Asked {ago(q.createdAt)}</p>}
        </div>
        {q.status === "answered" && <Badge tone="ok">Answered</Badge>}
        {q.status === "dismissed" && <Badge>Skipped</Badge>}
      </div>
      {q.status !== "dismissed" && <FileHints hints={q.hints} />}
      {editing ? (
        <form
          className="mt-2 flex items-center gap-1.5"
          onSubmit={(e) => {
            e.preventDefault();
            if (text.trim()) answer.mutate();
          }}
        >
          <input
            value={text}
            onChange={(e) => setText(e.target.value)}
            placeholder={q.kind === "price" ? "Such as S$145 each, or S$130 each for 10 or more" : "Your answer"}
            aria-label={`Answer: ${q.question}`}
            className={cx(inputClass, "min-w-0 flex-1")}
          />
          <Button size="sm" type="submit" disabled={!text.trim() || answer.isPending}>
            <Check size={13} /> Save
          </Button>
          {q.status === "open" && (
            <Button variant="ghost" size="sm" onClick={() => dismiss.mutate()} title="Skip this question">
              <X size={13} />
            </Button>
          )}
        </form>
      ) : (
        q.answer && (
          <div className="mt-1.5 flex items-center gap-2 pl-[22px]">
            <p className="selectable min-w-0 flex-1 text-ink-2">{q.answer}</p>
            <Button variant="ghost" size="sm" onClick={() => setEditing(true)}>
              Change
            </Button>
          </div>
        )
      )}
      {answer.isError && <Notice kind="error">{answer.error.message}</Notice>}
      {q.status === "open" && (
        <p className="mt-1.5 text-[11px] text-muted">The app remembers your answer and uses it in later replies on the same thing.</p>
      )}
    </div>
  );
}

/** One line saying what a lookup found. */
export function LookupLine({ l }: { l: Lookup }) {
  if (l.product) {
    const p = l.product;
    return (
      <div className="flex flex-wrap items-baseline gap-x-2 gap-y-0.5">
        <span className="font-mono text-xs text-ink-2">{p.sku}</span>
        <span className="min-w-0 truncate">{p.name}</span>
        <span className="tabular-nums">
          {qty(p.qty)} × {money(p.unitPriceCents)} = <span className="font-medium">{money(p.lineTotalCents)}</span>
        </span>
        <Badge tone="ok">Price list</Badge>
        <span className="w-full text-[11px] text-muted">
          {p.explanation}. {p.available > 0 ? `${qty(p.available)} ${p.unit} in stock.` : "Out of stock."}
          {p.leadTimeDays > 0 && ` Lead time ${p.leadTimeDays} days.`}
        </span>
      </div>
    );
  }
  if (l.answer) {
    return (
      <div className="flex flex-wrap items-baseline gap-x-2">
        <span className="font-medium">{l.item}</span>
        <span className="selectable text-ink-2">{l.answer.answer}</span>
        <Badge tone="accent">Your answer</Badge>
      </div>
    );
  }
  return (
    <div className="flex flex-wrap items-baseline gap-x-2">
      <span className="font-medium">{l.item}</span>
      <Badge tone="warn">Not found</Badge>
    </div>
  );
}
