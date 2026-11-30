import { useEffect, useMemo, useRef, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Boxes, Calculator, FileSpreadsheet, PackagePlus, Plus, Save, Tag, X } from "lucide-react";
import { api, unwrap, type PriceRule, type PriceTier, type Product, type ProductRow } from "../api";
import {
  Badge,
  Button,
  ConfirmButton,
  cx,
  Empty,
  Field,
  inputClass,
  MiniStat,
  Notice,
  PanelSection,
  SearchBox,
  Segmented,
  selectClass,
  Spinner,
  Toggle,
  TopBar,
} from "../components/ui";
import { centsInput, dateInput, fromDateInput, money, parseCents, parsePercent, percent, qty, shortDate } from "../lib/format";
import { useNav } from "../lib/nav";

type Tab = "products" | "rules";

export function InventoryPage() {
  const nav = useNav();
  const [tab, setTab] = useState<Tab>("products");
  const [search, setSearch] = useState("");
  const [category, setCategory] = useState("");
  const [outOfStock, setOutOfStock] = useState(false);
  const counts = useQuery({ queryKey: ["businessCounts"], queryFn: () => unwrap(api.businessCounts()) });
  const categories = useQuery({ queryKey: ["categories"], queryFn: () => unwrap(api.listCategories()) });
  const list = useQuery({
    queryKey: ["products", search, category, outOfStock],
    queryFn: () =>
      unwrap(api.listProducts({ search: search || null, category: category || null, includeInactive: true, outOfStock, limit: 2000, offset: 0 })),
    placeholderData: (prev) => prev,
  });
  const rows = list.data ?? [];
  const selected = nav.selectedId;

  return (
    <>
      <TopBar
        title="Inventory"
        sub={
          counts.data && (
            <span className="flex items-center gap-4">
              <MiniStat label="products" value={qty(counts.data.products)} />
              <MiniStat label="out of stock" value={qty(counts.data.outOfStock)} tone={counts.data.outOfStock ? "danger" : undefined} />
              <MiniStat label="price rules" value={qty(counts.data.priceRules)} />
            </span>
          )
        }
      >
        <Segmented<Tab>
          value={tab}
          onChange={setTab}
          options={[
            { value: "products", label: "Products" },
            { value: "rules", label: "Price rules" },
          ]}
        />
        <Button variant="secondary" size="sm" onClick={() => nav.go("import")}>
          <FileSpreadsheet size={13} /> Import
        </Button>
        {tab === "products" && (
          <Button size="sm" onClick={() => nav.select("new")}>
            <PackagePlus size={13} /> New product
          </Button>
        )}
      </TopBar>

      {tab === "rules" ? (
        <RulesView />
      ) : (
        <div className="flex min-h-0 flex-1">
          <div className="flex min-w-0 flex-1 flex-col">
            <div className="flex h-11 shrink-0 items-center gap-2 border-b border-line px-5">
              <SearchBox value={search} onChange={setSearch} placeholder="Filter by SKU or name" />
              <select aria-label="Category" value={category} onChange={(e) => setCategory(e.target.value)} className={selectClass.replace("h-8", "h-7").replace("text-[13px]", "text-xs")}>
                <option value="">All categories</option>
                {(categories.data ?? []).map((c) => (
                  <option key={c}>{c}</option>
                ))}
              </select>
              <label className="flex items-center gap-1.5 text-xs text-ink-2">
                <input type="checkbox" checked={outOfStock} onChange={(e) => setOutOfStock(e.target.checked)} className="accent-[var(--c-accent)]" />
                Out of stock only
              </label>
              <span className="ml-auto text-xs text-muted">{list.data ? `${rows.length} shown` : ""}</span>
            </div>
            {list.isError && (
              <div className="p-4">
                <Notice kind="error">{list.error.message}</Notice>
              </div>
            )}
            {list.data && rows.length === 0 ? (
              <Empty icon={<Boxes size={22} />} title={search || category || outOfStock ? "No products match" : "No products yet"}>
                {!(search || category || outOfStock) && (
                  <>
                    Import your product spreadsheet, or add products one by one.
                    <div className="mt-3 flex justify-center gap-2">
                      <Button size="sm" onClick={() => nav.go("import")}>
                        <FileSpreadsheet size={13} /> Import a spreadsheet
                      </Button>
                      <Button size="sm" variant="secondary" onClick={() => nav.select("new")}>
                        New product
                      </Button>
                    </div>
                  </>
                )}
              </Empty>
            ) : (
              <ProductTable rows={rows} selected={selected} onSelect={nav.select} />
            )}
          </div>
          {selected && (
            <aside className="flex w-[440px] shrink-0 flex-col border-l border-line">
              <ProductPanel key={selected} id={selected} onClose={() => nav.select(null)} onCreated={(id) => nav.select(id)} />
            </aside>
          )}
        </div>
      )}
    </>
  );
}

