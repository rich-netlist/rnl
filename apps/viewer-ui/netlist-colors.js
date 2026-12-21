// Light and dark netlist palettes that follow the active UI theme while staying independent of the
// drawing's background, plus the drawing's second selection highlight for subcircuit instances.
import { append, m, setAttr, setText, tr } from "./i18n.js";
import { form, inform } from "./dialog.js";
import { resolvedUiTheme } from "./theme.js";
import { load, save } from "./util.js";

export const COLOR_FIELDS = [
  ["component", tr("Component objects (#)"), "#2275E2", "#6CB6FF"],
  ["net", tr("Net objects (&)"), "#A01008", "#FF7B72"],
  ["rnl", tr("RNL region background"), "#E1FEE9", "#1A2E22"],
  ["keyword", tr("RNL keywords"), "#000000", "#F2F4F8"],
  ["definition", tr("Definition objects ($)"), "#2B7800", "#7EE787"],
  ["local", tr("Local objects (%)"), "#4B21E4", "#B392F0"],
  ["string", tr("Strings"), "#895D7C", "#D8A8C8"],
  ["parameter", tr("Parameters and roles"), "#1D4781", "#8CC2FF"],
  ["free", tr("Free text"), "#6B6B6B", "#9A9FA8"],
  ["text", tr("Other text"), "#000000", "#E4E6EB"],
  ["background", tr("Netlist background"), "#FFFFFF", "#1B1C20"],
  ["highlight", tr("Selection highlight"), "#E8590C", "#FF922B"],
  ["subcircuit", tr("Subcircuit selection highlight (drawing)"), "#C2255C", "#C2255C"],
];
export const DEFAULT_COLORS = Object.freeze(Object.fromEntries(COLOR_FIELDS.map(([key, , light]) => [key, light])));
export const DEFAULT_DARK_COLORS = Object.freeze(Object.fromEntries(COLOR_FIELDS.map(([key, , , dark]) => [key, dark])));
export function defaultColorsFor(theme = resolvedUiTheme()) {
  return theme === "dark" ? DEFAULT_DARK_COLORS : DEFAULT_COLORS;
}

