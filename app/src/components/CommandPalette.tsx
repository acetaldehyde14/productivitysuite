import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Boxes,
  CheckCheck,
  CornerDownLeft,
  FileSpreadsheet,
  FileText,
  FolderSearch,
  Receipt,
  Inbox,
  Mail,
  Package,
  RefreshCw,
  Reply,
  Search,
  Settings,
  Sparkles,
  Sun,
  Terminal,
  User,
  Users,
} from "lucide-react";
import { api, unwrap } from "../api";
import { money, qty, senderName, shortDate } from "../lib/format";
import { useNav, type Page } from "../lib/nav";
import { cx, Kbd } from "./ui";

type Item = { id: string; group: string; label: string; hint?: string; icon: ReactNode; run: () => void };

/** Search mail, jump to a page or run an action, from the keyboard. */
export function CommandPalette({ onClose }: { onClose: () => void }) {
  const nav = useNav();
  const qc = useQueryClient();
  const [q, setQ] = useState("");
  const [active, setActive] = useState(0);
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => input.current?.focus(), []);

  const search = q.trim();
  const results = useQuery({
    queryKey: ["palette", search],
    queryFn: () => unwrap(api.listMessages({ view: "inbox", category: null, search, limit: 6, offset: 0 })),
    enabled: search.length >= 2,
  });
  const business = useQuery({
    queryKey: ["search", search, "palette"],
    queryFn: () => unwrap(api.searchAll(search, 4)),
    enabled: search.length >= 2,
  });
  const openDoc = useMutation({ mutationFn: (id: string) => unwrap(api.openDocument(id)) });

  const sync = useMutation({ mutationFn: () => unwrap(api.syncNow()) });
  const digest = useMutation({
    mutationFn: () => unwrap(api.rebuildDigest()),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["digest"] }),
  });

  const items = useMemo(() => {
    const go = (page: Page) => () => nav.go(page);
    const all: Item[] = [
      { id: "today", group: "Go to", label: "Today", icon: <Sun size={15} />, run: go("today") },
      { id: "inbox", group: "Go to", label: "Inbox", icon: <Inbox size={15} />, run: go("inbox") },
      { id: "reply", group: "Go to", label: "Needs reply", icon: <Reply size={15} />, run: go("needsReply") },
      { id: "done", group: "Go to", label: "Done", icon: <CheckCheck size={15} />, run: go("done") },
      { id: "inventory", group: "Go to", label: "Inventory", icon: <Boxes size={15} />, run: go("inventory") },
      { id: "customers", group: "Go to", label: "Customers", icon: <Users size={15} />, run: go("customers") },
      { id: "invoices", group: "Go to", label: "Invoices and quotes", icon: <Receipt size={15} />, run: go("invoices") },
      { id: "files", group: "Go to", label: "Files and search", icon: <FolderSearch size={15} />, run: go("files") },
      { id: "settings", group: "Go to", label: "Settings", icon: <Settings size={15} />, run: go("settings") },
      { id: "system", group: "Go to", label: "System", icon: <Terminal size={15} />, run: go("system") },
      { id: "sync", group: "Actions", label: "Check for new mail", icon: <RefreshCw size={15} />, run: () => sync.mutate() },
      { id: "digest", group: "Actions", label: "Rebuild today's digest", icon: <Sparkles size={15} />, run: () => digest.mutate() },
      { id: "import", group: "Actions", label: "Import a spreadsheet", icon: <FileSpreadsheet size={15} />, run: go("import") },
    ];
    const needle = search.toLowerCase();
    const filtered = needle ? all.filter((i) => i.label.toLowerCase().includes(needle)) : all;
    const mail: Item[] = (results.data ?? []).map((m) => ({
      id: `m:${m.id}`,
      group: "Mail",
      label: m.subject,
      hint: `${senderName(m.from)} · ${shortDate(m.date)}`,
      icon: <Mail size={15} />,
      run: () => nav.go(m.handled ? "done" : "inbox", m.id),
    }));
    const b = business.data;
    const products: Item[] = (b?.products ?? []).map((p) => ({
      id: `p:${p.id}`,
      group: "Products",
      label: `${p.sku}  ${p.name}`,
      hint: `${money(p.priceCents)} · ${qty(p.available)} ${p.unit}`,
      icon: <Package size={15} />,
      run: () => nav.go("inventory", p.id),
    }));
    const customers: Item[] = (b?.customers ?? []).map((c) => ({
      id: `c:${c.id}`,
      group: "Customers",
      label: c.company || c.name,
      hint: c.email,
      icon: <User size={15} />,
      run: () => nav.go("customers", c.id),
    }));
    const files: Item[] = (b?.files ?? []).map((f) => ({
      id: `f:${f.chunkId}`,
      group: "Files",
      label: f.name,
      hint: f.page != null ? `page ${f.page}` : f.relPath,
      icon: <FileText size={15} />,
      run: () => openDoc.mutate(f.documentId),
    }));
    return [...products, ...customers, ...mail, ...files, ...filtered];
  }, [search, results.data, business.data, nav, sync, digest, openDoc]);

  useEffect(() => setActive(0), [search, items.length]);

  const choose = (i: Item | undefined) => {
    if (!i) return;
    i.run();
    onClose();
  };

  const onKey = (e: React.KeyboardEvent) => {
    if (e.key === "Escape") onClose();
    else if (e.key === "ArrowDown") {
      e.preventDefault();
      setActive((a) => Math.min(items.length - 1, a + 1));
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      setActive((a) => Math.max(0, a - 1));
    } else if (e.key === "Enter") {
      e.preventDefault();
      choose(items[active]);
    }
  };

  let lastGroup = "";
  return (
    <div className="fixed inset-0 z-50 flex items-start justify-center bg-black/20 pt-[14vh] dark:bg-black/50" onMouseDown={onClose}>
      <div
        role="dialog"
        aria-label="Command palette"
        className="w-[560px] max-w-[92vw] overflow-hidden rounded-xl border border-line bg-panel shadow-pop"
        onMouseDown={(e) => e.stopPropagation()}
        onKeyDown={onKey}
      >
        <div className="flex items-center gap-2.5 border-b border-line px-4">
          <Search size={16} className="text-muted" />
          <input
            ref={input}
            value={q}
            onChange={(e) => setQ(e.target.value)}
            placeholder="Search mail, products, customers and files, or type a command"
            className="h-12 flex-1 bg-transparent text-[14px] outline-none placeholder:text-muted"
            aria-label="Search"
          />
          <Kbd>Esc</Kbd>
        </div>
        <div className="max-h-[50vh] overflow-y-auto p-1.5" role="listbox">
          {items.length === 0 && <div className="px-3 py-6 text-center text-muted">No matches.</div>}
          {items.map((it, i) => {
            const header = it.group !== lastGroup ? it.group : null;
            lastGroup = it.group;
            return (
              <div key={it.id}>
                {header && <div className="px-2.5 pb-1 pt-2 text-[11px] font-medium text-muted">{header}</div>}
                <button
                  role="option"
                  aria-selected={i === active}
                  onMouseEnter={() => setActive(i)}
                  onClick={() => choose(it)}
                  className={cx(
                    "flex h-9 w-full items-center gap-3 rounded-md px-2.5 text-left",
                    i === active ? "bg-hover text-ink" : "text-ink-2",
                  )}
                >
                  <span className="text-muted">{it.icon}</span>
                  <span className="min-w-0 flex-1 truncate">{it.label}</span>
                  {it.hint && <span className="shrink-0 text-xs text-muted">{it.hint}</span>}
                  {i === active && <CornerDownLeft size={13} className="shrink-0 text-muted" />}
                </button>
              </div>
            );
          })}
        </div>
      </div>
    </div>
  );
}
