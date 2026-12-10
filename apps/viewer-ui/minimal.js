// A session view of the full viewer. The page retains its Document, view, panels and preferences.
import { canvasPath, canvasToolbar, paintCanvasPath } from "./canvas-tools.js";
import { command, setCheck } from "./commands.js";
import { m } from "./i18n.js";
import { showMenuBar } from "./menubar.js";
import { shell } from "./shell.js";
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
  if (shell.solve) {
    extra.push(["solve", m("Solve (F9)"), "M9 1 3 9h4l-1 6 7-9H9z", () => command("solve")]);
  }
  extra.push(["full", m("Full Viewer"), "M2 3h12v10H2zM6 3v10M2 6h12", () => command("toggle-minimal")]);
  toolbar = canvasToolbar("minimal", { persistBackground: true, extra });
  $("canvas").append(crumbs, toolbar);
  window.addEventListener("viewer-level", paintPath);
}

export function setMinimal(on) {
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
