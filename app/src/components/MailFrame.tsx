import { useEffect, useRef, useState } from "react";

/**
 * Shows sanitized mail HTML in a sandboxed frame.
 *
 * The sandbox allows same origin access but never scripts, forms or
 * popups: nothing in the mail can run. Same origin lets this component
 * size the frame to the mail's full height and catch link clicks, which
 * the app then opens in the browser after checking them in Rust.
 * Never add `allow-scripts` next to `allow-same-origin`: together they
 * would let mail script reach the app.
 *
 * The page inside also gets its own content policy. It blocks every
 * network load except remote pictures, and those only when allowed. The
 * backend already stripped scripts, frames and styles that load things;
 * this is the second wall.
 *
 * Mail is shown on white paper, like most mail clients do, because HTML
 * mail is written for a white background.
 */
export function MailFrame({
  html,
  remoteImages,
  onLink,
  onHover,
}: {
  html: string;
  remoteImages: boolean;
  onLink: (url: string) => void;
  onHover: (url: string | null) => void;
}) {
  const ref = useRef<HTMLIFrameElement>(null);
  const [height, setHeight] = useState(200);
  // Handlers change every render; the frame listeners read the latest.
  const handlers = useRef({ onLink, onHover });
  handlers.current = { onLink, onHover };

  const img = remoteImages ? "data: https: http:" : "data:";
  const doc = `<!doctype html><html><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src ${img}; style-src 'unsafe-inline'; font-src 'none'; form-action 'none'; base-uri 'none'">
<style>
  html { color-scheme: light; overflow-y: hidden; overflow-x: auto; }
  body { margin: 0; padding: 20px 24px; font: 14px/1.55 "Segoe UI", ui-sans-serif, system-ui, -apple-system, sans-serif;
         color: #1d1c1a; background: #ffffff; overflow-wrap: anywhere; }
  img { max-width: 100%; height: auto; }
  a { color: #0f6cbd; cursor: pointer; }
  blockquote { margin: 0 0 0 .6em; padding-left: .8em; border-left: 2px solid #ddd; color: #666; }
</style></head><body>${html}</body></html>`;

  useEffect(() => {
    const frame = ref.current;
    if (!frame) return;
    let observer: ResizeObserver | null = null;

    const wire = () => {
      const d = frame.contentDocument;
      if (!d?.body) return;
      const fit = () => setHeight(Math.max(120, d.documentElement.scrollHeight));
      fit();
      observer?.disconnect();
      observer = new ResizeObserver(fit);
      observer.observe(d.body);

      const linkOf = (e: Event) => (e.target as Element | null)?.closest?.("a[href]") as HTMLAnchorElement | null;
      d.addEventListener(
        "click",
        (e) => {
          const a = linkOf(e);
          // Never let the frame navigate. Links go through the app.
          if (!a) return;
          e.preventDefault();
          handlers.current.onLink(a.href);
        },
        true,
      );
      d.addEventListener("mouseover", (e) => handlers.current.onHover(linkOf(e)?.href ?? null));
      d.addEventListener("mouseleave", () => handlers.current.onHover(null));
    };

    frame.addEventListener("load", wire);
    return () => {
      frame.removeEventListener("load", wire);
      observer?.disconnect();
    };
  }, [doc]);

  return (
    <iframe
      ref={ref}
      title="Message body"
      sandbox="allow-same-origin"
      srcDoc={doc}
      referrerPolicy="no-referrer"
      style={{ height }}
      className="block w-full rounded-md border border-line bg-white"
    />
  );
}
