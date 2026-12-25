import { append, m, setAttr, setText, tr } from "./i18n.js";
// Desktop runtime loopback bridge UI: File > Connect Agent..., statusbar pill (#agent-bridge-pill),
// and the private modal dialog that starts, stops, and rotates the local controlled bridge.

import { ensureControl, stopControl } from "./agent-api.js";
import { modal, showPanel } from "./dialog.js";
import { shell } from "./shell.js";
import { $ } from "./util.js";

const STOPPED = Object.freeze({ running: false, port: null, url: null, token: null });
const COPIED_MS = 1500;

let currentStatus = STOPPED;
let pendingAction = null;
let opening = false;
let initialized = false;

function runBridgeAction(task) {
  const action = (async () => {
    try {
      await task();
    } finally {
      if (pendingAction === action) pendingAction = null;
    }
  })();
  pendingAction = action;
  return action;
}

function normalizeStatus(status) {
  if (!status || status.running !== true || !Number.isInteger(status.port) || !status.url || !status.token) {
    return STOPPED;
  }
  return {
    running: true,
    port: status.port,
    url: String(status.url),
    token: String(status.token),
  };
}

function errorMessage(error) {
  return error instanceof Error ? error.message : String(error ?? "");
}

function syncPill(status) {
  currentStatus = normalizeStatus(status);
  const pill = $("agent-bridge-pill");
  const label = $("agent-bridge-pill-text");
  if (!pill || !label) return;
  const running = currentStatus.running;
  pill.hidden = !running;
  if (running) {
    setText(label, m`Agent: ${currentStatus.port}`);
    setAttr(pill, "title", m`Local controlled bridge running on port ${currentStatus.port}. Click to manage.`);
    setAttr(pill, "aria-label", m`Connect Agent: running on port ${currentStatus.port}`);
  } else {
    setText(label, "");
    setAttr(pill, "title", null);
    setAttr(pill, "aria-label", null);
  }
}

function cliCommand(status) {
  return `rnl-viewer --control ${status.url} --token ${status.token} --state`;
}

function buildAgentPrompt(status) {
  const { url, token } = status;
  const healthUrl = `${url}/health`;
  const resultUrl = `${url}/result?id=<ID>`;
  return [
    String(m("RNL Viewer desktop window local controlled bridge:")),
    String(m`Listen address: ${url}`),
    String(m`Access key: ${token}`),
    "",
    String(m("CLI commands (or set RNL_VIEWER_CONTROL to the access key):")),
    `  rnl-viewer --control ${url} --token ${token} --state`,
    `  rnl-viewer --control ${url} --token ${token} --list`,
    `  rnl-viewer --control ${url} --token ${token} <COMMAND> [--arg KEY=VALUE] [--json KEY=JSON]`,
    "",
    String(m("Direct HTTP endpoints (header Authorization: Bearer <KEY> or X-RNL-Control: <KEY>):")),
    `  GET  ${healthUrl}`,
    `  POST ${url}  (Content-Type: application/json)  {"state":true} | {"list":true} | {"command":"...","args":{}}`,
    `  GET  ${resultUrl}`,
    "",
    String(m("Notes:")),
    String(m("- Close the Connect Agent dialog before sending interactive commands (an open dialog returns busy; --state, --list, and /control/health are unaffected).")),
    String(m("- File and folder path arguments are restricted to folders opened or chosen by the user in this viewer window.")),
  ].join("\n");
}

async function copyText(text, host) {
  if (navigator.clipboard?.writeText) {
    try {
      await navigator.clipboard.writeText(text);
      return true;
    } catch {
      // Fall back to a hidden selection inside the open modal dialog.
    }
  }
  const area = document.createElement("textarea");
  area.value = text;
  area.setAttribute("readonly", "");
  area.style.position = "fixed";
  area.style.opacity = "0";
  area.style.pointerEvents = "none";
  (host || document.body).append(area);
  const previous = document.activeElement;
  area.focus();
  area.select();
  let ok = false;
  try {
    ok = document.execCommand("copy");
  } catch {
    ok = false;
  } finally {
    area.remove();
    if (previous instanceof HTMLElement && previous.isConnected) previous.focus();
  }
  return ok;
}

/** Sync the desktop statusbar bridge pill on startup and wire click-to-open. */
export async function startAgentBridge() {
  if (!shell?.agentBridge) {
    syncPill(STOPPED);
    return;
  }
  if (!initialized) {
    initialized = true;
    $("agent-bridge-pill")?.addEventListener("click", () => {
      void openAgentBridgeDialog();
    });
  }
  try {
    const status = await shell.agentBridge.status();
    syncPill(status);
    if (currentStatus.running) void ensureControl().catch(() => {});
  } catch {
    syncPill(STOPPED);
  }
}

