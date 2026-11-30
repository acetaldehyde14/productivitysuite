import { useEffect, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { open } from "@tauri-apps/plugin-dialog";
import { AlertTriangle, Boxes, ChevronRight, ExternalLink, FileText, FolderPlus, FolderSearch, HardDrive, RefreshCw, Users } from "lucide-react";
import { api, unwrap, type IndexRoot } from "../api";
import { Badge, Button, ConfirmButton, cx, Empty, Notice, Spinner, TopBar } from "../components/ui";
import { ago, bytes, money, qty } from "../lib/format";
import { useNav } from "../lib/nav";

/** Waits until typing pauses before searching. */
function useDebounced<T>(value: T, ms = 220): T {
  const [v, setV] = useState(value);
  useEffect(() => {
    const t = setTimeout(() => setV(value), ms);
    return () => clearTimeout(t);
  }, [value, ms]);
  return v;
}

export function FilesPage() {
  const qc = useQueryClient();
  const roots = useQuery({ queryKey: ["indexRoots"], queryFn: () => unwrap(api.listIndexRoots()), refetchInterval: 5000 });
  const add = useMutation({
    mutationFn: (p: string) => unwrap(api.addIndexRoot(p)),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["indexRoots"] }),
  });
  const rescan = useMutation({ mutationFn: () => unwrap(api.rescanIndex()) });
  const pick = async () => {
    const chosen = await open({ directory: true, multiple: false });
    if (typeof chosen === "string") add.mutate(chosen);
  };

  return (
    <>
      <TopBar title="Files and search">
        <Button variant="ghost" size="sm" onClick={() => rescan.mutate()} disabled={rescan.isPending || !roots.data?.length}>
          <RefreshCw size={13} className={rescan.isPending ? "animate-spin" : ""} /> Rescan
        </Button>
        <DrivePicker onPick={(p) => add.mutate(p)} indexed={(roots.data ?? []).map((r) => r.path)} disabled={add.isPending} />
        <Button size="sm" onClick={pick} disabled={add.isPending}>
          <FolderPlus size={13} /> Add a folder
        </Button>
      </TopBar>
      <div className="flex min-h-0 flex-1">
        <div className="flex min-w-0 flex-1 flex-col overflow-y-auto">
          <SearchPanel />
        </div>
        <aside className="w-[380px] shrink-0 overflow-y-auto border-l border-line">
          <div className="border-b border-line-soft px-5 py-3">
            <h3 className="text-[11px] font-semibold uppercase tracking-wide text-muted">Indexed folders</h3>
            <p className="mt-1 text-xs text-muted">
              PDF, Word, Excel, CSV and text files are read on this laptop. Their text never leaves it for search. The app checks for changes every 10
              minutes.
            </p>
          </div>
          {add.isError && <div className="px-5 pt-3"><Notice kind="error">{add.error.message}</Notice></div>}
          {roots.data?.length === 0 && (
            <Empty icon={<FolderSearch size={22} />} title="No folders yet">
              Add the folders that hold price sheets, past quotes, spec sheets and terms, or a whole drive. Program and system folders are skipped.
            </Empty>
          )}
          {(roots.data ?? []).map((r) => (
            <RootRow key={r.id} root={r} />
          ))}
        </aside>
      </div>
    </>
  );
}

