import { useCallback, useEffect, useMemo, useState, type ReactNode } from "react";
import { useQuery } from "@tanstack/react-query";
import {
  Boxes,
  CheckCheck,
  FileCheck2,
  FolderSearch,
  Receipt,
  Inbox,
  Reply,
  Search,
  Settings as SettingsIcon,
  Sun,
  Terminal,
  Users,
} from "lucide-react";
import { api, unwrap } from "./api";
import { CommandPalette } from "./components/CommandPalette";
import { cx, Kbd } from "./components/ui";
import { ago, mod } from "./lib/format";
import { NavContext, useNav, type Nav, type Page } from "./lib/nav";
import { CustomersPage } from "./pages/Customers";
import { FilesPage } from "./pages/Files";
import { InvoicesPage } from "./pages/Invoices";
import { ImportPage } from "./pages/Import";
import { InboxPage } from "./pages/Inbox";
import { InventoryPage } from "./pages/Inventory";
import { ReviewPage } from "./pages/Review";
import { SettingsPage } from "./pages/Settings";
import { SystemPage } from "./pages/System";
import { TodayPage } from "./pages/Today";

export default function App() {
  const [page, setPage] = useState<Page>("today");
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [palette, setPalette] = useState(false);

  const go = useCallback((p: Page, id: string | null = null) => {
    setPage(p);
    setSelectedId(id);
  }, []);
  const nav: Nav = useMemo(
    () => ({ page, selectedId, go, select: setSelectedId, openPalette: () => setPalette(true) }),
    [page, selectedId, go],
  );

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        setPalette((v) => !v);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  return (
    <NavContext.Provider value={nav}>
      <div className="flex h-screen overflow-hidden">
        <Sidebar />
        <main className="flex min-w-0 flex-1 flex-col bg-panel">
          {page === "today" && <TodayPage />}
          {(page === "inbox" || page === "needsReply" || page === "done") && (
            <InboxPage key={page} view={page} selectedId={selectedId} onSelect={(id) => setSelectedId(id)} />
          )}
          {page === "review" && <ReviewPage />}
          {page === "inventory" && <InventoryPage />}
          {page === "customers" && <CustomersPage />}
          {page === "files" && <FilesPage />}
          {page === "invoices" && <InvoicesPage />}
          {page === "import" && <ImportPage />}
          {page === "settings" && <SettingsPage />}
          {page === "system" && <SystemPage />}
        </main>
      </div>
      {palette && <CommandPalette onClose={() => setPalette(false)} />}
    </NavContext.Provider>
  );
}

function Sidebar() {
  const settings = useQuery({ queryKey: ["settings"], queryFn: () => unwrap(api.getSettings()) });
  const counts = useQuery({ queryKey: ["counts"], queryFn: () => unwrap(api.mailCounts()), refetchInterval: 60_000 });
  const accounts = useQuery({ queryKey: ["accounts"], queryFn: () => unwrap(api.listAccounts()), refetchInterval: 60_000 });
  const business = useQuery({ queryKey: ["businessCounts"], queryFn: () => unwrap(api.businessCounts()) });
  const review = useQuery({ queryKey: ["reviewCounts"], queryFn: () => unwrap(api.reviewCounts()), refetchInterval: 60_000 });
  const name = settings.data?.businessName || "Your business";
  const lastSync = Math.max(0, ...(accounts.data ?? []).map((a) => a.lastSyncAt ?? 0));
  const syncError = accounts.data?.find((a) => a.lastError)?.lastError;
  const { openPalette } = useNav();

  return (
    <nav className="flex w-60 shrink-0 flex-col border-r border-line bg-sunken">
      <div className="flex items-center gap-2.5 px-4 pb-2 pt-4">
        <span className="flex h-6 w-6 items-center justify-center rounded-md bg-accent text-[11px] font-bold text-accent-ink">
          {name.slice(0, 1).toUpperCase()}
        </span>
        <span className="truncate font-semibold">{name}</span>
      </div>

      <button
        onClick={openPalette}
        className="mx-3 mb-3 mt-1 flex h-8 items-center gap-2 rounded-md border border-line bg-panel px-2.5 text-muted hover:text-ink-2"
      >
        <Search size={14} />
        <span className="flex-1 text-left">Search or jump to</span>
        <Kbd>{mod}</Kbd>
        <Kbd>K</Kbd>
      </button>

      <div className="flex flex-col gap-px px-2">
        <NavItem page="today" icon={<Sun size={15} />} label="Today" />
        <NavItem page="inbox" icon={<Inbox size={15} />} label="Inbox" count={counts.data?.unread} />
        <NavItem page="needsReply" icon={<Reply size={15} />} label="Needs reply" count={counts.data?.needsReply} strong />
        <NavItem page="done" icon={<CheckCheck size={15} />} label="Done" />
      </div>

      <div className="mt-5 px-4 pb-1 text-[11px] font-medium uppercase tracking-wide text-muted">Business</div>
      <div className="flex flex-col gap-px px-2">
        <NavItem page="review" icon={<FileCheck2 size={15} />} label="Review" count={(review.data?.drafts ?? 0) + (review.data?.openQuestions ?? 0)} strong />
        <NavItem page="inventory" icon={<Boxes size={15} />} label="Inventory" count={business.data?.products} />
        <NavItem page="customers" icon={<Users size={15} />} label="Customers" count={business.data?.customers} />
        <NavItem page="invoices" icon={<Receipt size={15} />} label="Invoices" />
        <NavItem page="files" icon={<FolderSearch size={15} />} label="Files" />
      </div>

      <div className="mt-auto flex flex-col gap-px px-2 pb-2">
        <NavItem page="settings" icon={<SettingsIcon size={15} />} label="Settings" />
        <NavItem page="system" icon={<Terminal size={15} />} label="System" />
      </div>
      <div className="border-t border-line px-4 py-2.5 text-[11px] text-muted">
        {syncError ? (
          <span className="text-danger" title={syncError}>
            Sync problem. See Settings.
          </span>
        ) : lastSync > 0 ? (
          <>Synced {ago(lastSync)}</>
        ) : accounts.data?.length ? (
          <>Waiting for first sync</>
        ) : (
          <>No mail account yet</>
        )}
      </div>
    </nav>
  );
}

function NavItem({
  page,
  icon,
  label,
  count,
  strong,
  soon,
}: {
  page: Page;
  icon: ReactNode;
  label: string;
  count?: number;
  strong?: boolean;
  soon?: boolean;
}) {
  const nav = useNav();
  const active = nav.page === page || (page === "inventory" && nav.page === "import");
  return (
    <button
      onClick={() => nav.go(page)}
      aria-current={active ? "page" : undefined}
      className={cx(
        "flex h-7 items-center gap-2.5 rounded-md px-2 text-left",
        active ? "bg-panel font-medium text-ink shadow-[0_0_0_1px_var(--c-line)]" : "text-ink-2 hover:bg-hover hover:text-ink",
      )}
    >
      <span className={active ? "text-accent" : "text-muted"}>{icon}</span>
      <span className="flex-1 truncate">{label}</span>
      {soon && <span className="text-[10px] text-muted">Soon</span>}
      {!!count && (
        <span className={cx("text-[11px] tabular-nums", strong ? "font-semibold text-accent" : "text-muted")}>{count}</span>
      )}
    </button>
  );
}
