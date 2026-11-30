import React from "react";
import ReactDOM from "react-dom/client";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { listen } from "@tauri-apps/api/event";
import "@fontsource-variable/inter";
import App from "./App";
import "./index.css";
import { initScale } from "./lib/scale";

initScale();

const queryClient = new QueryClient({
  defaultOptions: { queries: { refetchOnWindowFocus: false, retry: 1 } },
});

// The backend says what changed after syncs, sorting and digests, so lists
// refresh without polling.
listen<string>("data-changed", (e) => {
  const keys: Record<string, string[][]> = {
    mail: [["messages"], ["message"], ["counts"], ["accounts"]],
    digest: [["digest"]],
    business: [["products"], ["product"], ["customers"], ["customer"], ["businessCounts"], ["tiers"], ["rules"], ["categories"], ["price"], ["search"]],
    index: [["indexRoots"], ["documents"], ["search"]],
    review: [["drafts"], ["draft"], ["questions"], ["reviewCounts"]],
  };
  for (const key of keys[e.payload] ?? [[]]) queryClient.invalidateQueries({ queryKey: key });
}).catch(() => {
  // Not running inside the desktop shell, such as plain `vite dev`.
});

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <QueryClientProvider client={queryClient}>
      <App />
    </QueryClientProvider>
  </React.StrictMode>,
);
