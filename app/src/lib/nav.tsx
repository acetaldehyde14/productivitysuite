import { createContext, useContext } from "react";

export type Page = "today" | "inbox" | "needsReply" | "done" | "review" | "inventory" | "customers" | "settings" | "system";

export type Nav = {
  page: Page;
  /** Message open in the reader, if any. */
  messageId: string | null;
  go: (page: Page, messageId?: string | null) => void;
  openPalette: () => void;
};

export const NavContext = createContext<Nav | null>(null);

export function useNav(): Nav {
  const n = useContext(NavContext);
  if (!n) throw new Error("useNav outside NavContext");
  return n;
}