function RootRow({ root }: { root: IndexRoot }) {
  const qc = useQueryClient();
  const [open, setOpen] = useState(false);
  const docs = useQuery({ queryKey: ["documents", root.id], queryFn: () => unwrap(api.listDocuments(root.id)), enabled: open });
  const remove = useMutation({
    mutationFn: () => unwrap(api.removeIndexRoot(root.id)),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["indexRoots"] }),
  });
  const openDoc = useMutation({ mutationFn: (id: string) => unwrap(api.openDocument(id)) });
  const name = root.path.split(/[\\/]/).filter(Boolean).pop() ?? root.path;
  return (
    <div className="border-b border-line-soft px-5 py-3">
      <div className="flex items-center gap-2">
        <button onClick={() => setOpen(!open)} className="flex min-w-0 flex-1 items-center gap-1.5 text-left" aria-expanded={open}>
          <ChevronRight size={13} className={cx("shrink-0 text-muted transition-transform", open && "rotate-90")} />
          <span className="truncate font-medium">{name}</span>
        </button>
        <ConfirmButton label="Remove" confirm="Stop indexing?" onConfirm={() => remove.mutate()} />
      </div>
      <div className="mt-0.5 truncate pl-5 text-[11px] text-muted" title={root.path}>
        {root.path}
      </div>
      <div className="mt-1.5 flex flex-wrap items-center gap-2 pl-5 text-xs text-ink-2">
        <span>{qty(root.documents)} files</span>
        <span className="text-muted">·</span>
        <span>{qty(root.chunks)} passages</span>
        {root.errors > 0 && <Badge tone="warn">{root.errors} unreadable</Badge>}
        <span className="ml-auto text-[11px] text-muted">{root.lastScanAt ? `Scanned ${ago(root.lastScanAt)}` : <span className="inline-flex items-center gap-1"><Spinner /> Scanning</span>}</span>
      </div>
      {root.lastError && (
        <div className="mt-1.5 flex items-center gap-1.5 pl-5 text-xs text-danger">
          <AlertTriangle size={12} /> {root.lastError}
        </div>
      )}
      {open && (
        <div className="mt-2 flex flex-col pl-5">
          {docs.isLoading && <Spinner />}
          {docs.data?.length === 0 && <p className="text-xs text-muted">No readable files found.</p>}
          {(docs.data ?? []).map((d) => (
            <button
              key={d.id}
              onClick={() => openDoc.mutate(d.id)}
              title={d.error ?? `Open ${d.relPath}`}
              className="-mx-1.5 flex h-7 items-center gap-2 rounded px-1.5 text-left text-xs hover:bg-hover"
            >
              <FileText size={12} className={d.status === "error" ? "text-warn" : "text-muted"} />
              <span className="min-w-0 flex-1 truncate">{d.relPath}</span>
              <span className="shrink-0 text-[11px] text-muted">{d.status === "error" ? "Unreadable" : d.status === "empty" ? "No text" : bytes(d.size)}</span>
            </button>
          ))}
          {openDoc.isError && <Notice kind="error">{openDoc.error.message}</Notice>}
        </div>
      )}
    </div>
  );
}

function SearchPanel() {
  const nav = useNav();
  const [text, setText] = useState("");
  const q = useDebounced(text.trim());
  const results = useQuery({
    queryKey: ["search", q],
    queryFn: () => unwrap(api.searchAll(q, 10)),
    enabled: q.length >= 2,
    placeholderData: (prev) => prev,
  });
  const openDoc = useMutation({ mutationFn: (id: string) => unwrap(api.openDocument(id)) });
  const r = q.length >= 2 ? results.data : undefined;
  const nothing = r && r.products.length + r.customers.length + r.files.length === 0;

  return (
    <div className="mx-auto w-full max-w-[760px] px-8 py-8">
      <div className="flex h-11 items-center gap-2.5 rounded-xl border border-line bg-panel px-4 shadow-[0_1px_2px_rgb(0_0_0/0.04)] focus-within:border-accent">
        <FolderSearch size={16} className="text-muted" />
        <input
          autoFocus
          value={text}
          onChange={(e) => setText(e.target.value)}
          placeholder="Search products, customers and files. Try “stainless M8 bolt” or “delivery terms”"
          className="flex-1 bg-transparent text-[14px] outline-none placeholder:text-muted"
          aria-label="Search"
        />
        {results.isFetching && <Spinner />}
      </div>
      <p className="mt-2 text-xs text-muted">Matches words and close spellings. Prices and stock shown here come from your inventory, not from files.</p>

      {nothing && <Empty title="Nothing found">Try fewer or different words.</Empty>}

      {r && r.products.length > 0 && (
        <Group title="Products" icon={<Boxes size={13} />}>
          {r.products.map((p) => (
            <button key={p.id} onClick={() => nav.go("inventory", p.id)} className="flex h-10 w-full items-center gap-3 rounded-md px-3 text-left hover:bg-hover">
              <span className="w-36 shrink-0 truncate font-mono text-xs text-ink-2">{p.sku}</span>
              <span className="min-w-0 flex-1 truncate">{p.name}</span>
              <span className="shrink-0 tabular-nums">{money(p.priceCents)}</span>
              <span className={cx("w-20 shrink-0 text-right text-xs tabular-nums", p.available <= 0 ? "text-danger" : "text-muted")}>
                {qty(p.available)} {p.unit}
              </span>
            </button>
          ))}
        </Group>
      )}

      {r && r.customers.length > 0 && (
        <Group title="Customers" icon={<Users size={13} />}>
          {r.customers.map((c) => (
            <button key={c.id} onClick={() => nav.go("customers", c.id)} className="flex h-10 w-full items-center gap-3 rounded-md px-3 text-left hover:bg-hover">
              <span className="min-w-0 flex-1 truncate font-medium">{c.company || c.name}</span>
              <span className="truncate text-xs text-muted">{c.email}</span>
              {c.tierName && <Badge tone="accent">{c.tierName}</Badge>}
            </button>
          ))}
        </Group>
      )}

      {r && r.files.length > 0 && (
        <Group title="Files" icon={<FileText size={13} />}>
          {r.files.map((f) => (
            <button key={f.chunkId} onClick={() => openDoc.mutate(f.documentId)} className="group w-full rounded-md px-3 py-2.5 text-left hover:bg-hover">
              <div className="flex items-center gap-2">
                <span className="truncate font-medium">{f.name}</span>
                {f.page != null && <span className="text-[11px] text-muted">page {f.page}</span>}
                <ExternalLink size={12} className="ml-auto shrink-0 text-muted opacity-0 group-hover:opacity-100" />
              </div>
              <p className="mt-0.5 line-clamp-2 text-xs leading-relaxed text-ink-2">{f.snippet}</p>
              <p className="mt-0.5 truncate text-[11px] text-muted">{f.relPath}</p>
            </button>
          ))}
          {openDoc.isError && <Notice kind="error">{openDoc.error.message}</Notice>}
        </Group>
      )}
    </div>
  );
}