function ProductTable({ rows, selected, onSelect }: { rows: ProductRow[]; selected: string | null; onSelect: (id: string) => void }) {
  return (
    <div className="min-h-0 flex-1 overflow-y-auto">
      <table className="w-full table-fixed border-collapse text-left">
        <thead className="sticky top-0 z-10 bg-panel">
          <tr className="border-b border-line text-[11px] font-medium text-muted">
            <th className="w-[22%] px-5 py-2 font-medium">SKU</th>
            <th className="px-2 py-2 font-medium">Name</th>
            <th className="w-[16%] px-2 py-2 font-medium">Category</th>
            <th className="w-[13%] px-2 py-2 text-right font-medium">List price</th>
            <th className="w-[12%] px-5 py-2 text-right font-medium">Available</th>
          </tr>
        </thead>
        <tbody>
          {rows.map((r) => (
            <ProductLine key={r.id} r={r} active={r.id === selected} onClick={() => onSelect(r.id)} />
          ))}
        </tbody>
      </table>
    </div>
  );
}

function ProductLine({ r, active, onClick }: { r: ProductRow; active: boolean; onClick: () => void }) {
  const ref = useRef<HTMLTableRowElement>(null);
  useEffect(() => {
    if (active) ref.current?.scrollIntoView({ block: "nearest" });
  }, [active]);
  return (
    <tr
      ref={ref}
      onClick={onClick}
      aria-selected={active}
      className={cx("h-9 cursor-default border-b border-line-soft", active ? "bg-accent-soft" : "hover:bg-hover/60", !r.active && "opacity-50")}
    >
      <td className="truncate px-5 font-mono text-[12px] text-ink-2">{r.sku}</td>
      <td className="truncate px-2">
        {r.name}
        {!r.active && <span className="ml-2 text-[11px] text-muted">Inactive</span>}
      </td>
      <td className="truncate px-2 text-ink-2">{r.category || <span className="text-muted">None</span>}</td>
      <td className="px-2 text-right tabular-nums">{money(r.priceCents)}</td>
      <td className={cx("px-5 text-right tabular-nums", r.available <= 0 ? "font-medium text-danger" : "text-ink-2")}>
        {qty(r.available)}
        <span className="ml-1 text-[11px] text-muted">{r.unit}</span>
      </td>
    </tr>
  );
}

// ---- product side panel ----

function ProductPanel({ id, onClose, onCreated }: { id: string; onClose: () => void; onCreated: (id: string) => void }) {
  const isNew = id === "new";
  const detail = useQuery({ queryKey: ["product", id], queryFn: () => unwrap(api.getProduct(id)), enabled: !isNew });
  if (!isNew && detail.isError) return <div className="p-6"><Notice kind="error">{detail.error.message}</Notice></div>;
  if (!isNew && !detail.data) return <div className="p-6"><Spinner /></div>;
  const row = detail.data?.row;

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex h-11 shrink-0 items-center gap-2 border-b border-line px-6">
        <span className="truncate font-semibold">{isNew ? "New product" : row!.name}</span>
        {row && <span className="font-mono text-xs text-muted">{row.sku}</span>}
        <Button variant="ghost" size="sm" className="ml-auto" onClick={onClose} aria-label="Close">
          <X size={14} />
        </Button>
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto">
        <ProductForm product={row ?? null} onSaved={(p) => isNew && onCreated(p.id)} onDeleted={onClose} />
        {detail.data && (
          <>
            <StockSection productId={id} unit={detail.data.row.unit} levels={detail.data.stock} movements={detail.data.movements} />
            <PriceCheck productId={id} listCents={detail.data.row.priceCents} />
            <PanelSection title="Price rules that can apply">
              <RuleList rules={detail.data.rules} compact />
              <RuleForm fixedProduct={{ id, name: detail.data.row.name }} />
            </PanelSection>
          </>
        )}
      </div>
    </div>
  );
}

