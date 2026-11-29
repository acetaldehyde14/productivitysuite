import { useState } from "react";
import { Placeholder } from "./pages/Placeholder";
import { SettingsPage } from "./pages/Settings";
import { SystemPage } from "./pages/System";

type Page = "digest" | "mail" | "review" | "inventory" | "customers" | "settings" | "system";

const NAV: { id: Page; label: string }[] = [
  { id: "digest", label: "Digest" },
  { id: "mail", label: "Mail" },
  { id: "review", label: "Review queue" },
  { id: "inventory", label: "Inventory" },
  { id: "customers", label: "Customers" },
  { id: "settings", label: "Settings" },
  { id: "system", label: "System" },
];

export default function App() {
  const [page, setPage] = useState<Page>("digest");

  return (
    <div className="flex h-screen">
      <nav className="flex w-56 shrink-0 flex-col gap-1 border-r border-zinc-200 bg-zinc-50 p-3 dark:border-zinc-800 dark:bg-zinc-900">
        <div className="px-2 pb-3 pt-1 text-sm font-semibold">Productivity Suite</div>
        {NAV.map((n) => (
          <button
            key={n.id}
            onClick={() => setPage(n.id)}
            className={
              "rounded-md px-2 py-1.5 text-left text-sm " +
              (page === n.id
                ? "bg-zinc-200 font-medium dark:bg-zinc-800"
                : "text-zinc-600 hover:bg-zinc-100 dark:text-zinc-400 dark:hover:bg-zinc-800/60")
            }
          >
            {n.label}
          </button>
        ))}
      </nav>
      <main className="flex-1 overflow-y-auto p-8">
        {page === "digest" && (
          <Placeholder title="Digest" phase={1} text="A daily summary of what needs a reply, ranked by priority." />
        )}
        {page === "mail" && (
          <Placeholder title="Mail" phase={1} text="Your IMAP inbox with a safe HTML reader." />
        )}
        {page === "review" && (
          <Placeholder title="Review queue" phase={3} text="AI drafts wait here until you edit and approve them. Nothing sends without you." />
        )}
        {page === "inventory" && (
          <Placeholder title="Inventory" phase={2} text="Products, stock and price rules, imported from your spreadsheets." />
        )}
        {page === "customers" && (
          <Placeholder title="Customers" phase={2} text="Customer records, matched to incoming mail." />
        )}
        {page === "settings" && <SettingsPage />}
        {page === "system" && <SystemPage />}
      </main>
    </div>
  );
}
