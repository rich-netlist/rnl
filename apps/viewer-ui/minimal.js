// A session view of the full viewer. The page retains its Document, view, panels and preferences.
import { canvasPath, canvasToolbar, paintCanvasPath } from "./canvas-tools.js";
import { command, isChecked, setCheck } from "./commands.js";
import { m } from "./i18n.js";
import { showMenuBar } from "./menubar.js";
import { shell } from "./shell.js";
import { doc } from "./state.js";
import { $ } from "./util.js";

let toolbar;
let crumbs;
let menuWasShown = false;

export const isMinimal = () => $("app").classList.contains("minimal");

function paintPath() {
  if (isMinimal()) paintCanvasPath(crumbs, { showRoot: true });
}

function addControls() {
  crumbs = canvasPath("minimal");
  const extra = [];
  if (shell.panel) {
    extra.push(
      ["comment-pen", m("Sketch pen (B)"), "M11.6 2.4a1.4 1.4 0 0 1 2 2L5.5 12.5 2.5 13.5l1-3z M9.8 4.2l2 2", () => command("comment-pen")],
      ["comment-eraser", m("Sketch eraser (X)"), "M6.2 13.2H13.5M4.5 13.2L2.2 10.9a1.4 1.4 0 0 1 0-2L8 3.1a1.4 1.4 0 0 1 2 0l3.2 3.2a1.4 1.4 0 0 1 0 2l-4.9 4.9z M5.5 6.4l4.1 4.1", () => command("comment-eraser")],
    );
  } else {
    if (shell.solve) {
      extra.push(["solve", m("Solve (F9)"), "M9 1 3 9h4l-1 6 7-9H9z", () => command("solve")]);
    }
    extra.push(["full", m("Full Viewer"), "M2 3h12v10H2zM6 3v10M2 6h12", () => command("toggle-minimal")]);
  }
  toolbar = canvasToolbar("minimal", { persistBackground: true, extra });
  if (shell.panel) {
    const syncTools = () => {
      for (const id of ["comment-pen", "comment-eraser"]) {
        const button = toolbar.querySelector(`#minimal-${id}`);
        if (!button) continue;
        button.disabled = !doc;
        button.setAttribute("aria-pressed", String(isChecked(id)));
      }
    };
    window.addEventListener("command-check", syncTools);
    window.addEventListener("document-shown", syncTools);
    window.addEventListener("viewer-level", syncTools);
    syncTools();
    shell.mountPanelControls?.(toolbar);
  }
  $("canvas").append(crumbs, toolbar);
  window.addEventListener("viewer-level", paintPath);
}

export function setMinimal(on) {
  if (!on && shell?.panel) return;
  if (on === isMinimal()) return;
  if (on && !toolbar) addControls();
  const focused = document.activeElement;
  $("app").classList.toggle("minimal", on);
  document.body.classList.toggle("viewer-minimal", on);
  toolbar.hidden = !on;
  if (on) {
    menuWasShown = !$("menubar").hidden;
    if (menuWasShown) showMenuBar(false);
    paintPath();
  } else {
    crumbs.hidden = true;
    if (menuWasShown) showMenuBar(true);
  }
  // Keep keys working if the focused control was in a part of the interface just hidden.
  if (focused !== document.body && !focused?.getClientRects().length) $("canvas").focus({ preventScroll: true });
  shell.setMinimal?.(on);
  setCheck("toggle-minimal", on);
  window.dispatchEvent(new Event("viewer-minimal"));
}