function emptyProduct(): Product {
  return { id: "", sku: "", name: "", description: "", unit: "pc", priceCents: 0, category: "", leadTimeDays: 0, active: true };
}

function ProductForm({ product, onSaved, onDeleted }: { product: Product | null; onSaved: (p: Product) => void; onDeleted: () => void }) {
  const qc = useQueryClient();
  const [p, setP] = useState<Product>(product ?? emptyProduct());
  const [price, setPrice] = useState(centsInput(product?.priceCents ?? 0));
  const [saved, setSaved] = useState(false);
  const set = (k: keyof Product) => (e: React.ChangeEvent<HTMLInputElement | HTMLTextAreaElement>) => setP({ ...p, [k]: e.target.value });

  const save = useMutation({
    mutationFn: () => {
      const cents = parseCents(price);
      if (cents === null) throw new Error("Enter the price as a plain amount, such as 12.50.");
      return unwrap(api.saveProduct({ ...p, priceCents: cents, leadTimeDays: Math.max(0, Math.trunc(Number(p.leadTimeDays) || 0)) }));
    },
    onSuccess: (saved) => {
      setP(saved);
      setSaved(true);
      setTimeout(() => setSaved(false), 2000);
      qc.invalidateQueries({ queryKey: ["products"] });
      qc.invalidateQueries({ queryKey: ["product", saved.id] });
      qc.invalidateQueries({ queryKey: ["businessCounts"] });
      qc.invalidateQueries({ queryKey: ["categories"] });
      onSaved(saved);
    },
  });
  const del = useMutation({
    mutationFn: () => unwrap(api.deleteProduct(p.id)),
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: ["products"] });
      qc.invalidateQueries({ queryKey: ["businessCounts"] });
      onDeleted();
    },
  });

  return (
    <PanelSection title="Details">
      <div className="grid grid-cols-2 gap-3">
        <Field label="SKU">
          <input className={cx(inputClass, "font-mono")} value={p.sku} onChange={set("sku")} placeholder="BLT-M8-40" autoFocus={!product} />
        </Field>
        <Field label="Category">
          <input className={inputClass} value={p.category} onChange={set("category")} placeholder="Fasteners" />
        </Field>
      </div>
      <div className="mt-3">
        <Field label="Name">
          <input className={inputClass} value={p.name} onChange={set("name")} placeholder="Hex bolt M8 x 40mm" />
        </Field>
      </div>
      <div className="mt-3">
        <Field label="Description">
          <textarea className={cx(inputClass, "h-16 py-1.5")} value={p.description} onChange={set("description")} placeholder="Stainless steel A2" />
        </Field>
      </div>
      <div className="mt-3 grid grid-cols-3 gap-3">
        <Field label="Price before GST">
          <input className={cx(inputClass, "tabular-nums")} value={price} onChange={(e) => setPrice(e.target.value)} inputMode="decimal" />
        </Field>
        <Field label="Unit">
          <input className={inputClass} value={p.unit} onChange={set("unit")} placeholder="pc" />
        </Field>
        <Field label="Lead time (days)">
          <input className={inputClass} value={String(p.leadTimeDays)} onChange={set("leadTimeDays")} inputMode="numeric" />
        </Field>
      </div>
      <div className="mt-4">
        <Toggle checked={p.active} onChange={(v) => setP({ ...p, active: v })} label="Active" hint="Inactive products stay on old quotes but are left out of search and new quotes." />
      </div>
      <div className="mt-4 flex items-center gap-2">
        <Button size="sm" onClick={() => save.mutate()} disabled={save.isPending}>
          <Save size={13} /> {product ? "Save changes" : "Add product"}
        </Button>
        {product && <ConfirmButton label="Delete" confirm="Delete for good?" onConfirm={() => del.mutate()} disabled={del.isPending} />}
        {saved && <Notice kind="ok">Saved.</Notice>}
        {save.isError && <Notice kind="error">{save.error.message}</Notice>}
        {del.isError && <Notice kind="error">{del.error.message}</Notice>}
      </div>
    </PanelSection>
  );
}

