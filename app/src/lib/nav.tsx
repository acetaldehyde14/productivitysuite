import { createContext, useContext } from "react";

export type Page =
  | "today"
  | "inbox"
  | "needsReply"
  | "done"
  | "review"
  | "inventory"
  | "customers"
  | "files"
  | "invoices"
  | "import"
  | "settings"
  | "system";

export type Nav = {
  page: Page;
  /** The open item on that page: a message, product or customer id. */
  selectedId: string | null;
  go: (page: Page, selectedId?: string | null) => void;
  select: (id: string | null) => void;
  openPalette: () => void;
};

export const NavContext = createContext<Nav | null>(null);

export function useNav(): Nav {
  const n = useContext(NavContext);
  if (!n) throw new Error("useNav outside NavContext");
  return n;
}
