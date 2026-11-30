import { useEffect, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { open, save } from "@tauri-apps/plugin-dialog";
import { Copy, Download, FileText, History, ImagePlus, Sparkles, Star, Trash2, Undo2, Upload, Wand2 } from "lucide-react";
import { api, unwrap, type DocData, type DocProposal, type DocSummary, type Totals } from "../api";
import { Button, ConfirmButton, cx, Empty, Notice, Spinner } from "../components/ui";
import { ago } from "../lib/format";

const SYMBOL: Record<string, string> = { EUR: "€", SGD: "S$", USD: "US$", GBP: "£", JPY: "¥", CNY: "CN¥", MYR: "RM" };

/** Formats an amount the backend already computed. */
function money(minor: number, currency: string): string {
  const whole = Math.trunc(Math.abs(minor) / 100).toLocaleString("en-US");
  const cents = String(Math.abs(minor) % 100).padStart(2, "0");
  return `${minor < 0 ? "-" : ""}${SYMBOL[currency] ?? currency} ${whole}.${cents}`;
}

const EXAMPLES = [
  "Change our address to #03-27",
  "Make it for 5 pieces",
  "Change payment to 60 days NET",
  "Add 9% GST",
  "Turn this into an invoice dated today",
];

export function InvoicesPage() {
  const qc = useQueryClient();
  const list = useQuery({ queryKey: ["docs"], queryFn: () => unwrap(api.listDocs()) });
  const [selected, setSelected] = useState<string | null>(null);
  const [importNote, setImportNote] = useState<{ warnings: string[]; foundLogo: boolean } | null>(null);

  const docs = list.data ?? [];
  useEffect(() => {
    if (!selected && docs.length) setSelected(docs[0].id);
    if (selected && list.data && !docs.some((d) => d.id === selected)) setSelected(docs[0]?.id ?? null);
  }, [docs, selected, list.data]);

  const upload = useMutation({
    mutationFn: async () => {
      const path = await open({
        multiple: false,
        directory: false,
        filters: [{ name: "Quotes and invoices", extensions: ["pdf", "docx", "txt"] }],
      });
      if (!path) return null;
      return unwrap(api.importDoc(path as string));
    },
    onSuccess: (r) => {
      if (!r) return;
      qc.invalidateQueries({ queryKey: ["docs"] });
      setSelected(r.id);
      setImportNote({ warnings: r.warnings, foundLogo: r.foundLogo });
    },
  });

  const groups: { title: string; items: DocSummary[] }[] = [
    { title: "Samples", items: docs.filter((d) => d.isSample) },
    { title: "Quotes", items: docs.filter((d) => !d.isSample && d.kind === "quote") },
    { title: "Invoices", items: docs.filter((d) => !d.isSample && d.kind === "invoice") },
  ];

  return (
    <div className="flex min-h-0 flex-1">
      <div className="flex w-72 shrink-0 flex-col border-r border-line bg-panel">
        <div className="flex h-12 shrink-0 items-center gap-2 border-b border-line px-4">
          <h1 className="text-[15px] font-semibold">Invoices</h1>
          <Button size="sm" className="ml-auto" onClick={() => upload.mutate()} disabled={upload.isPending} title="Read a quote or invoice from a PDF or Word file">
            {upload.isPending ? <Spinner /> : <Upload size={13} />}
            {upload.isPending ? "Reading…" : "Upload"}
          </Button>
        </div>
        {upload.isError && (
          <div className="p-3">
            <Notice kind="error">{upload.error.message}</Notice>
          </div>
        )}
        <div className="min-h-0 flex-1 overflow-y-auto py-1">
          {groups.map(
            (g) =>
              g.items.length > 0 && (
                <div key={g.title} className="mb-2">
                  <div className="px-4 pb-1 pt-2 text-[11px] font-semibold uppercase tracking-wide text-muted">{g.title}</div>
                  {g.items.map((d) => (
                    <button
                      key={d.id}
                      onClick={() => {
                        setSelected(d.id);
                        setImportNote(null);
                      }}
                      className={cx(
                        "flex w-full items-start gap-2.5 px-4 py-2 text-left",
                        d.id === selected ? "bg-accent-soft" : "hover:bg-hover/60",
                      )}
                    >
                      {d.isSample ? <Star size={14} className="mt-0.5 shrink-0 fill-amber-400 text-amber-500" /> : <FileText size={14} className="mt-0.5 shrink-0 text-muted" />}
                      <span className="min-w-0 flex-1">
                        <span className="block truncate text-[13px] font-medium">{d.title}</span>
                        <span className="block truncate text-[11px] text-muted">
                          {d.sourceName || "Made here"} · {ago(d.updatedAt)}
                        </span>
                      </span>
                    </button>
                  ))}
                </div>
              ),
          )}
        </div>
      </div>

      <div className="flex min-w-0 flex-1 flex-col bg-canvas">
        {selected ? (
          <DocEditor key={selected} id={selected} importNote={importNote} onSelect={setSelected} />
        ) : list.data ? (
          <Empty icon={<FileText size={22} />} title="No quotes or invoices yet">
            Upload a PDF or Word quote or invoice. The AI reads it into something you can change by typing what you want, then save as a new PDF.
          </Empty>
        ) : (
          <div className="p-6">
            <Spinner />
          </div>
        )}
      </div>
    </div>
  );
}

function DocEditor({
  id,
  importNote,
  onSelect,
}: {
  id: string;
  importNote: { warnings: string[]; foundLogo: boolean } | null;
  onSelect: (id: string | null) => void;
}) {
  const qc = useQueryClient();
  const view = useQuery({ queryKey: ["doc", id], queryFn: () => unwrap(api.getDoc(id)) });
  const [instruction, setInstruction] = useState("");
  const [proposal, setProposal] = useState<(DocProposal & { instruction: string }) | null>(null);
  const version = view.data?.doc.summary.version;

  const pages = useQuery({
    queryKey: ["docPages", id, version, proposal ? JSON.stringify(proposal.proposal.applied.data) : null],
    queryFn: () => unwrap(api.docPages(id, proposal ? proposal.proposal.applied.data : null)),
    enabled: version !== undefined,
    placeholderData: (prev) => prev,
  });

  const refresh = () => {
    qc.invalidateQueries({ queryKey: ["doc", id] });
    qc.invalidateQueries({ queryKey: ["docs"] });
    qc.invalidateQueries({ queryKey: ["docPages", id] });
  };

  const propose = useMutation({
    mutationFn: (text: string) => unwrap(api.proposeDocEdit(id, text)),
    onSuccess: (p, text) => setProposal({ ...p, instruction: text }),
  });
  const apply = useMutation({
    mutationFn: (p: DocProposal & { instruction: string }) => unwrap(api.applyDocEdit(id, p.proposal.applied.data, p.baseVersion, p.instruction)),
    onSuccess: () => {
      setProposal(null);
      setInstruction("");
      refresh();
    },
  });
  const undo = useMutation({ mutationFn: () => unwrap(api.undoDoc(id)), onSuccess: refresh });
  const sample = useMutation({
    mutationFn: (on: boolean) => unwrap(api.setDocSample(id, on)),
    onSuccess: refresh,
  });
  const copy = useMutation({
    mutationFn: () => unwrap(api.copyDoc(id)),
    onSuccess: (newId) => {
      qc.invalidateQueries({ queryKey: ["docs"] });
      onSelect(newId);
    },
  });
  const remove = useMutation({
    mutationFn: () => unwrap(api.deleteDoc(id)),
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: ["docs"] });
      onSelect(null);
    },
  });
  const logo = useMutation({
    mutationFn: async () => {
      const path = await open({ multiple: false, directory: false, filters: [{ name: "Logo picture", extensions: ["png", "jpg", "jpeg"] }] });
      if (!path) return;
      await unwrap(api.setDocLogo(id, path as string));
    },
    onSuccess: refresh,
  });
  const pdf = useMutation({
    mutationFn: async () => {
      const name = (view.data?.doc.summary.title ?? "document").replace(/[\\/:*?"<>|·]+/g, " ").replace(/\s+/g, " ").trim();
      const path = await save({ defaultPath: `${name}.pdf`, filters: [{ name: "PDF", extensions: ["pdf"] }] });
      if (!path) return null;
      await unwrap(api.saveDocPdf(id, path));
      return path;
    },
  });

  if (view.isError) return <div className="p-6"><Notice kind="error">{view.error.message}</Notice></div>;
  if (!view.data) return <div className="p-6"><Spinner /></div>;
  const { doc } = view.data;
  const d: DocData = proposal?.proposal.applied.data ?? doc.data;
  const totals: Totals = proposal?.totals ?? view.data.totals;
  const busy = propose.isPending || apply.isPending;

  const submit = () => {
    const text = instruction.trim();
    if (text && !busy) propose.mutate(text);
  };

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      {/* Command bar */}
      <div className="flex h-12 shrink-0 items-center gap-1 border-b border-line bg-panel px-4">
        <span className="mr-2 min-w-0 flex-1 truncate text-[13px] font-semibold" title={doc.summary.title}>{doc.summary.title}</span>
        {doc.summary.isSample && (
          <Button size="sm" onClick={() => copy.mutate()} disabled={copy.isPending} title="Start a new quote or invoice from this sample">
            <Copy size={13} /> New from sample
          </Button>
        )}
        <div className="flex shrink-0 items-center gap-0.5">
          {!doc.summary.isSample && (
            <Button variant="ghost" size="sm" onClick={() => copy.mutate()} disabled={copy.isPending} title="Make a copy">
              <Copy size={13} />
            </Button>
          )}
          <Button
            variant="ghost"
            size="sm"
            onClick={() => sample.mutate(!doc.summary.isSample)}
            title={doc.summary.isSample ? "This is a sample. Click to make it a normal document." : "Use as a sample: a starting point for new documents"}
          >
            <Star size={13} className={doc.summary.isSample ? "fill-amber-400 text-amber-500" : ""} />
          </Button>
          <Button variant="ghost" size="sm" onClick={() => logo.mutate()} title="Pick a PNG or JPEG logo">
            <ImagePlus size={13} /> <span className="hidden 2xl:inline">{doc.summary.hasLogo ? "Change logo" : "Add logo"}</span>
          </Button>
          <Button variant="ghost" size="sm" onClick={() => undo.mutate()} disabled={doc.summary.version <= 1 || undo.isPending || !!proposal} title="Undo the last change">
            <Undo2 size={13} /> <span className="hidden 2xl:inline">Undo</span>
          </Button>
          <Button variant="secondary" size="sm" onClick={() => pdf.mutate()} disabled={pdf.isPending || !!proposal}>
            <Download size={13} /> {pdf.isPending ? "Saving…" : "Save PDF"}
          </Button>
          <ConfirmButton label={<Trash2 size={13} aria-label="Delete" />} confirm="Delete for good" onConfirm={() => remove.mutate()} />
        </div>
      </div>

      <div className="flex min-h-0 flex-1">
        {/* Preview */}
        <div className="min-w-0 flex-1 overflow-y-auto px-6 py-5">
          {importNote && (
            <div className="mx-auto mb-4 flex max-w-[794px] flex-col gap-2">
              <Notice kind={importNote.warnings.length ? "info" : "ok"}>
                Read the file. {importNote.warnings.length ? "Check these:" : "Everything added up."}
                {!importNote.foundLogo && " No logo picture was found in the file; use Add logo."}
              </Notice>
              {importNote.warnings.map((w, i) => (
                <Notice key={i} kind="error">{w}</Notice>
              ))}
            </div>
          )}
          {[undo, sample, copy, remove, logo, pdf].map((m, i) => m.isError && <div key={i} className="mx-auto mb-3 max-w-[794px]"><Notice kind="error">{m.error.message}</Notice></div>)}
          {pdf.isSuccess && pdf.data && (
            <div className="mx-auto mb-3 max-w-[794px]">
              <Notice kind="ok">Saved {pdf.data}</Notice>
            </div>
          )}
          {proposal && (
            <div className="mx-auto mb-3 max-w-[794px] rounded-md border border-accent bg-accent-soft px-3 py-2 text-xs font-medium text-ink">
              Preview of the proposed changes. Nothing is saved until you apply them.
            </div>
          )}
          {pages.isError && <div className="mx-auto max-w-[794px]"><Notice kind="error">{pages.error.message}</Notice></div>}
          <div className={cx("mx-auto flex max-w-[794px] flex-col gap-5 transition-opacity", pages.isFetching && "opacity-60")}>
            {(pages.data ?? []).map((svg, i) => (
              <img
                key={i}
                alt={`Page ${i + 1}`}
                src={`data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`}
                className="w-full bg-white shadow-[0_1px_4px_rgb(0_0_0/0.15)]"
              />
            ))}
            {!pages.data && !pages.isError && <Spinner />}
          </div>
        </div>

        {/* Edit panel */}
        <aside className="flex w-[360px] shrink-0 flex-col overflow-y-auto border-l border-line bg-panel">
          <div className="border-b border-line-soft p-4">
            <div className="mb-2 flex items-center gap-2 text-[13px] font-semibold">
              <Wand2 size={14} className="text-accent" /> Change it in plain words
            </div>
            <textarea
              value={instruction}
              onChange={(e) => setInstruction(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) submit();
              }}
              rows={3}
              disabled={!!proposal}
              placeholder="Change our address to #03-27 and make it 5 pieces at €1,800 each"
              className="w-full resize-y rounded-md border border-line bg-panel px-3 py-2 text-[13px] outline-none focus:border-accent disabled:opacity-60"
            />
            <div className="mt-2 flex items-center gap-2">
              <Button onClick={submit} disabled={!instruction.trim() || busy || !!proposal}>
                {propose.isPending ? <Spinner /> : <Sparkles size={13} />}
                {propose.isPending ? "Working…" : "Suggest changes"}
              </Button>
              <span className="text-[11px] text-muted">Ctrl+Enter</span>
            </div>
            {!proposal && (
              <div className="mt-3 flex flex-wrap gap-1.5">
                {EXAMPLES.map((ex) => (
                  <button key={ex} onClick={() => setInstruction(ex)} className="rounded-full border border-line px-2 py-0.5 text-[11px] text-ink-2 hover:border-accent hover:text-accent">
                    {ex}
                  </button>
                ))}
              </div>
            )}
            <p className="mt-3 text-[11px] leading-relaxed text-muted">
              Prices are only changed when you type them. Totals and GST are always worked out by the app, never by the AI.
            </p>
            {propose.isError && <div className="mt-2"><Notice kind="error">{propose.error.message}</Notice></div>}
          </div>

          {proposal && (
            <div className="border-b border-line-soft p-4">
              <div className="mb-2 text-[13px] font-semibold">Proposed changes</div>
              {proposal.proposal.reply && <p className="mb-2 text-[13px] text-ink-2">{proposal.proposal.reply}</p>}
              {proposal.proposal.applied.changes.length > 0 ? (
                <ul className="mb-2 list-disc space-y-1 pl-4 text-[13px]">
                  {proposal.proposal.applied.changes.map((c, i) => <li key={i}>{c}</li>)}
                </ul>
              ) : (
                <p className="mb-2 text-[13px] text-muted">No changes.</p>
              )}
              {proposal.proposal.applied.warnings.map((w, i) => (
                <div key={i} className="mb-1.5"><Notice kind="error">{w}</Notice></div>
              ))}
              <div className="mt-3 flex gap-2">
                <Button onClick={() => apply.mutate(proposal)} disabled={apply.isPending || proposal.proposal.applied.changes.length === 0}>
                  {apply.isPending ? "Saving…" : "Apply"}
                </Button>
                <Button variant="secondary" onClick={() => setProposal(null)} disabled={apply.isPending}>
                  Discard
                </Button>
              </div>
              {apply.isError && <div className="mt-2"><Notice kind="error">{apply.error.message}</Notice></div>}
            </div>
          )}

          <div className="border-b border-line-soft p-4">
            <div className="mb-2 text-[13px] font-semibold">Totals</div>
            <dl className="grid grid-cols-[1fr_auto] gap-y-1 text-[13px]">
              <dt className="text-ink-2">{d.lines.length} line{d.lines.length === 1 ? "" : "s"}, subtotal</dt>
              <dd className="tabular-nums">{money(totals.subtotal, d.currency)}</dd>
              {d.gstRateBp !== null && (
                <>
                  <dt className="text-ink-2">GST {d.gstRateBp / 100}%</dt>
                  <dd className="tabular-nums">{money(totals.gst, d.currency)}</dd>
                </>
              )}
              <dt className="font-semibold">Total</dt>
              <dd className="font-semibold tabular-nums">{money(totals.total, d.currency)}</dd>
            </dl>
            <p className="mt-1 text-[11px] text-muted">Worked out by the app.</p>
          </div>

          <div className="p-4">
            <div className="mb-2 flex items-center gap-2 text-[13px] font-semibold">
              <History size={14} className="text-muted" /> History
            </div>
            <ol className="space-y-1.5">
              {doc.history.map((h) => (
                <li key={h.version} className="text-xs">
                  <span className="text-muted">v{h.version} · {ago(h.at)}</span>
                  <div className="text-ink-2">{h.change}</div>
                </li>
              ))}
            </ol>
          </div>
        </aside>
      </div>
    </div>
  );
}