function StockSection({
  productId,
  unit,
  levels,
  movements,
}: {
  productId: string;
  unit: string;
  levels: { location: string; onHand: number; reserved: number }[];
  movements: { id: string; location: string; change: number; reason: string; reference: string | null; at: number }[];
}) {
  const qc = useQueryClient();
  const [location, setLocation] = useState(levels[0]?.location ?? "Main");
  const [count, setCount] = useState("");
  const [note, setNote] = useState("");
  const set = useMutation({
    mutationFn: () => {
      const n = Number(count.replace(/,/g, ""));
      if (!Number.isInteger(n) || n < 0) throw new Error("Enter the counted quantity as a whole number.");
      return unwrap(api.setStock(productId, location, n, note || null));
    },
    onSuccess: () => {
      setCount("");
      setNote("");
      qc.invalidateQueries({ queryKey: ["product", productId] });
      qc.invalidateQueries({ queryKey: ["products"] });
      qc.invalidateQueries({ queryKey: ["businessCounts"] });
    },
  });
  return (
    <PanelSection title="Stock">
      {levels.length === 0 ? (
        <p className="text-xs text-muted">No stock recorded yet.</p>
      ) : (
        <div className="flex flex-col gap-1">
          {levels.map((l) => (
            <div key={l.location} className="flex items-center text-[13px]">
              <span className="flex-1 text-ink-2">{l.location}</span>
              <span className="w-24 text-right tabular-nums">
                {qty(l.onHand)} <span className="text-[11px] text-muted">{unit}</span>
              </span>
              <span className="w-28 text-right text-xs tabular-nums text-muted">{l.reserved ? `${qty(l.reserved)} reserved` : ""}</span>
            </div>
          ))}
        </div>
      )}
      <div className="mt-3 flex items-end gap-2">
        <Field label="Location">
          <input className={cx(inputClass, "w-24")} value={location} onChange={(e) => setLocation(e.target.value)} list="stock-locations" />
        </Field>
        <datalist id="stock-locations">
          {levels.map((l) => (
            <option key={l.location} value={l.location} />
          ))}
        </datalist>
        <Field label="Counted">
          <input className={cx(inputClass, "w-20 tabular-nums")} value={count} onChange={(e) => setCount(e.target.value)} inputMode="numeric" placeholder="0" />
        </Field>
        <Field label="Note">
          <input className={cx(inputClass, "w-full")} value={note} onChange={(e) => setNote(e.target.value)} placeholder="Stock take" />
        </Field>
        <Button size="sm" variant="secondary" className="mb-0.5" onClick={() => set.mutate()} disabled={!count || set.isPending}>
          Set
        </Button>
      </div>
      {set.isError && <div className="mt-2"><Notice kind="error">{set.error.message}</Notice></div>}
      {movements.length > 0 && (
        <details className="mt-3 text-xs">
          <summary className="cursor-default text-muted">History ({movements.length})</summary>
          <div className="mt-2 flex flex-col gap-1">
            {movements.map((m) => (
              <div key={m.id} className="flex gap-2 text-ink-2">
                <span className="w-20 shrink-0 text-muted">{shortDate(m.at)}</span>
                <span className={cx("w-14 shrink-0 text-right tabular-nums", m.change < 0 ? "text-danger" : "text-ok")}>
                  {m.change > 0 ? "+" : ""}
                  {qty(m.change)}
                </span>
                <span className="w-16 shrink-0">{m.location}</span>
                <span className="truncate text-muted">
                  {m.reason === "import" ? "Import" : "Count"}
                  {m.reference ? `, ${m.reference}` : ""}
                </span>
              </div>
            ))}
          </div>
        </details>
      )}
    </PanelSection>
  );
}

