import { useEffect, useRef, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { FileSpreadsheet, Mail, Save, Tag, UserPlus, Users, X } from "lucide-react";
import { api, unwrap, type Customer, type CustomerRow } from "../api";
import { Avatar, Badge, Button, ConfirmButton, cx, Empty, Field, inputClass, Notice, PanelSection, SearchBox, selectClass, Spinner, TopBar } from "../components/ui";
import { shortDate } from "../lib/format";
import { useNav } from "../lib/nav";

/** A customer the UI is about to create, possibly filled from a mail. */
let draft: Partial<Customer> | null = null;

/** Opens the Customers page with a new customer filled in from a sender. */
export function newCustomerFrom(go: (page: "customers", id: string) => void, from: { name: string; addr: string }) {
  const domain = from.addr.split("@")[1]?.toLowerCase() ?? "";
  draft = { name: from.name, email: from.addr.toLowerCase(), domains: domain ? [domain] : [] };
  go("customers", "new");
}

export function CustomersPage() {
  const nav = useNav();
  const [search, setSearch] = useState("");
  const list = useQuery({
    queryKey: ["customers", search],
    queryFn: () => unwrap(api.listCustomers(search || null)),
    placeholderData: (prev) => prev,
  });
  const rows = list.data ?? [];
  const selected = nav.selectedId;

  return (
    <>
      <TopBar title="Customers" sub={list.data ? `${rows.length}` : undefined}>
        <SearchBox value={search} onChange={setSearch} placeholder="Filter by name, email or code" />
        <Button variant="secondary" size="sm" onClick={() => nav.go("import")}>
          <FileSpreadsheet size={13} /> Import
        </Button>
        <Button size="sm" onClick={() => nav.select("new")}>
          <UserPlus size={13} /> New customer
        </Button>
      </TopBar>
      <div className="flex min-h-0 flex-1">
        <div className="flex min-w-0 flex-1 flex-col">
          {list.isError && (
            <div className="p-4">
              <Notice kind="error">{list.error.message}</Notice>
            </div>
          )}
          {list.data && rows.length === 0 ? (
            <Empty icon={<Users size={22} />} title={search ? "No customers match" : "No customers yet"}>
              {!search && "Import your customer list, or add customers as they write in. Mail from a customer's address or domain is matched to them."}
            </Empty>
          ) : (
            <ul className="min-h-0 flex-1 overflow-y-auto">
              {rows.map((c) => (
                <CustomerLine key={c.id} c={c} active={c.id === selected} onClick={() => nav.select(c.id)} />
              ))}
            </ul>
          )}
        </div>
        {selected && (
          <aside className="flex w-[460px] shrink-0 flex-col border-l border-line">
            <CustomerPanel key={selected} id={selected} onClose={() => nav.select(null)} onCreated={(id) => nav.select(id)} />
          </aside>
        )}
      </div>
    </>
  );
}

function CustomerLine({ c, active, onClick }: { c: CustomerRow; active: boolean; onClick: () => void }) {
  const ref = useRef<HTMLLIElement>(null);
  useEffect(() => {
    if (active) ref.current?.scrollIntoView({ block: "nearest" });
  }, [active]);
  const title = c.company || c.name;
  return (
    <li
      ref={ref}
      onClick={onClick}
      aria-selected={active}
      className={cx("flex h-12 cursor-default items-center gap-3 border-b border-line-soft px-5", active ? "bg-accent-soft" : "hover:bg-hover/60")}
    >
      <Avatar name={title} size={26} />
      <div className="min-w-0 flex-1">
        <div className="truncate font-medium">{title}</div>
        <div className="truncate text-xs text-muted">
          {c.company && c.name !== c.company ? `${c.name} · ` : ""}
          {c.email || (c.domains.length ? `@${c.domains.join(", @")}` : "No email")}
        </div>
      </div>
      {c.code && <span className="font-mono text-[11px] text-muted">{c.code}</span>}
      {c.tierName && (
        <Badge tone="accent">
          <Tag size={10} />
          {c.tierName}
        </Badge>
      )}
    </li>
  );
}

function emptyCustomer(): Customer {
  return {
    id: "",
    code: "",
    name: "",
    company: "",
    email: "",
    phone: "",
    domains: [],
    billingAddress: "",
    taxId: "",
    paymentTermsDays: 30,
    priceTierId: null,
    notes: "",
    ...(draft ?? {}),
  };
}

function CustomerPanel({ id, onClose, onCreated }: { id: string; onClose: () => void; onCreated: (id: string) => void }) {
  const isNew = id === "new";
  const nav = useNav();
  const detail = useQuery({ queryKey: ["customer", id], queryFn: () => unwrap(api.getCustomer(id)), enabled: !isNew });
  if (!isNew && detail.isError) return <div className="p-6"><Notice kind="error">{detail.error.message}</Notice></div>;
  if (!isNew && !detail.data) return <div className="p-6"><Spinner /></div>;
  const row = detail.data?.row;
  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex h-11 shrink-0 items-center gap-2 border-b border-line px-6">
        <span className="truncate font-semibold">{isNew ? "New customer" : row!.company || row!.name}</span>
        <Button variant="ghost" size="sm" className="ml-auto" onClick={onClose} aria-label="Close">
          <X size={14} />
        </Button>
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto">
        <CustomerForm
          customer={row ?? null}
          onSaved={(c) => {
            draft = null;
            if (isNew) onCreated(c.id);
          }}
          onDeleted={onClose}
        />
        {detail.data && (
          <PanelSection title="Recent mail">
            {detail.data.messages.length === 0 ? (
              <p className="text-xs text-muted">No mail from this customer's address or domains yet.</p>
            ) : (
              <div className="flex flex-col">
                {detail.data.messages.map((m) => (
                  <button
                    key={m.id}
                    onClick={() => nav.go(m.handled ? "done" : "inbox", m.id)}
                    className="-mx-2 flex h-8 items-center gap-2 rounded-md px-2 text-left hover:bg-hover"
                  >
                    <Mail size={12} className="shrink-0 text-muted" />
                    <span className="min-w-0 flex-1 truncate">{m.subject}</span>
                    <span className="shrink-0 text-[11px] text-muted">{shortDate(m.date)}</span>
                  </button>
                ))}
              </div>
            )}
          </PanelSection>
        )}
      </div>
    </div>
  );
}

