import { useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { open } from "@tauri-apps/plugin-dialog";
import { AlertTriangle, ArrowLeft, CheckCircle2, FileSpreadsheet, History, Sparkles, Wand2 } from "lucide-react";
import { api, unwrap, type Field as ImportField, type ImportPreview, type ImportReport, type SheetKind, type SheetMapping, type SheetPreview } from "../api";
import { Badge, Button, cx, Notice, Spinner, Toggle, TopBar } from "../components/ui";
import { qty } from "../lib/format";
import { useNav } from "../lib/nav";

const KINDS: { value: SheetKind; label: string }[] = [
  { value: "products", label: "Products" },
  { value: "customers", label: "Customers" },
  { value: "stock", label: "Stock counts" },
  { value: "prices", label: "Price list" },
  { value: "skip", label: "Skip this sheet" },
];

const FIELDS: Record<SheetKind, { value: ImportField; label: string; required?: boolean }[]> = {
  products: [
    { value: "sku", label: "SKU", required: true },
    { value: "name", label: "Name", required: true },
    { value: "description", label: "Description" },
    { value: "unit", label: "Unit" },
    { value: "price", label: "List price" },
    { value: "category", label: "Category" },
    { value: "leadTimeDays", label: "Lead time (days)" },
    { value: "stockQty", label: "Stock on hand" },
    { value: "location", label: "Stock location" },
  ],
  customers: [
    { value: "name", label: "Contact name" },
    { value: "company", label: "Company" },
    { value: "customerCode", label: "Customer code" },
    { value: "email", label: "Email" },
    { value: "phone", label: "Phone" },
    { value: "address", label: "Address" },
    { value: "taxId", label: "UEN or GST no" },
    { value: "paymentTerms", label: "Payment terms" },
    { value: "tier", label: "Price tier" },
  ],
  stock: [
    { value: "sku", label: "SKU", required: true },
    { value: "stockQty", label: "Quantity", required: true },
    { value: "location", label: "Location" },
  ],
  prices: [
    { value: "sku", label: "SKU", required: true },
    { value: "price", label: "Unit price", required: true },
    { value: "tier", label: "Price tier" },
    { value: "minQty", label: "From quantity" },
  ],
  skip: [],
};

/** Missing required fields, in plain words. */
function missing(m: SheetMapping): string[] {
  if (m.kind === "skip") return [];
  const have = new Set(m.columns.filter(Boolean));
  if (m.kind === "customers") return have.has("name") || have.has("company") ? [] : ["a name or company"];
  return FIELDS[m.kind].filter((f) => f.required && !have.has(f.value)).map((f) => f.label);
}

export function ImportPage() {
  const nav = useNav();
  const qc = useQueryClient();
  const [path, setPath] = useState<string | null>(null);
  const [preview, setPreview] = useState<ImportPreview | null>(null);
  const [mappings, setMappings] = useState<SheetMapping[]>([]);
  const [report, setReport] = useState<ImportReport | null>(null);

  const load = useMutation({
    mutationFn: (p: string) => unwrap(api.previewImport(p)),
    onSuccess: (pv) => {
      setPreview(pv);
      setMappings(pv.sheets.map((s) => s.mapping));
      setReport(null);
    },
  });
  const run = useMutation({
    mutationFn: () => unwrap(api.runImport(path!, mappings)),
    onSuccess: (r) => {
      setReport(r);
      qc.invalidateQueries();
    },
  });

  const pick = async () => {
    const chosen = await open({
      multiple: false,
      directory: false,
      filters: [{ name: "Spreadsheets", extensions: ["xlsx", "xlsm", "xls", "xlsb", "ods", "csv"] }],
    });
    if (typeof chosen === "string") {
      setPath(chosen);
      load.mutate(chosen);
    }
  };

  const problems = mappings.flatMap((m) => missing(m).map((f) => `${m.sheet} needs a column for ${f}.`));
  const active = mappings.filter((m) => m.kind !== "skip").length;

  return (
    <>
      <TopBar title="Import a spreadsheet" sub={preview?.fileName}>
        <Button variant="ghost" size="sm" onClick={() => nav.go("inventory")}>
          <ArrowLeft size={13} /> Inventory
        </Button>
        {preview && !report && (
          <Button size="sm" onClick={() => run.mutate()} disabled={run.isPending || problems.length > 0 || active === 0}>
            {run.isPending ? "Importing…" : `Import ${active} sheet${active === 1 ? "" : "s"}`}
          </Button>
        )}
      </TopBar>
      <div className="flex-1 overflow-y-auto">
        <div className="mx-auto max-w-[1080px] px-8 py-8">
          {!preview && (
            <div className="mx-auto max-w-lg rounded-xl border border-dashed border-line bg-sunken px-8 py-12 text-center">
              <FileSpreadsheet size={26} className="mx-auto text-muted" />
              <h2 className="mt-3 text-[15px] font-semibold">Bring in products, customers, stock and prices</h2>
              <p className="mt-1.5 text-ink-2">
                Pick an Excel or CSV file. The AI reads the headers and a few rows to suggest which column is which. You check it, then every row is read
                exactly as it is in the sheet. The AI never retypes a number.
              </p>
              <Button className="mt-5" onClick={pick} disabled={load.isPending}>
                {load.isPending ? <Spinner /> : <FileSpreadsheet size={14} />}
                {load.isPending ? "Reading the file…" : "Choose a file"}
              </Button>
              {load.isError && <div className="mt-3"><Notice kind="error">{load.error.message}</Notice></div>}
              <p className="mt-5 text-xs text-muted">Importing the same layout again updates rows by SKU or customer code. It does not make duplicates.</p>
            </div>
          )}

          {report && <Report report={report} onAgain={pick} onDone={() => nav.go("inventory")} />}

          {preview && !report && (
            <>
              {preview.aiNote && (
                <div className="mb-4 flex items-center gap-2 rounded-lg border border-line bg-sunken px-4 py-2.5 text-xs text-ink-2">
                  <AlertTriangle size={13} className="text-warn" /> {preview.aiNote}
                </div>
              )}
              <div className="flex flex-col gap-5">
                {preview.sheets.map((s, i) => (
                  <SheetCard key={s.name} sheet={s} mapping={mappings[i]} onChange={(m) => setMappings(mappings.map((x, j) => (j === i ? m : x)))} />
                ))}
              </div>
              <div className="mt-6 flex items-center gap-3">
                <Button onClick={() => run.mutate()} disabled={run.isPending || problems.length > 0 || active === 0}>
                  {run.isPending ? "Importing…" : `Import ${active} sheet${active === 1 ? "" : "s"}`}
                </Button>
                <Button variant="ghost" onClick={pick}>
                  Choose another file
                </Button>
                {problems.length > 0 && <Notice kind="error">{problems.join(" ")}</Notice>}
                {run.isError && <Notice kind="error">{run.error.message}</Notice>}
              </div>
            </>
          )}
        </div>
      </div>
    </>
  );
}

function SourceBadge({ source }: { source: SheetPreview["source"] }) {
  if (source === "saved")
    return (
      <Badge tone="ok" title="You confirmed this layout on an earlier import">
        <History size={10} /> Saved mapping
      </Badge>
    );
  if (source === "ai")
    return (
      <Badge tone="accent" title="Suggested by the AI from the headers and sample rows">
        <Sparkles size={10} /> AI suggestion
      </Badge>
    );
  return (
    <Badge title="Matched from the header names">
      <Wand2 size={10} /> Matched by name
    </Badge>
  );
}

function SheetCard({ sheet, mapping, onChange }: { sheet: SheetPreview; mapping: SheetMapping; onChange: (m: SheetMapping) => void }) {
  const fields = FIELDS[mapping.kind];
  const skip = mapping.kind === "skip";
  const setColumn = (i: number, f: ImportField | null) => {
    // A field goes to one column only.
    const columns = mapping.columns.map((c, j) => (j === i ? f : c === f ? null : c));
    onChange({ ...mapping, columns });
  };
  const setKind = (kind: SheetKind) => {
    const allowed = new Set(FIELDS[kind].map((f) => f.value));
    onChange({ ...mapping, kind, columns: mapping.columns.map((c) => (c && allowed.has(c) ? c : null)) });
  };
  const hasPrice = mapping.columns.includes("price");
  const miss = missing(mapping);

  return (
    <section className={cx("overflow-hidden rounded-xl border bg-panel", miss.length ? "border-danger/40" : "border-line")}>
      <div className="flex items-center gap-3 border-b border-line-soft px-5 py-3">
        <FileSpreadsheet size={15} className="text-muted" />
        <h2 className="font-semibold">{sheet.name}</h2>
        <span className="text-xs text-muted">
          {qty(sheet.rowCount)} rows, header on row {sheet.headerRow}
        </span>
        <SourceBadge source={sheet.source} />
        <div className="ml-auto flex items-center gap-2">
          <span className="text-xs text-muted">This sheet holds</span>
          <select
            aria-label={`What ${sheet.name} holds`}
            value={mapping.kind}
            onChange={(e) => setKind(e.target.value as SheetKind)}
            className="h-7 rounded-md border border-line bg-panel px-2 text-xs font-medium outline-none focus:border-accent"
          >
            {KINDS.map((k) => (
              <option key={k.value} value={k.value}>
                {k.label}
              </option>
            ))}
          </select>
        </div>
      </div>
      {!skip && (
        <>
          <div className="overflow-x-auto">
            <table className="w-full min-w-max border-collapse text-left text-xs">
              <thead>
                <tr className="bg-sunken">
                  {sheet.headers.map((h, i) => (
                    <th key={i} className="border-b border-r border-line-soft px-2 py-2 align-top font-normal last:border-r-0">
                      <select
                        aria-label={`Field for ${h}`}
                        value={mapping.columns[i] ?? ""}
                        onChange={(e) => setColumn(i, (e.target.value || null) as ImportField | null)}
                        className={cx(
                          "h-6 w-full min-w-[120px] rounded border px-1 text-[11px] outline-none",
                          mapping.columns[i] ? "border-accent/50 bg-accent-soft font-medium text-accent" : "border-line bg-panel text-muted",
                        )}
                      >
                        <option value="">Ignore</option>
                        {fields.map((f) => (
                          <option key={f.value} value={f.value}>
                            {f.label}
                          </option>
                        ))}
                      </select>
                      <div className="mt-1.5 truncate px-0.5 font-semibold text-ink" title={h}>
                        {h}
                      </div>
                    </th>
                  ))}
                </tr>
              </thead>
              <tbody>
                {sheet.sampleRows.map((r, ri) => (
                  <tr key={ri} className="border-b border-line-soft last:border-b-0">
                    {r.map((c, ci) => (
                      <td key={ci} className={cx("max-w-[220px] truncate border-r border-line-soft px-2.5 py-1.5 last:border-r-0", !mapping.columns[ci] && "text-muted")}>
                        {c}
                      </td>
                    ))}
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
          <div className="flex items-center gap-4 border-t border-line-soft px-5 py-2.5">
            {hasPrice && (
              <div className="w-80">
                <Toggle checked={mapping.pricesIncludeGst} onChange={(v) => onChange({ ...mapping, pricesIncludeGst: v })} label="Prices include GST" hint="They are turned into prices before GST on import." />
              </div>
            )}
            {miss.length > 0 ? (
              <Notice kind="error">Pick a column for {miss.join(" and ")}.</Notice>
            ) : (
              <span className="text-xs text-muted">Showing the first {sheet.sampleRows.length} rows. Every row is imported.</span>
            )}
          </div>
        </>
      )}
    </section>
  );
}

function Report({ report: r, onAgain, onDone }: { report: ImportReport; onAgain: () => void; onDone: () => void }) {
  const lines = [
    [r.productsCreated, "products added"],
    [r.productsUpdated, "products updated"],
    [r.customersCreated, "customers added"],
    [r.customersUpdated, "customers updated"],
    [r.stockSet, "stock counts set"],
    [r.pricesSet, "prices set"],
    [r.tiersCreated, "price tiers created"],
  ].filter(([n]) => (n as number) > 0) as [number, string][];
  return (
    <div className="mx-auto max-w-2xl">
      <div className="rounded-xl border border-line bg-panel px-6 py-5">
        <div className="flex items-center gap-2">
          <CheckCircle2 size={18} className="text-ok" />
          <h2 className="text-[15px] font-semibold">Import finished</h2>
        </div>
        <div className="mt-4 grid grid-cols-3 gap-3">
          {lines.length === 0 && <p className="col-span-3 text-ink-2">Nothing changed.</p>}
          {lines.map(([n, label]) => (
            <div key={label} className="rounded-lg bg-sunken px-3 py-2.5">
              <div className="text-lg font-semibold tabular-nums">{qty(n)}</div>
              <div className="text-xs text-muted">{label}</div>
            </div>
          ))}
        </div>
        <div className="mt-5 flex gap-2">
          <Button onClick={onDone}>Open inventory</Button>
          <Button variant="secondary" onClick={onAgain}>
            Import another file
          </Button>
        </div>
      </div>
      {r.problems.length > 0 && (
        <div className="mt-5 rounded-xl border border-line bg-panel">
          <div className="flex items-center gap-2 border-b border-line-soft px-5 py-3">
            <AlertTriangle size={14} className="text-warn" />
            <h3 className="font-semibold">{qty(r.problems.length)} rows were left out</h3>
            <span className="text-xs text-muted">Fix them in the sheet and import it again.</span>
          </div>
          <div className="max-h-[360px] overflow-y-auto">
            {r.problems.map((p, i) => (
              <div key={i} className="flex gap-3 border-b border-line-soft px-5 py-1.5 text-xs last:border-b-0">
                <span className="w-32 shrink-0 truncate text-muted">{p.sheet}</span>
                <span className="w-16 shrink-0 tabular-nums text-ink-2">Row {p.row}</span>
                <span className="selectable">{p.message}</span>
              </div>
            ))}
          </div>
        </div>
      )}
    </div>
  );
}