function PriceCheck({ productId, listCents }: { productId: string; listCents: number }) {
  const customers = useQuery({ queryKey: ["customers", ""], queryFn: () => unwrap(api.listCustomers(null)) });
  const [customer, setCustomer] = useState("");
  const [n, setN] = useState("1");
  const q = Math.trunc(Number(n));
  const valid = Number.isInteger(q) && q >= 1;
  const price = useQuery({
    queryKey: ["price", productId, customer, q],
    queryFn: () => unwrap(api.priceCheck(productId, customer || null, q)),
    enabled: valid,
  });
  return (
    <PanelSection title="Price check">
      <div className="flex items-end gap-2">
        <Field label="Customer">
          <select className={cx(selectClass, "w-52")} value={customer} onChange={(e) => setCustomer(e.target.value)}>
            <option value="">Any customer (no tier)</option>
            {(customers.data ?? []).map((c) => (
              <option key={c.id} value={c.id}>
                {c.company || c.name}
                {c.tierName ? ` · ${c.tierName}` : ""}
              </option>
            ))}
          </select>
        </Field>
        <Field label="Quantity">
          <input className={cx(inputClass, "w-20 tabular-nums")} value={n} onChange={(e) => setN(e.target.value)} inputMode="numeric" />
        </Field>
      </div>
      {price.data && (
        <div className="mt-3 rounded-lg border border-line bg-sunken px-4 py-3">
          <div className="flex items-baseline gap-2">
            <Calculator size={13} className="text-accent" />
            <span className="text-[15px] font-semibold tabular-nums">{money(price.data.unitPriceCents)}</span>
            <span className="text-xs text-muted">each</span>
            <span className="ml-auto tabular-nums">{money(price.data.lineTotalCents)}</span>
            <span className="text-xs text-muted">for {qty(price.data.qty)}</span>
          </div>
          <p className="mt-1 text-xs text-ink-2">
            {price.data.explanation}
            {price.data.unitPriceCents !== listCents && <span className="text-muted"> · list {money(listCents)}</span>}
          </p>
          <p className="mt-1 text-[11px] text-muted">Before GST. Worked out from your price rules, never by AI.</p>
        </div>
      )}
      {price.isError && <div className="mt-2"><Notice kind="error">{price.error.message}</Notice></div>}
    </PanelSection>
  );
}

// ---- price rules ----

function useTiers() {
  return useQuery({ queryKey: ["tiers"], queryFn: () => unwrap(api.listTiers()) });
}

function useProductNames(ids: string[]) {
  const products = useQuery({
    queryKey: ["products", "names"],
    queryFn: () => unwrap(api.listProducts({ search: null, category: null, includeInactive: true, outOfStock: false, limit: 5000, offset: 0 })),
    enabled: ids.length > 0,
  });
  return useMemo(() => new Map((products.data ?? []).map((p) => [p.id, `${p.sku} ${p.name}`])), [products.data]);
}

function ruleScope(r: PriceRule, names: Map<string, string>): string {
  if (r.productId) return names.get(r.productId) ?? "One product";
  if (r.category) return `Category ${r.category}`;
  return "Every product";
}

function ruleEffect(r: PriceRule): string {
  if (r.unitPriceCents != null) return money(r.unitPriceCents);
  if (r.percentOffBp != null) return `${percent(r.percentOffBp)} off`;
  return "";
}

function RuleList({ rules, compact }: { rules: PriceRule[]; compact?: boolean }) {
  const qc = useQueryClient();
  const tiers = useTiers();
  const names = useProductNames(rules.filter((r) => r.productId).map((r) => r.productId!));
  const tierName = (id: string | null) => (id ? tiers.data?.find((t) => t.id === id)?.name ?? "Tier" : "Everyone");
  const del = useMutation({
    mutationFn: (id: string) => unwrap(api.deletePriceRule(id)),
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: ["rules"] });
      qc.invalidateQueries({ queryKey: ["product"] });
      qc.invalidateQueries({ queryKey: ["price"] });
      qc.invalidateQueries({ queryKey: ["businessCounts"] });
    },
  });
  if (rules.length === 0) return <p className="text-xs text-muted">No rules. The list price is used for everyone.</p>;
  return (
    <div className={cx("flex flex-col", compact ? "gap-1" : "")}>
      {rules.map((r) => (
        <div key={r.id} className={cx("group flex items-center gap-3", compact ? "text-[13px]" : "h-10 border-b border-line-soft px-5")}>
          {!compact && <span className="w-[32%] truncate">{ruleScope(r, names)}</span>}
          <Badge tone={r.tierId ? "accent" : "neutral"}>
            <Tag size={10} />
            {tierName(r.tierId)}
          </Badge>
          {compact && !r.productId && <span className="truncate text-xs text-muted">{r.category ? `Category ${r.category}` : "All products"}</span>}
          <span className="text-xs text-ink-2">{r.minQty > 1 ? `${qty(r.minQty)}+ units` : "Any qty"}</span>
          <span className="ml-auto font-medium tabular-nums">{ruleEffect(r)}</span>
          {!compact && (
            <span className="w-56 truncate text-xs text-muted">
              {r.validFrom || r.validTo ? `${r.validFrom ? dateInput(r.validFrom) : "…"} to ${r.validTo ? dateInput(r.validTo) : "…"}` : r.note}
            </span>
          )}
          <button
            className="text-muted opacity-0 hover:text-danger group-hover:opacity-100"
            aria-label="Delete rule"
            title="Delete rule"
            onClick={() => del.mutate(r.id)}
          >
            <X size={13} />
          </button>
        </div>
      ))}
    </div>
  );
}

