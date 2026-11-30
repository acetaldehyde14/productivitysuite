import { forwardRef, useEffect, useMemo, useState } from "react";
import { useMutation, useQuery } from "@tanstack/react-query";
import { Check, Copy, PenLine, RotateCcw, Send, Sparkles, Trash2, Undo2 } from "lucide-react";
import { api, ApiError, unwrap, type Address, type ReplyDraft } from "../api";
import { ago } from "../lib/format";
import { useNav } from "../lib/nav";
import { LookupLine, QuestionCard, useReviewRefresh } from "./Questions";
import { Badge, Button, ConfirmButton, cx, inputClass, Notice, Spinner } from "./ui";

/** "Tan <tan@x.sg>, ops@x.sg" to addresses. */
function parseAddresses(s: string): Address[] {
  return s
    .split(/[,;]/)
    .map((p) => p.trim())
    .filter(Boolean)
    .map((p) => {
      const m = /^(.*?)\s*<([^>]+)>$/.exec(p);
      return m ? { name: m[1].replace(/^"|"$/g, "").trim(), addr: m[2].trim() } : { name: "", addr: p };
    });
}

function showAddresses(list: Address[]): string {
  return list.map((a) => (a.name ? `${a.name} <${a.addr}>` : a.addr)).join(", ");
}

const hasGaps = (body: string) => /\[\[[^\]]*\]\]/.test(body);

const STATUS: Record<ReplyDraft["status"], { label: string; tone: "neutral" | "accent" | "ok" | "warn" | "danger" }> = {
  draft: { label: "Draft", tone: "neutral" },
  approved: { label: "Approved", tone: "accent" },
  sending: { label: "Sending", tone: "warn" },
  sent: { label: "Sent", tone: "ok" },
  discarded: { label: "Thrown away", tone: "neutral" },
};

/**
 * The AI reply for one message: draft it, edit it, approve it, send it.
 * Nothing is sent until the user approves this exact text and clicks Send.
 */
