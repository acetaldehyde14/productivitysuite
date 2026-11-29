/**
 * Shows sanitized mail HTML in a sandboxed frame. The sandbox has no
 * `allow-scripts`, `allow-forms`, `allow-popups` or `allow-same-origin`,
 * and the page inside gets its own content policy that blocks every
 * network load. The backend already stripped scripts and remote images;
 * this is the second wall.
 */
export function MailFrame({ html }: { html: string }) {
  const dark = window.matchMedia?.("(prefers-color-scheme: dark)").matches;

  const doc = `<!doctype html><html><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src data:; style-src 'unsafe-inline'; font-src 'none'; form-action 'none'">
<base target="_blank">
<style>
  html { color-scheme: ${dark ? "dark" : "light"}; }
  body { margin: 0; font: 14px/1.55 ui-sans-serif, system-ui, -apple-system, "Segoe UI", sans-serif;
         color: ${dark ? "#e5e5e7" : "#1d1c1a"}; background: transparent; overflow-wrap: anywhere; }
  img { max-width: 100%; height: auto; }
  table { max-width: 100%; }
  a { color: ${dark ? "#a5a3f7" : "#4b47b8"}; pointer-events: none; }
  blockquote { margin: 0 0 0 .6em; padding-left: .8em; border-left: 2px solid ${dark ? "#333" : "#ddd"}; color: ${dark ? "#aaa" : "#666"}; }
</style></head><body>${html}</body></html>`;

  // Same origin access is off, so the frame cannot be sized to its
  // content. It fills the reader and scrolls on its own.
  return (
    <iframe
      title="Message body"
      sandbox=""
      srcDoc={doc}
      referrerPolicy="no-referrer"
      className="block h-full min-h-[240px] w-full border-0"
    />
  );
}