type Scope = "all" | "category" | "product";

function RuleForm({ fixedProduct }: { fixedProduct?: { id: string; name: string } }) {
  const qc = useQueryClient();
  const tiers = useTiers();
  const categories = useQuery({ queryKey: ["categories"], queryFn: () => unwrap(api.listCategories()) });
  const [open, setOpen] = useState(false);
  const [scope, setScope] = useState<Scope>(fixedProduct ? "product" : "category");
  const [category, setCategory] = useState("");
  const [tier, setTier] = useState("");
  const [minQty, setMinQty] = useState("1");
  const [kind, setKind] = useState<"percent" | "price">("percent");
  const [value, setValue] = useState("");
  const [from, setFrom] = useState("");
  const [to, setTo] = useState("");
  const [note, setNote] = useState("");

  const save = useMutation({
    mutationFn: () => {
      const min = Number(minQty);
      if (!Number.isInteger(min) || min < 1) throw new Error("The minimum quantity must be a whole number, 1 or more.");
      const cents = kind === "price" ? parseCents(value) : null;
      const bp = kind === "percent" ? parsePercent(value) : null;
      if (kind === "price" && cents === null) throw new Error("Enter the unit price as a plain amount, such as 9.50.");
      if (kind === "percent" && bp === null) throw new Error("Enter a percentage above 0 and up to 100, such as 10 or 12.5.");
      if (scope === "category" && !category) throw new Error("Pick a category.");
      return unwrap(
        api.savePriceRule({
          id: "",
          tierId: tier || null,
          productId: scope === "product" ? fixedProduct?.id ?? null : null,
          category: scope === "category" ? category : null,
          minQty: min,
          unitPriceCents: cents,
          percentOffBp: bp,
          validFrom: fromDateInput(from),
          validTo: fromDateInput(to, true),
          note,
        }),
      );
    },
    onSuccess: () => {
      setValue("");
      setNote("");
      setOpen(false);
      qc.invalidateQueries({ queryKey: ["rules"] });
      qc.invalidateQueries({ queryKey: ["product"] });
      qc.invalidateQueries({ queryKey: ["price"] });
      qc.invalidateQueries({ queryKey: ["businessCounts"] });
    },
  });

  if (!open)
    return (
      <Button variant="ghost" size="sm" className="mt-2 -ml-2" onClick={() => setOpen(true)}>
        <Plus size={13} /> Add a rule
      </Button>
    );

  return (
    <div className="mt-3 flex flex-col gap-3 rounded-lg border border-line bg-panel p-3">
      <div className="grid grid-cols-2 gap-3">
        <Field label="Applies to">
          <select className={selectClass} value={scope} onChange={(e) => setScope(e.target.value as Scope)}>
            {fixedProduct && <option value="product">{fixedProduct.name}</option>}
            <option value="category">A category</option>
            <option value="all">Every product</option>
          </select>
        </Field>
        {scope === "category" ? (
          <Field label="Category">
            <select className={selectClass} value={category} onChange={(e) => setCategory(e.target.value)}>
              <option value="">Pick one</option>
              {(categories.data ?? []).map((c) => (
                <option key={c}>{c}</option>
              ))}
            </select>
          </Field>
        ) : (
          <span />
        )}
        <Field label="Customers">
          <select className={selectClass} value={tier} onChange={(e) => setTier(e.target.value)}>
            <option value="">Everyone</option>
            {(tiers.data ?? []).map((t) => (
              <option key={t.id} value={t.id}>
                {t.name} tier
              </option>
            ))}
          </select>
        </Field>
        <Field label="From quantity">
          <input className={cx(inputClass, "tabular-nums")} value={minQty} onChange={(e) => setMinQty(e.target.value)} inputMode="numeric" />
        </Field>
        <Field label="Price">
          <div className="flex gap-1.5">
            <select className={cx(selectClass, "w-28")} value={kind} onChange={(e) => setKind(e.target.value as "percent" | "price")}>
              <option value="percent">% off list</option>
              <option value="price">Fixed price</option>
            </select>
            <input className={cx(inputClass, "w-full tabular-nums")} value={value} onChange={(e) => setValue(e.target.value)} placeholder={kind === "percent" ? "10" : "9.50"} inputMode="decimal" />
          </div>
        </Field>
        <Field label="Note">
          <input className={inputClass} value={note} onChange={(e) => setNote(e.target.value)} placeholder="Year end promo" />
        </Field>
        <Field label="Starts (optional)">
          <input type="date" className={inputClass} value={from} onChange={(e) => setFrom(e.target.value)} />
        </Field>
        <Field label="Ends (optional)">
          <input type="date" className={inputClass} value={to} onChange={(e) => setTo(e.target.value)} />
        </Field>
      </div>
      <div className="flex items-center gap-2">
        <Button size="sm" onClick={() => save.mutate()} disabled={!value || save.isPending}>
          Save rule
        </Button>
        <Button size="sm" variant="ghost" onClick={() => setOpen(false)}>
          Cancel
        </Button>
        {save.isError && <Notice kind="error">{save.error.message}</Notice>}
      </div>
    </div>
  );
}

