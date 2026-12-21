// Independent Viewer UI theme (system / light / dark), strictly decoupled from the drawing background.
import { setCheck } from "./commands.js";
import { save } from "./util.js";

export const UI_THEMES = ["system", "light", "dark"];

const mediaDark = typeof matchMedia === "function" ? matchMedia("(prefers-color-scheme: dark)") : null;
let mode = "system";

/** Normalize any stored or caller-supplied UI theme preference. */
export function normalizeUiTheme(value) {
  return value === "light" || value === "dark" || value === "system" ? value : "system";
}

/** The configured UI theme preference: "system", "light", or "dark". */
export const uiTheme = () => mode;

/** The resolved concrete UI theme currently in effect: "light" or "dark". */
export function resolvedUiTheme() {
  if (mode === "light" || mode === "dark") return mode;
  return mediaDark?.matches ? "dark" : "light";
}

/** Whether the outer Viewer UI is currently rendered in dark mode. */
export const isDarkUi = () => resolvedUiTheme() === "dark";

function applyResolvedTheme() {
  const effective = resolvedUiTheme();
  if (typeof document !== "undefined" && document.documentElement) {
    if (mode === "system") delete document.documentElement.dataset.theme;
    else document.documentElement.dataset.theme = mode;
  }
  globalThis.dispatchEvent?.(new CustomEvent("ui-theme-changed", { detail: { mode, theme: effective } }));
}

/** Apply a UI theme preference ("system" | "light" | "dark") without affecting the canvas background. */
export function setUiTheme(next, { persist = true } = {}) {
  mode = normalizeUiTheme(next);
  if (persist && !(typeof document !== "undefined" && document.body?.classList.contains("embed"))) {
    save("ui-theme", mode);
  }
  setCheck("theme-system", mode === "system");
  setCheck("theme-light", mode === "light");
  setCheck("theme-dark", mode === "dark");
  applyResolvedTheme();
  return mode;
}

mediaDark?.addEventListener("change", () => {
  if (mode === "system") applyResolvedTheme();
});
