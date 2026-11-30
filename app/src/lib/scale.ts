// Interface size. "auto" shrinks the whole interface a little when the
// window is smaller than the layout was designed for, which happens on
// small laptops with Windows display scaling at 125% or 150%. A fixed
// size overrides it. The choice is per computer, so it lives here and not
// in the shared settings.
import { getCurrentWebview } from "@tauri-apps/api/webview";

export type ScaleChoice = "auto" | number;

export const SCALE_STEPS = [0.75, 0.8, 0.9, 1, 1.1, 1.25, 1.5];

const KEY = "ui.scale";
// The window size, in logical pixels, the layout is designed for.
const DESIGN_W = 1200;
const DESIGN_H = 700;
// Auto never shrinks below this, so text stays readable.
const AUTO_MIN = 0.8;

let applied = 1;
const listeners = new Set<() => void>();

export function getScaleChoice(): ScaleChoice {
  const v = localStorage.getItem(KEY);
  const n = Number(v);
  return v && v !== "auto" && SCALE_STEPS.includes(n) ? n : "auto";
}

export function setScaleChoice(choice: ScaleChoice) {
  localStorage.setItem(KEY, String(choice));
  applyScale();
}

/** The zoom in use now. */
export function currentScale() {
  return applied;
}

/** Calls `fn` whenever the zoom changes. Returns an unsubscribe. */
export function onScaleChange(fn: () => void): () => void {
  listeners.add(fn);
  return () => {
    listeners.delete(fn);
  };
}

/** The size Auto picks for the current window. */
export function autoScale(): number {
  // innerWidth is in zoomed CSS pixels, so undo the zoom to get the
  // window's real size.
  const w = window.innerWidth * applied;
  const h = window.innerHeight * applied;
  const fit = Math.min(w / DESIGN_W, h / DESIGN_H, 1);
  return Math.max(AUTO_MIN, Math.floor(fit * 20) / 20);
}

function applyScale() {
  const choice = getScaleChoice();
  const target = choice === "auto" ? autoScale() : choice;
  if (Math.abs(target - applied) < 0.001) {
    listeners.forEach((fn) => fn());
    return;
  }
  applied = target;
  getCurrentWebview()
    .setZoom(target)
    .catch(() => {
      // Plain browser during `vite dev`: fall back to CSS zoom.
      document.documentElement.style.zoom = String(target);
    });
  listeners.forEach((fn) => fn());
}

function step(dir: 1 | -1) {
  const i = SCALE_STEPS.findIndex((s) => s >= applied - 0.001);
  const from = i === -1 ? SCALE_STEPS.length - 1 : i;
  const next = SCALE_STEPS[Math.min(SCALE_STEPS.length - 1, Math.max(0, from + dir))];
  setScaleChoice(next);
}

/** Applies the saved size and keeps Auto in step with the window. */
export function initScale() {
  applyScale();
  let frame = 0;
  window.addEventListener("resize", () => {
    if (getScaleChoice() !== "auto") return;
    cancelAnimationFrame(frame);
    frame = requestAnimationFrame(applyScale);
  });
  window.addEventListener("keydown", (e) => {
    if (!(e.ctrlKey || e.metaKey) || e.altKey) return;
    if (e.key === "=" || e.key === "+") step(1);
    else if (e.key === "-" || e.key === "_") step(-1);
    else if (e.key === "0") setScaleChoice("auto");
    else return;
    e.preventDefault();
  });
}