function CustomerForm({ customer, onSaved, onDeleted }: { customer: Customer | null; onSaved: (c: Customer) => void; onDeleted: () => void }) {
  const qc = useQueryClient();
  const tiers = useQuery({ queryKey: ["tiers"], queryFn: () => unwrap(api.listTiers()) });
  const [c, setC] = useState<Customer>(customer ?? emptyCustomer());
  const [domains, setDomains] = useState((customer ?? c).domains.join(", "));
  const [terms, setTerms] = useState(String((customer ?? c).paymentTermsDays));
  const [saved, setSaved] = useState(false);
  const set = (k: keyof Customer) => (e: React.ChangeEvent<HTMLInputElement | HTMLTextAreaElement>) => setC({ ...c, [k]: e.target.value });
  const refresh = (id: string) => {
    qc.invalidateQueries({ queryKey: ["customers"] });
    qc.invalidateQueries({ queryKey: ["customer", id] });
    qc.invalidateQueries({ queryKey: ["businessCounts"] });
    qc.invalidateQueries({ queryKey: ["sender"] });
  };
  const save = useMutation({
    mutationFn: () => {
      const days = Number(terms);
      if (!Number.isInteger(days) || days < 0) throw new Error("Payment terms are a whole number of days.");
      return unwrap(
        api.saveCustomer({
          ...c,
          paymentTermsDays: days,
          domains: domains
            .split(/[,\s]+/)
            .map((d) => d.trim())
            .filter(Boolean),
        }),
      );
    },
    onSuccess: (s) => {
      setC(s);
      setDomains(s.domains.join(", "));
      setSaved(true);
      setTimeout(() => setSaved(false), 2000);
      refresh(s.id);
      onSaved(s);
    },
  });
  const del = useMutation({
    mutationFn: () => unwrap(api.deleteCustomer(c.id)),
    onSuccess: () => {
      refresh(c.id);
      onDeleted();
    },
  });

  return (
    <PanelSection title="Details">
      <div className="grid grid-cols-2 gap-3">
        <Field label="Company">
          <input className={inputClass} value={c.company} onChange={set("company")} placeholder="Acme Engineering Pte Ltd" autoFocus={!customer} />
        </Field>
        <Field label="Contact name">
          <input className={inputClass} value={c.name} onChange={set("name")} placeholder="Tan Mei Ling" />
        </Field>
        <Field label="Email">
          <input className={inputClass} value={c.email} onChange={set("email")} placeholder="buyer@acme.com.sg" />
        </Field>
        <Field label="Phone">
          <input className={inputClass} value={c.phone} onChange={set("phone")} placeholder="+65 6123 4567" />
        </Field>
        <Field label="Customer code">
          <input className={cx(inputClass, "font-mono")} value={c.code} onChange={set("code")} placeholder="C0042" />
        </Field>
        <Field label="Price tier">
          <select className={selectClass} value={c.priceTierId ?? ""} onChange={(e) => setC({ ...c, priceTierId: e.target.value || null })}>
            <option value="">None (list prices)</option>
            {(tiers.data ?? []).map((t) => (
              <option key={t.id} value={t.id}>
                {t.name}
              </option>
            ))}
          </select>
        </Field>
        <Field label="Payment terms (days)">
          <input className={inputClass} value={terms} onChange={(e) => setTerms(e.target.value)} inputMode="numeric" />
        </Field>
        <Field label="UEN or GST number">
          <input className={inputClass} value={c.taxId} onChange={set("taxId")} />
        </Field>
      </div>
      <div className="mt-3 flex flex-col gap-3">
        <Field label="Mail domains" hint="Mail from any address at these domains is matched to this customer. Leave out gmail.com and other free mail.">
          <input className={inputClass} value={domains} onChange={(e) => setDomains(e.target.value)} placeholder="acme.com.sg" />
        </Field>
        <Field label="Billing address">
          <textarea className={cx(inputClass, "h-16 py-1.5")} value={c.billingAddress} onChange={set("billingAddress")} />
        </Field>
        <Field label="Notes">
          <textarea className={cx(inputClass, "h-14 py-1.5")} value={c.notes} onChange={set("notes")} />
        </Field>
      </div>
      <div className="mt-4 flex items-center gap-2">
        <Button size="sm" onClick={() => save.mutate()} disabled={save.isPending}>
          <Save size={13} /> {customer ? "Save changes" : "Add customer"}
        </Button>
        {customer && <ConfirmButton label="Delete" confirm="Delete for good?" onConfirm={() => del.mutate()} disabled={del.isPending} />}
        {saved && <Notice kind="ok">Saved.</Notice>}
        {save.isError && <Notice kind="error">{save.error.message}</Notice>}
      </div>
    </PanelSection>
  );
}