function Group({ title, icon, children }: { title: string; icon: React.ReactNode; children: React.ReactNode }) {
  return (
    <section className="mt-6">
      <h3 className="mb-1 flex items-center gap-1.5 px-3 text-[11px] font-semibold uppercase tracking-wide text-muted">
        {icon} {title}
      </h3>
      <div className="flex flex-col">{children}</div>
    </section>
  );
}

/** Adds a whole drive, or the home folder, in one click. */
function DrivePicker({ onPick, indexed, disabled }: { onPick: (path: string) => void; indexed: string[]; disabled: boolean }) {
  const [open, setOpen] = useState(false);
  const drives = useQuery({ queryKey: ["drives"], queryFn: () => unwrap(api.listDrives()), enabled: open });
  const norm = (p: string) => p.replace(/[\\/]+$/, "").toLowerCase();
  const have = new Set(indexed.map(norm));
  return (
    <div className="relative">
      <Button variant="secondary" size="sm" onClick={() => setOpen((v) => !v)} disabled={disabled} aria-expanded={open}>
        <HardDrive size={13} /> Add a drive
      </Button>
      {open && (
        <div className="absolute right-0 top-8 z-20 w-72 rounded-lg border border-line bg-panel p-1 shadow-lg" onMouseLeave={() => setOpen(false)}>
          {drives.isLoading && <div className="p-2"><Spinner /></div>}
          {drives.data?.length === 0 && <p className="p-2 text-xs text-muted">No drives found.</p>}
          {(drives.data ?? []).map((d) => {
            const added = have.has(norm(d.path));
            return (
              <button
                key={d.path}
                disabled={added}
                onClick={() => {
                  onPick(d.path);
                  setOpen(false);
                }}
                className="flex w-full items-center gap-2 rounded-md px-2 py-1.5 text-left hover:bg-hover disabled:opacity-50"
              >
                <HardDrive size={13} className="shrink-0 text-muted" />
                <span className="font-medium">{d.label}</span>
                <span className="min-w-0 flex-1 truncate text-xs text-muted">{d.path}</span>
                {added && <span className="text-[11px] text-muted">Added</span>}
              </button>
            );
          })}
          <p className="border-t border-line-soft px-2 pb-1 pt-2 text-[11px] leading-snug text-muted">
            A whole drive takes a while the first time. Windows, program and app data folders are skipped.
          </p>
        </div>
      )}
    </div>
  );
}