const LIGHT_KEY = "netlist-colors";
const DARK_KEY = "netlist-colors-dark";
const keyFor = (theme = resolvedUiTheme()) => (theme === "dark" ? DARK_KEY : LIGHT_KEY);
const hex = value => typeof value === "string" && /^#?[0-9a-f]{6}$/i.test(value.trim())
  ? "#" + value.trim().replace(/^#/, "").toUpperCase() : null;
let current = { ...DEFAULT_COLORS };
let appliedTheme = null;
let manifestOverrides = null;
let hooked = false;
let busy = false;

function normalized(value, theme = resolvedUiTheme()) {
  const defaults = defaultColorsFor(theme);
  return Object.fromEntries(COLOR_FIELDS.map(([key]) => [key, hex(value?.[key]) || defaults[key]]));
}
function savedPalette(theme = resolvedUiTheme()) {
  return normalized(load(keyFor(theme), null), theme);
}
function effectivePalette(theme = resolvedUiTheme()) {
  const base = savedPalette(theme);
  return manifestOverrides ? normalized({ ...base, ...manifestOverrides }, theme) : base;
}
function apply(value, { theme = resolvedUiTheme(), forceInline = false } = {}) {
  current = { ...value };
  appliedTheme = theme;
  const defaults = defaultColorsFor(theme);
  const root = document.documentElement.style;
  for (const [key, color] of Object.entries(current)) {
    if (!forceInline && color === defaults[key]) root.removeProperty(`--netlist-${key}`);
    else root.setProperty(`--netlist-${key}`, color);
  }
  // The drawing's subcircuit colour and its fill; the stylesheet's own when the default is kept.
  if (current.subcircuit === DEFAULT_COLORS.subcircuit) { root.removeProperty("--sub"); root.removeProperty("--sub-fill"); }
  else {
    root.setProperty("--sub", current.subcircuit);
    root.setProperty("--sub-fill", `color-mix(in srgb, ${current.subcircuit} 6%, transparent)`);
  }
  window.dispatchEvent(new Event("highlight-colors"));
}
export function startNetlistColors() {
  if (!hooked) {
    hooked = true;
    window.addEventListener("ui-theme-changed", () => {
      if (!busy) apply(effectivePalette());
    });
  }
  apply(effectivePalette());
}

/** The colour scheme shown, by the names of COLOR_FIELDS. */
export function currentColors() {
  if (!busy && appliedTheme !== resolvedUiTheme()) apply(effectivePalette());
  return { ...current };
}

/** The user's own colour scheme again, as the settings keep it (display.js). */
export function showOwnColors() {
  manifestOverrides = null;
  apply(effectivePalette());
}

/** Show `colors`, some of the scheme's by their names, over the scheme shown, not kept in the settings (display.js). */
export function showColors(colors) {
  manifestOverrides = colors && typeof colors === "object" ? { ...colors } : null;
  apply(effectivePalette());
}

export async function netlistColors() {
  if (busy) return;
  const theme = resolvedUiTheme();
  const storageKey = keyFor(theme);
  const themeDefaults = defaultColorsFor(theme);
  if (appliedTheme !== theme) apply(effectivePalette(theme), { theme });
  busy = true;
  const draft = { ...current }, fields = [];
  apply(draft, { theme, forceInline: true });
  try {
    const rows = document.createElement("div");
    rows.className = "netlist-colors";
    for (const [key, title] of COLOR_FIELDS) {
      const row = document.createElement("div");
      row.className = "netlist-color-row";
      row.dataset.color = key;
      const label = document.createElement("label");
      label.htmlFor = `netlist-color-${key}`;
      setText(label, m(title));
      const text = document.createElement("input");
      text.type = "text";
      text.id = label.htmlFor;
      text.value = draft[key];
      text.maxLength = 7;
      text.spellcheck = false;
      text.autocomplete = "off";
      text.className = "color-hex";
      const picker = document.createElement("input");
      picker.type = "color";
      picker.value = draft[key];
      setAttr(picker, "aria-label", m`${m(title)} color picker`);
      const update = () => {
        const value = hex(text.value);
        text.setCustomValidity(value ? "" : String(m("Enter a six-digit hex color, such as #1A67CC.")));
        text.setAttribute("aria-invalid", String(!value));
        if (value) { draft[key] = value; picker.value = value; apply(draft, { theme, forceInline: true }); }
      };
      text.addEventListener("input", update);
      text.addEventListener("change", () => { update(); if (hex(text.value)) text.value = draft[key]; });
      picker.addEventListener("input", () => { text.value = picker.value.toUpperCase(); update(); });
      picker.addEventListener("change", () => { text.value = picker.value.toUpperCase(); update(); });
      fields.push({ key, text, picker });
      append(row, label, text, picker);
      append(rows, row);
    }
    const reset = document.createElement("button");
    reset.type = "button";
    reset.className = "netlist-colors-reset";
    setText(reset, m("Restore Defaults"));
    reset.addEventListener("click", () => {
      Object.assign(draft, themeDefaults);
      for (const { key, text, picker } of fields) {
        text.value = picker.value = draft[key];
        text.setCustomValidity(""); text.setAttribute("aria-invalid", "false");
      }
      apply(draft, { theme, forceInline: true });
    });
    const result = await form({
      title: m("Color Scheme"),
      text: m("Preview changes immediately. Save keeps them; Cancel restores the previous scheme."),
      parts: [rows], footer: [reset], focus: fields[0].text, action: "Save", wide: true,
      answer: () => {
        const invalid = fields.find(({ text }) => !hex(text.value));
        if (invalid) { invalid.text.reportValidity(); invalid.text.focus(); return undefined; }
        return { ...draft };
      },
    });
    if (!result) { apply(effectivePalette()); return; }
    try {
      await save(storageKey, result);
      if (JSON.stringify(normalized(load(storageKey, null), theme)) !== JSON.stringify(result)) throw new Error(String(m("Settings storage is unavailable.")));
      manifestOverrides = null;
      apply(resolvedUiTheme() === theme ? result : effectivePalette());
    } catch (error) {
      apply(effectivePalette());
      await inform({ title: m("Color Scheme"), paragraphs: [m`Could not save color scheme: ${error.message || error}`] });
    }
  } finally {
    busy = false;
    if (appliedTheme !== resolvedUiTheme()) apply(effectivePalette());
  }
}