function RulesView() {
  const rules = useQuery({ queryKey: ["rules"], queryFn: () => unwrap(api.listPriceRules()) });
  return (
    <div className="flex min-h-0 flex-1">
      <div className="flex min-w-0 flex-1 flex-col overflow-y-auto">
        <div className="border-b border-line px-5 py-3 text-xs text-ink-2">
          When several rules fit, a rule for the product beats one for its category, which beats one for every product. Then a tier rule beats one for
          everyone, and the highest quantity break reached wins. Prices are before GST.
        </div>
        {rules.isLoading && <div className="p-5"><Spinner /></div>}
        {rules.data && (
          <div className="py-1">
            <RuleList rules={rules.data} />
          </div>
        )}
        <div className="max-w-2xl px-5 pb-6">
          <RuleForm />
        </div>
      </div>
      <aside className="w-[320px] shrink-0 overflow-y-auto border-l border-line">
        <TiersPanel />
      </aside>
    </div>
  );
}

function TiersPanel() {
  const qc = useQueryClient();
  const tiers = useTiers();
  const [name, setName] = useState("");
  const refresh = () => {
    qc.invalidateQueries({ queryKey: ["tiers"] });
    qc.invalidateQueries({ queryKey: ["rules"] });
    qc.invalidateQueries({ queryKey: ["customers"] });
  };
  const add = useMutation({
    mutationFn: () => unwrap(api.saveTier(null, name)),
    onSuccess: () => {
      setName("");
      refresh();
    },
  });
  return (
    <PanelSection title="Price tiers">
      <p className="mb-3 text-xs text-muted">Give a customer a tier, then add rules for that tier. Deleting a tier deletes its rules.</p>
      <div className="flex flex-col gap-1.5">
        {(tiers.data ?? []).map((t) => (
          <TierRow key={t.id} tier={t} onChanged={refresh} />
        ))}
        {tiers.data?.length === 0 && <p className="text-xs text-muted">No tiers yet.</p>}
      </div>
      <div className="mt-3 flex gap-2">
        <input className={cx(inputClass, "flex-1")} value={name} onChange={(e) => setName(e.target.value)} placeholder="Trade, Wholesale, VIP" onKeyDown={(e) => e.key === "Enter" && name && add.mutate()} />
        <Button size="sm" variant="secondary" onClick={() => add.mutate()} disabled={!name || add.isPending}>
          Add
        </Button>
      </div>
      {add.isError && <div className="mt-2"><Notice kind="error">{add.error.message}</Notice></div>}
    </PanelSection>
  );
}

function TierRow({ tier, onChanged }: { tier: PriceTier; onChanged: () => void }) {
  const del = useMutation({ mutationFn: () => unwrap(api.deleteTier(tier.id)), onSuccess: onChanged });
  return (
    <div className="flex items-center gap-2">
      <Badge tone="accent">
        <Tag size={10} />
        {tier.name}
      </Badge>
      <span className="ml-auto" />
      <ConfirmButton label="Delete" confirm="Delete tier and rules?" onConfirm={() => del.mutate()} />
    </div>
  );
}