export const DraftPanel = forwardRef<HTMLDivElement, { messageId: string; startSignal: number }>(function DraftPanel({ messageId, startSignal }, ref) {
  const refresh = useReviewRefresh();
  const nav = useNav();
  const draft = useQuery({ queryKey: ["draft", messageId], queryFn: () => unwrap(api.getDraft(messageId)) });
  const [notes, setNotes] = useState("");
  const make = useMutation({
    mutationFn: () => unwrap(api.draftReply(messageId, notes.trim() || null)),
    onSuccess: refresh,
  });

  // The Reply button at the top starts a draft when there is none.
  useEffect(() => {
    if (startSignal > 0 && draft.isSuccess && !draft.data && !make.isPending) make.mutate();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [startSignal]);

  const d = draft.data;
  const noAi = make.error instanceof ApiError && make.error.kind === "noAi";

  return (
    <div ref={ref} className="border-t border-line bg-sunken/60 px-8 py-5">
      <div className="mb-3 flex items-center gap-2">
        <Sparkles size={14} className="text-accent" />
        <h3 className="text-[13px] font-semibold">Reply</h3>
        {d && <Badge tone={STATUS[d.status].tone}>{STATUS[d.status].label}</Badge>}
        {d?.model && <span className="text-[11px] text-muted">Drafted by {d.model} {ago(d.createdAt)}</span>}
      </div>

      {draft.isLoading && <Spinner />}

      {(!d || make.isPending) && draft.isSuccess && (
        <div className="flex flex-col gap-2">
          <textarea
            value={notes}
            onChange={(e) => setNotes(e.target.value)}
            rows={2}
            placeholder="Optional: tell the AI what to say, such as “offer 5% off for 50 or more” or “say we are out of stock until March”"
            className={cx(inputClass, "h-auto resize-y py-1.5")}
          />
          <div className="flex items-center gap-2">
            <Button onClick={() => make.mutate()} disabled={make.isPending}>
              {make.isPending ? <Spinner /> : <PenLine size={14} />}
              {make.isPending ? "Checking prices and drafting…" : d ? "Draft again" : "Draft a reply"}
            </Button>
            <span className="text-xs text-muted">The AI looks up prices in your product list and files. It never sends anything.</span>
          </div>
          {make.isError &&
            (noAi ? (
              <Notice kind="error">
                Pick an AI provider in{" "}
                <button className="underline" onClick={() => nav.go("settings")}>
                  Settings
                </button>{" "}
                first.
              </Notice>
            ) : (
              <Notice kind="error">{make.error.message}</Notice>
            ))}
        </div>
      )}

      {d && !make.isPending && <DraftEditor key={d.id + d.updatedAt} d={d} notes={notes} setNotes={setNotes} onRedraft={() => make.mutate()} />}
    </div>
  );
});

function DraftEditor({ d, notes, setNotes, onRedraft }: { d: ReplyDraft; notes: string; setNotes: (s: string) => void; onRedraft: () => void }) {
  const refresh = useReviewRefresh();
  const [to, setTo] = useState(showAddresses(d.to));
  const [cc, setCc] = useState(showAddresses(d.cc));
  const [subject, setSubject] = useState(d.subject);
  const [body, setBody] = useState(d.body);
  const [copied, setCopied] = useState(false);
  const [redrafting, setRedrafting] = useState(false);

  const content = useMemo(() => ({ to: parseAddresses(to), cc: parseAddresses(cc), subject, body }), [to, cc, subject, body]);
  const dirty = to !== showAddresses(d.to) || cc !== showAddresses(d.cc) || subject !== d.subject || body !== d.body;
  const locked = d.status === "sent" || d.status === "sending";
  const gaps = hasGaps(body);

  const save = useMutation({ mutationFn: () => unwrap(api.saveDraft(d.id, content)), onSuccess: refresh });
  const approve = useMutation({
    mutationFn: async () => {
      if (dirty) await unwrap(api.saveDraft(d.id, content));
      return unwrap(api.approveDraft(d.id));
    },
    onSuccess: refresh,
  });
  const send = useMutation({ mutationFn: () => unwrap(api.sendDraft(d.id)), onSettled: refresh });
  const reopen = useMutation({ mutationFn: () => unwrap(api.reopenDraft(d.id)), onSuccess: refresh });
  const discard = useMutation({ mutationFn: () => unwrap(api.discardDraft(d.id)), onSuccess: refresh });

  const questionIds = d.lookups.map((l) => l.questionId).filter((x): x is string => !!x);
  const questions = useQuery({
    queryKey: ["questions", "byIds", questionIds],
    queryFn: () => unwrap(api.questionsByIds(questionIds)),
    enabled: questionIds.length > 0,
  });
  const newlyAnswered = (questions.data ?? []).some((q) => q.status === "answered" && (q.answeredAt ?? 0) > d.createdAt);
  const error = save.error ?? approve.error ?? send.error ?? reopen.error ?? discard.error;

  return (
    <div className="flex flex-col gap-3">
      {d.lookups.length > 0 && (
        <div className="rounded-lg border border-line bg-panel px-4 py-3">
          <h4 className="mb-2 text-[11px] font-semibold uppercase tracking-wide text-muted">What I checked</h4>
          <div className="flex flex-col gap-2">
            {d.lookups.map((l, i) => (
              <LookupLine key={i} l={l} />
            ))}
          </div>
          {(questions.data ?? []).length > 0 && (
            <div className="mt-3 flex flex-col gap-2">
              {questions.data!.map((q) => (
                <QuestionCard key={q.id} q={q} compact />
              ))}
            </div>
          )}
          {newlyAnswered && !locked && (
            <div className="mt-3 flex items-center gap-2 rounded-md bg-accent-soft px-3 py-2 text-xs text-accent">
              You answered a question since this draft was written.
              <Button size="sm" className="ml-auto" onClick={onRedraft}>
                <RotateCcw size={12} /> Draft again with your answers
              </Button>
            </div>
          )}
        </div>
      )}

      <div className="rounded-lg border border-line bg-panel">
        <AddrRow label="To" value={to} onChange={setTo} disabled={locked} />
        <AddrRow label="Cc" value={cc} onChange={setCc} disabled={locked} />
        <AddrRow label="Subject" value={subject} onChange={setSubject} disabled={locked} />
        <textarea
          value={body}
          onChange={(e) => setBody(e.target.value)}
          disabled={locked}
          rows={Math.min(24, Math.max(8, body.split("\n").length + 1))}
          aria-label="Reply text"
          className="selectable block w-full resize-y rounded-b-lg bg-transparent px-4 py-3 font-sans text-[14px] leading-relaxed text-ink outline-none disabled:opacity-80"
        />
      </div>

      {gaps && !locked && (
        <Notice kind="info">
          Fill in the parts marked [[ ]] before you approve. Type them in, or answer the questions above and draft again.
        </Notice>
      )}
      {d.status === "approved" && !dirty && <Notice kind="ok">Approved {d.approvedAt ? ago(d.approvedAt) : ""}. Click Send when you are ready. Any edit needs a new approval.</Notice>}
      {d.status === "sent" && <Notice kind="ok">Sent {d.sentAt ? ago(d.sentAt) : ""} from this app.</Notice>}
      {d.status === "sending" && !send.isPending && (
        <Notice kind="error">The app closed while this was sending. Check your sent mail. If it did not go out, put it back to draft.</Notice>
      )}
      {d.lastError && d.status === "approved" && <Notice kind="error">Last send failed: {d.lastError}</Notice>}
      {error && <Notice kind="error">{error.message}</Notice>}

      {!locked && (
        <div className="flex flex-wrap items-center gap-1.5">
          {d.status === "draft" && (
            <Button onClick={() => approve.mutate()} disabled={approve.isPending || gaps || !body.trim() || content.to.length === 0} title={gaps ? "Fill the marked gaps first" : undefined}>
              <Check size={14} /> Approve
            </Button>
          )}
          {d.status === "approved" && (
            <Button onClick={() => send.mutate()} disabled={send.isPending || dirty}>
              {send.isPending ? <Spinner /> : <Send size={14} />}
              {send.isPending ? "Sending…" : "Send"}
            </Button>
          )}
          {dirty && (
            <Button variant="secondary" onClick={() => save.mutate()} disabled={save.isPending}>
              Save changes
            </Button>
          )}
          {d.status === "approved" && !dirty && (
            <Button variant="ghost" onClick={() => reopen.mutate()}>
              <Undo2 size={13} /> Back to draft
            </Button>
          )}
          <Button
            variant="ghost"
            onClick={() => {
              navigator.clipboard?.writeText(body).then(() => {
                setCopied(true);
                setTimeout(() => setCopied(false), 1500);
              });
            }}
          >
            <Copy size={13} /> {copied ? "Copied" : "Copy text"}
          </Button>
          <Button variant="ghost" onClick={() => setRedrafting((v) => !v)}>
            <RotateCcw size={13} /> Draft again
          </Button>
          <span className="ml-auto">
            <ConfirmButton label={<><Trash2 size={13} /> Throw away</>} confirm="Throw away this draft?" onConfirm={() => discard.mutate()} />
          </span>
        </div>
      )}
      {d.status === "sending" && !send.isPending && (
        <div>
          <Button variant="secondary" onClick={() => reopen.mutate()}>
            <Undo2 size={13} /> It did not go out, back to draft
          </Button>
        </div>
      )}

      {redrafting && !locked && (
        <div className="flex flex-col gap-2 rounded-lg border border-line bg-panel p-3">
          <textarea
            value={notes}
            onChange={(e) => setNotes(e.target.value)}
            rows={2}
            autoFocus
            placeholder="What should change? Such as “shorter”, “more formal” or “offer delivery next Tuesday”"
            className={cx(inputClass, "h-auto resize-y py-1.5")}
          />
          <div>
            <Button size="sm" onClick={onRedraft}>
              <PenLine size={13} /> Draft again
            </Button>
            <span className="ml-2 text-xs text-muted">This replaces the draft above.</span>
          </div>
        </div>
      )}
    </div>
  );
}

function AddrRow({ label, value, onChange, disabled }: { label: string; value: string; onChange: (v: string) => void; disabled: boolean }) {
  return (
    <label className="flex h-9 items-center gap-3 border-b border-line-soft px-4">
      <span className="w-14 shrink-0 text-xs text-muted">{label}</span>
      <input value={value} onChange={(e) => onChange(e.target.value)} disabled={disabled} className="selectable min-w-0 flex-1 bg-transparent text-[13px] outline-none disabled:opacity-80" />
    </label>
  );
}