/** Open the desktop Connect Agent (Local Controlled Bridge) modal dialog. */
export async function openAgentBridgeDialog() {
  if (!shell?.agentBridge || modal() || opening) return;
  opening = true;
  let initialError = null;
  try {
    if (pendingAction) await pendingAction.catch(() => {});
    if (modal()) return;
    syncPill(await shell.agentBridge.status());
  } catch (error) {
    initialError = m`Could not read bridge status: ${errorMessage(error)}`;
  } finally {
    opening = false;
  }
  if (modal()) return;

  let busy = false;
  let tokenVisible = false;
  const copyTimers = new Map();

  const root = document.createElement("div");
  root.className = "agent-bridge";

  const intro = document.createElement("p");
  intro.className = "agent-bridge-intro";
  setText(intro, m("Disabled by default with zero listening ports. When enabled, exposes a key-protected loopback interface on 127.0.0.1 only for a local coding agent to inspect or control this desktop window."));

  const card = document.createElement("div");
  card.className = "agent-bridge-card";

  const statusWrap = document.createElement("div");
  statusWrap.className = "agent-bridge-status";
  const dot = document.createElement("span");
  dot.className = "agent-bridge-dot";
  dot.setAttribute("aria-hidden", "true");
  const stateText = document.createElement("span");
  stateText.id = "agent-bridge-state";
  stateText.className = "agent-bridge-state";
  append(statusWrap, dot, stateText);

  const toggleBtn = document.createElement("button");
  toggleBtn.id = "agent-bridge-toggle";
  toggleBtn.className = "agent-bridge-toggle";
  toggleBtn.type = "button";
  append(card, statusWrap, toggleBtn);

  const details = document.createElement("div");
  details.id = "agent-bridge-details";
  details.className = "agent-bridge-details";

  const urlRow = document.createElement("div");
  urlRow.className = "agent-bridge-row";
  const urlLabel = document.createElement("label");
  urlLabel.className = "agent-bridge-label";
  urlLabel.htmlFor = "agent-bridge-url";
  setText(urlLabel, m("Listen Address"));
  const urlField = document.createElement("div");
  urlField.className = "agent-bridge-field";
  const urlInput = document.createElement("input");
  urlInput.id = "agent-bridge-url";
  urlInput.className = "agent-bridge-input";
  urlInput.type = "text";
  urlInput.readOnly = true;
  urlInput.spellcheck = false;
  urlInput.autocomplete = "off";
  urlInput.addEventListener("focus", () => urlInput.select());
  append(urlField, urlInput);
  append(urlRow, urlLabel, urlField);

  const tokenRow = document.createElement("div");
  tokenRow.className = "agent-bridge-row";
  const tokenLabel = document.createElement("label");
  tokenLabel.className = "agent-bridge-label";
  tokenLabel.htmlFor = "agent-bridge-token";
  setText(tokenLabel, m("Access Key"));
  const tokenField = document.createElement("div");
  tokenField.className = "agent-bridge-field";
  const tokenInput = document.createElement("input");
  tokenInput.id = "agent-bridge-token";
  tokenInput.className = "agent-bridge-input";
  tokenInput.type = "password";
  tokenInput.readOnly = true;
  tokenInput.spellcheck = false;
  tokenInput.autocomplete = "off";
  const revealBtn = document.createElement("button");
  revealBtn.id = "agent-bridge-reveal";
  revealBtn.className = "agent-bridge-inline-btn";
  revealBtn.type = "button";
  const rotateBtn = document.createElement("button");
  rotateBtn.id = "agent-bridge-rotate";
  rotateBtn.className = "agent-bridge-inline-btn";
  rotateBtn.type = "button";
  setText(rotateBtn, m("Rotate Key"));
  append(tokenField, tokenInput, revealBtn, rotateBtn);
  append(tokenRow, tokenLabel, tokenField);

  const actions = document.createElement("div");
  actions.className = "agent-bridge-actions";
  const copyCliBtn = document.createElement("button");
  copyCliBtn.id = "agent-bridge-copy-cli";
  copyCliBtn.className = "agent-bridge-action-btn";
  copyCliBtn.type = "button";
  setText(copyCliBtn, m("Copy CLI Command"));
  const copyPromptBtn = document.createElement("button");
  copyPromptBtn.id = "agent-bridge-copy-prompt";
  copyPromptBtn.className = "agent-bridge-action-btn";
  copyPromptBtn.type = "button";
  setText(copyPromptBtn, m("Copy Agent Prompt"));
  append(actions, copyCliBtn, copyPromptBtn);

  const tip = document.createElement("p");
  tip.className = "dialog-note agent-bridge-tip";
  setText(tip, m("Tip: Close this dialog after copying before the agent sends control commands (an open dialog triggers busy rejection; --state, --list, and /control/health are unaffected)."));

  append(details, urlRow, tokenRow, actions, tip);

  const errorEl = document.createElement("p");
  errorEl.id = "agent-bridge-error";
  errorEl.className = "dialog-error agent-bridge-error";
  errorEl.setAttribute("role", "alert");
  errorEl.hidden = true;

  append(root, intro, card, details, errorEl);

  function setError(message) {
    if (!message) {
      setText(errorEl, "");
      errorEl.hidden = true;
      return;
    }
    setText(errorEl, message);
    errorEl.hidden = false;
  }

  function resetCopyButtons() {
    for (const timer of copyTimers.values()) clearTimeout(timer);
    copyTimers.clear();
    copyCliBtn.classList.remove("copied");
    copyPromptBtn.classList.remove("copied");
    setText(copyCliBtn, m("Copy CLI Command"));
    setText(copyPromptBtn, m("Copy Agent Prompt"));
  }

  function flashCopied(button, defaultLabel) {
    const existing = copyTimers.get(button);
    if (existing) clearTimeout(existing);
    button.classList.add("copied");
    setText(button, m("Copied"));
    copyTimers.set(button, setTimeout(() => {
      copyTimers.delete(button);
      button.classList.remove("copied");
      setText(button, m(defaultLabel));
    }, COPIED_MS));
  }

  function disableKeepingFocus(button, disabled) {
    if (disabled && document.activeElement === button) {
      root.closest("dialog")?.querySelector(".dialog-buttons button")?.focus();
    }
    button.disabled = disabled;
  }

  function render() {
    const running = currentStatus.running;
    dot.classList.toggle("running", running);
    setText(stateText, running ? m`Running · Port ${currentStatus.port}` : m("Stopped · No port listening"));
    toggleBtn.classList.toggle("primary", !running);
    setText(toggleBtn, running ? m("Stop Bridge") : m("Start Bridge"));
    disableKeepingFocus(toggleBtn, busy);
    details.hidden = !running;
    urlInput.value = running ? currentStatus.url : "";
    tokenInput.value = running ? currentStatus.token : "";
    tokenInput.type = tokenVisible ? "text" : "password";
    setText(revealBtn, tokenVisible ? m("Hide") : m("Show"));
    revealBtn.setAttribute("aria-pressed", String(tokenVisible));
    disableKeepingFocus(revealBtn, busy || !running);
    disableKeepingFocus(rotateBtn, busy || !running);
    disableKeepingFocus(copyCliBtn, busy || !running);
    disableKeepingFocus(copyPromptBtn, busy || !running);
  }

  toggleBtn.addEventListener("click", async () => {
    if (busy || pendingAction) return;
    const wasRunning = currentStatus.running;
    busy = true;
    setError(null);
    resetCopyButtons();
    render();
    try {
      await runBridgeAction(async () => {
        if (wasRunning) {
          const stopped = await shell.agentBridge.stop();
          stopControl();
          tokenVisible = false;
          syncPill(stopped);
        } else {
          const started = await shell.agentBridge.start();
          syncPill(started);
          if (currentStatus.running) {
            try {
              const attached = await ensureControl();
              if (!attached && root.isConnected) setError(m("Bridge started, but the control loop could not attach."));
            } catch (error) {
              if (root.isConnected) setError(m`Bridge started, but the control loop could not attach: ${errorMessage(error)}`);
            }
          }
        }
      });
    } catch (error) {
      if (root.isConnected) {
        setError(wasRunning
          ? m`Could not stop the bridge: ${errorMessage(error)}`
          : m`Could not start the bridge: ${errorMessage(error)}`);
      }
    } finally {
      busy = false;
      if (root.isConnected) render();
    }
  });

  revealBtn.addEventListener("click", () => {
    if (!currentStatus.running) return;
    tokenVisible = !tokenVisible;
    render();
  });

  rotateBtn.addEventListener("click", async () => {
    if (busy || pendingAction || !currentStatus.running) return;
    busy = true;
    setError(null);
    resetCopyButtons();
    render();
    try {
      await runBridgeAction(async () => {
        syncPill(await shell.agentBridge.rotate());
      });
    } catch (error) {
      if (root.isConnected) setError(m`Could not rotate the access key: ${errorMessage(error)}`);
    } finally {
      busy = false;
      if (root.isConnected) render();
    }
  });

  copyCliBtn.addEventListener("click", async () => {
    if (!currentStatus.running) return;
    setError(null);
    const copied = await copyText(cliCommand(currentStatus), root);
    if (copied) flashCopied(copyCliBtn, tr("Copy CLI Command"));
    else setError(m("Could not copy to clipboard."));
  });

  copyPromptBtn.addEventListener("click", async () => {
    if (!currentStatus.running) return;
    setError(null);
    const copied = await copyText(buildAgentPrompt(currentStatus), root);
    if (copied) flashCopied(copyPromptBtn, tr("Copy Agent Prompt"));
    else setError(m("Could not copy to clipboard."));
  });

  if (initialError) setError(initialError);
  render();
  try {
    await showPanel({
      title: m("Connect Agent (Local Controlled Bridge)"),
      content: root,
      className: "agent-bridge-dialog",
      privateDialog: true,
      focus: toggleBtn,
    });
  } finally {
    resetCopyButtons();
  }
}
