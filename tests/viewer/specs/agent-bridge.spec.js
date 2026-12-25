import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { dialogGone, expect, test } from "../viewer.js";

const BRIDGE = { platform: "desktop", "agent-bridge": "1" };
const BRIDGE_RUNNING = { platform: "desktop", "agent-bridge": "running" };
const REVIEW_DIR = process.env.RNL_CONNECT_AGENT_REVIEW_DIR || "";

function findMenuItem(menus, id) {
  for (const entry of menus || []) {
    if (entry.id === id) return entry;
    if (entry.items) {
      const nested = findMenuItem(entry.items, id);
      if (nested) return nested;
    }
  }
  return null;
}

async function stubClipboard(page) {
  await page.evaluate(() => {
    window.__copied = [];
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: {
        async writeText(text) {
          window.__copied.push(text);
        },
      },
    });
  });
}

test("connect-agent is offered only on desktop shells with agentBridge and refused for agents", async ({ page, viewer }) => {
  // Web shell: absent from commands and menu bar.
  await viewer.open("04-hierarchy");
  expect(await page.evaluate(() => window.rnlViewer.commands().some((c) => c.id === "connect-agent"))).toBe(false);
  await expect(page.locator("#agent-bridge-pill")).toBeHidden();

  // Desktop shell without agentBridge (e.g. Local browser mode): absent from native menu and commands.
  await viewer.open("04-hierarchy", { platform: "desktop" });
  expect(await page.evaluate(() => window.rnlViewer.commands().some((c) => c.id === "connect-agent"))).toBe(false);
  const withoutBridgePlan = (await viewer.calls("setMenu")).at(-1)[0];
  expect(findMenuItem(withoutBridgePlan.menus, "connect-agent")).toBeNull();
  await expect(page.locator("#agent-bridge-pill")).toBeHidden();

  // Native desktop shell with agentBridge: present in File menu as a person-only command.
  await viewer.open("04-hierarchy", BRIDGE);
  const cmd = await page.evaluate(() => window.rnlViewer.commands().find((c) => c.id === "connect-agent"));
  expect(cmd).toMatchObject({ id: "connect-agent", label: "Connect Agent", menu: "File", agent: "person" });
  const withBridgePlan = (await viewer.calls("setMenu")).at(-1)[0];
  expect(findMenuItem(withBridgePlan.menus, "connect-agent")).toMatchObject({ id: "connect-agent", text: "Connect Agent..." });
  expect(await page.evaluate(() => window.rnlViewer.run("connect-agent"))).toMatchObject({ ok: false, reason: "refused" });
});

test("full bridge lifecycle: start, privacy redline, show/hide, rotate, copy, stop, restart without duplicate listeners", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy", BRIDGE);
  await stubClipboard(page);

  const pill = page.locator("#agent-bridge-pill");
  const dialog = page.locator("dialog.dialog.agent-bridge-dialog");
  const toggle = page.locator("#agent-bridge-toggle");
  const details = page.locator("#agent-bridge-details");
  const urlInput = page.locator("#agent-bridge-url");
  const tokenInput = page.locator("#agent-bridge-token");
  const revealBtn = page.locator("#agent-bridge-reveal");
  const rotateBtn = page.locator("#agent-bridge-rotate");
  const copyCliBtn = page.locator("#agent-bridge-copy-cli");
  const copyPromptBtn = page.locator("#agent-bridge-copy-prompt");

  await expect(pill).toBeHidden();
  expect(await page.evaluate(() => window.fakeShell.bridge.activeListeners)).toBe(0);

  // Open dialog from native File > Connect Agent... menu.
  await page.evaluate(() => window.fakeShell.menu("connect-agent"));
  await expect(dialog).toBeVisible();
  await expect(dialog).toHaveAttribute("data-private", "true");
  await expect(page.locator("#agent-bridge-state")).toHaveText("Stopped · No port listening");
  await expect(toggle).toHaveText("Start Bridge");
  await expect(details).toBeHidden();

  // Privacy redline while stopped: state().busy is true, dialog.text is redacted.
  expect(await page.evaluate(() => window.rnlViewer.state())).toMatchObject({
    busy: true,
    dialog: { title: "Connect Agent (Local Controlled Bridge)", text: "" },
  });
  expect(await page.evaluate(() => window.rnlViewer.run("fit"))).toMatchObject({ ok: false, reason: "busy" });

  // Start bridge -> pill appears, details shown, key masked by default, control loop attached once.
  await toggle.click();
  await expect(page.locator("#agent-bridge-state")).toHaveText("Running · Port 27301");
  await expect(toggle).toHaveText("Stop Bridge");
  await expect(details).toBeVisible();
  await expect(pill).toBeVisible();
  await expect(pill).toContainText("Agent: 27301");
  await expect(urlInput).toHaveValue("http://127.0.0.1:27301/control");
  await expect(urlInput).toHaveAttribute("readonly", "");
  await expect(tokenInput).toHaveAttribute("type", "password");
  await expect(tokenInput).toHaveAttribute("readonly", "");
  const firstToken = await tokenInput.inputValue();
  expect(firstToken).toMatch(/^[0-9a-f]{64}$/);
  expect(await page.evaluate(() => window.fakeShell.bridge.activeListeners)).toBe(1);

  // Privacy redline while running (even when token is revealed): dialog.text stays empty.
  await revealBtn.click();
  await expect(tokenInput).toHaveAttribute("type", "text");
  await expect(revealBtn).toHaveText("Hide");
  const runningState = await page.evaluate(() => window.rnlViewer.state());
  expect(runningState.busy).toBe(true);
  expect(runningState.dialog).toEqual({ title: "Connect Agent (Local Controlled Bridge)", text: "" });
  expect(JSON.stringify(runningState)).not.toContain(firstToken);
  expect(JSON.stringify(runningState)).not.toContain("27301");

  // Hide again.
  await revealBtn.click();
  await expect(tokenInput).toHaveAttribute("type", "password");
  await expect(revealBtn).toHaveText("Show");

  // Rotate key keeps port, replaces token.
  await rotateBtn.click();
  await expect.poll(() => tokenInput.inputValue()).not.toBe(firstToken);
  const rotatedToken = await tokenInput.inputValue();
  expect(rotatedToken).toMatch(/^[0-9a-f]{64}$/);
  await expect(urlInput).toHaveValue("http://127.0.0.1:27301/control");

  // Copy CLI Command & Copy Agent Prompt.
  await copyCliBtn.click();
  await expect(copyCliBtn).toHaveText("Copied");
  const cliCopied = await page.evaluate(() => window.__copied.at(-1));
  expect(cliCopied).toBe(`rnl-viewer --control http://127.0.0.1:27301/control --token ${rotatedToken} --state`);

  await copyPromptBtn.click();
  await expect(copyPromptBtn).toHaveText("Copied");
  const promptCopied = await page.evaluate(() => window.__copied.at(-1));
  expect(promptCopied).toContain("http://127.0.0.1:27301/control");
  expect(promptCopied).toContain(rotatedToken);
  expect(promptCopied).toContain("RNL_VIEWER_CONTROL");
  expect(promptCopied).toContain("/control/health");
  expect(promptCopied).toContain("Authorization: Bearer");
  expect(promptCopied).toContain("X-RNL-Control");
  expect(promptCopied).toContain("Content-Type: application/json");
  expect(promptCopied).toContain("busy");

  // Enqueue a control state query while dialog is open -> answered via controlDone with redacted dialog.
  await page.evaluate(() => window.fakeShell.bridge.enqueue(1, { state: true }));
  await expect.poll(() => page.evaluate(() => window.fakeShell.bridge.answers.length)).toBe(1);
  const firstAnswer = await page.evaluate(() => window.fakeShell.bridge.answers[0]);
  expect(firstAnswer.id).toBe(1);
  expect(firstAnswer.answer.ok).toBe(true);
  expect(firstAnswer.answer.result.dialog).toEqual({ title: "Connect Agent (Local Controlled Bridge)", text: "" });

  // Close dialog -> interactive control command succeeds.
  await dialog.locator(".dialog-buttons button").click();
  await dialogGone(page);
  await page.evaluate(() => window.fakeShell.bridge.enqueue(2, { command: "fit", args: {} }));
  await expect.poll(() => page.evaluate(() => window.fakeShell.bridge.answers.length)).toBe(2);
  expect(await page.evaluate(() => window.fakeShell.bridge.answers[1])).toEqual({
    id: 2,
    answer: { ok: true, result: null },
  });

  // Click statusbar pill to reopen dialog, then Stop -> releases listener cleanly.
  await pill.click();
  await expect(dialog).toBeVisible();
  await expect(tokenInput).toHaveAttribute("type", "password");
  await toggle.click();
  await expect(page.locator("#agent-bridge-state")).toHaveText("Stopped · No port listening");
  await expect(details).toBeHidden();
  await expect(pill).toBeHidden();
  expect(await page.evaluate(() => window.fakeShell.bridge.activeListeners)).toBe(0);
  const nextCallsAtStop = await page.evaluate(() => window.fakeShell.bridge.controlNextCalls);
  await page.waitForTimeout(80);
  expect(await page.evaluate(() => window.fakeShell.bridge.controlNextCalls)).toBe(nextCallsAtStop);

  // Start again (Start -> Stop -> Start): new port, new token, exactly 1 active listener, single execution.
  await toggle.click();
  await expect(page.locator("#agent-bridge-state")).toHaveText("Running · Port 27302");
  await expect(pill).toContainText("Agent: 27302");
  const restartedToken = await tokenInput.inputValue();
  expect(restartedToken).not.toBe(rotatedToken);
  expect(await page.evaluate(() => window.fakeShell.bridge.activeListeners)).toBe(1);
  await page.evaluate(() => window.fakeShell.bridge.enqueue(3, { state: true }));
  await expect.poll(() => page.evaluate(() => window.fakeShell.bridge.answers.length)).toBe(3);
  await page.waitForTimeout(60);
  expect(await page.evaluate(() => window.fakeShell.bridge.answers.length)).toBe(3);

  // Bridge state and token are never persisted to localStorage.
  const stored = await page.evaluate(() => JSON.stringify(localStorage));
  expect(stored).not.toContain(firstToken);
  expect(stored).not.toContain(rotatedToken);
  expect(stored).not.toContain(restartedToken);
  expect(stored).not.toContain("27301");
  expect(stored).not.toContain("27302");
});

test("pre-started --agent-control bridge syncs statusbar pill and control loop at startup", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy", BRIDGE_RUNNING);
  const pill = page.locator("#agent-bridge-pill");
  await expect(pill).toBeVisible();
  await expect(pill).toContainText("Agent: 27301");
  expect(await page.evaluate(() => window.fakeShell.bridge.activeListeners)).toBe(1);

  await page.evaluate(() => window.fakeShell.bridge.enqueue(10, { list: true }));
  await expect.poll(() => page.evaluate(() => window.fakeShell.bridge.answers.length)).toBe(1);
  expect(await page.evaluate(() => window.fakeShell.bridge.answers[0].answer.ok)).toBe(true);
});

test("bridge IPC errors surface inline without leaving dialog controls stuck", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy", BRIDGE);
  await page.evaluate(() => window.fakeShell.menu("connect-agent"));
  const toggle = page.locator("#agent-bridge-toggle");
  const errorEl = page.locator("#agent-bridge-error");

  await page.evaluate(() => { window.fakeShell.bridge.fail = "start"; });
  await toggle.click();
  await expect(errorEl).toBeVisible();
  await expect(errorEl).toContainText("bind failed");
  await expect(toggle).toBeEnabled();
  await expect(toggle).toHaveText("Start Bridge");

  await toggle.click();
  await expect(errorEl).toBeHidden();
  await expect(toggle).toHaveText("Stop Bridge");

  await page.evaluate(() => { window.fakeShell.bridge.fail = "rotate"; });
  await page.locator("#agent-bridge-rotate").click();
  await expect(errorEl).toBeVisible();
  await expect(errorEl).toContainText("rotate failed");
  await expect(page.locator("#agent-bridge-rotate")).toBeEnabled();
});

test("desktop shell controlStart/controlStop cleanly unregisters Tauri listeners across restarts", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy");
  const result = await page.evaluate(async () => {
    let running = false;
    let listeners = [];
    const queued = [];
    window.__TAURI__ = {
      core: {
        async invoke(cmd, args) {
          if (cmd === "agent_bridge_start") {
            running = true;
            return { running: true, port: 28001, url: "http://127.0.0.1:28001/control", token: "0".repeat(64) };
          }
          if (cmd === "agent_bridge_stop") {
            running = false;
            return { running: false, port: null, url: null, token: null };
          }
          if (cmd === "control_start") return running;
          if (cmd === "control_next") return queued.shift() ?? null;
          if (cmd === "control_done") return null;
          return null;
        },
      },
      event: {
        async listen(name, handler) {
          const entry = { name, handler, active: true };
          listeners.push(entry);
          return () => { entry.active = false; };
        },
      },
      app: { async getVersion() { return "0.0.0"; } },
    };
    const { default: desktop } = await import("./shells/desktop.js");
    // Stopped: controlStart registers then unregisters cleanly.
    const beforeStart = await desktop.controlStart();
    const activeWhenStopped = listeners.filter((l) => l.active).length;

    await desktop.agentBridge.start();
    const started1 = await desktop.controlStart();
    const activeAfterStart1 = listeners.filter((l) => l.active).length;

    // Pending controlNext wakes immediately with null on controlStop.
    const pending = desktop.controlNext();
    desktop.controlStop();
    const woken = await pending;
    const activeAfterStop = listeners.filter((l) => l.active).length;

    await desktop.agentBridge.stop();
    await desktop.agentBridge.start();
    const started2 = await desktop.controlStart();
    const activeAfterStart2 = listeners.filter((l) => l.active).length;

    // Event wakes controlNext and delivers request once.
    const nextReq = desktop.controlNext();
    queued.push({ id: 42, request: { state: true } });
    listeners.filter((l) => l.active).forEach((l) => l.handler({ payload: null }));
    const received = await nextReq;
    desktop.controlStop();
    const activeFinal = listeners.filter((l) => l.active).length;
    return {
      beforeStart, activeWhenStopped, started1, activeAfterStart1,
      woken, activeAfterStop, started2, activeAfterStart2, received, activeFinal,
    };
  });
  expect(result).toEqual({
    beforeStart: false,
    activeWhenStopped: 0,
    started1: true,
    activeAfterStart1: 1,
    woken: null,
    activeAfterStop: 0,
    started2: true,
    activeAfterStart2: 1,
    received: { id: 42, request: { state: true } },
    activeFinal: 0,
  });
});

test("stale delayed control_next and controlDone from a stopped generation never disrupt a restarted session", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy");
  const desktopResult = await page.evaluate(async () => {
    let running = false;
    let listeners = [];
    let holdFirstNext = true;
    let resolveDelayedNext = null;
    const queued = [];
    window.__TAURI__ = {
      core: {
        async invoke(cmd) {
          if (cmd === "agent_bridge_start") {
            running = true;
            return { running: true, port: 28002, url: "http://127.0.0.1:28002/control", token: "1".repeat(64) };
          }
          if (cmd === "agent_bridge_stop") {
            running = false;
            return { running: false, port: null, url: null, token: null };
          }
          if (cmd === "control_start") return running;
          if (cmd === "control_next") {
            if (holdFirstNext) {
              holdFirstNext = false;
              return new Promise((resolve) => { resolveDelayedNext = resolve; });
            }
            return queued.shift() ?? null;
          }
          if (cmd === "control_done") return null;
          return null;
        },
      },
      event: {
        async listen(name, handler) {
          const entry = { name, handler, active: true };
          listeners.push(entry);
          return () => { entry.active = false; };
        },
      },
      app: { async getVersion() { return "0.0.0"; } },
    };
    const { default: desktop } = await import("./shells/desktop.js");
    await desktop.agentBridge.start();
    await desktop.controlStart();
    // Generation 1 is blocked inside invoke("control_next").
    const oldPoll = desktop.controlNext();
    while (!resolveDelayedNext) await Promise.resolve();

    // Stop generation 1 and immediately start generation 2 before old invoke resolves.
    desktop.controlStop();
    await desktop.agentBridge.stop();
    await desktop.agentBridge.start();
    await desktop.controlStart();
    const newPoll = desktop.controlNext();
    await Promise.resolve();

    // Resolve the delayed generation-1 invoke("control_next"): must return null without clobbering wakeControl.
    resolveDelayedNext(null);
    const oldResult = await oldPoll;

    // Enqueue the first request of generation 2 and wake its listener.
    queued.push({ id: 1, request: { state: true } });
    listeners.filter((l) => l.active).forEach((l) => l.handler({ payload: null }));
    const newResult = await newPoll;
    const activeListeners = listeners.filter((l) => l.active).length;
    desktop.controlStop();
    return { oldResult, newResult, activeListeners };
  });
  expect(desktopResult).toEqual({
    oldResult: null,
    newResult: { id: 1, request: { state: true } },
    activeListeners: 1,
  });

  // Delayed controlDone rejection from an old session must not send a fallback answer into a restarted session.
  await viewer.open("04-hierarchy", BRIDGE_RUNNING);
  await page.evaluate(() => {
    window.fakeShell.bridge.holdDoneReject = true;
    window.fakeShell.bridge.enqueue(1, { state: true });
  });
  await expect.poll(() => page.evaluate(() => window.fakeShell.calls.filter((c) => c[0] === "controlDone").length)).toBe(1);
  await page.evaluate(async () => {
    const api = await import("./agent-api.js");
    api.stopControl();
    await api.ensureControl();
    window.fakeShell.bridge.rejectHeldDone("stale send failed");
  });
  await page.waitForTimeout(60);
  expect(await page.evaluate(() => window.fakeShell.calls.filter((c) => c[0] === "controlDone").length)).toBe(1);
  expect(await page.evaluate(() => window.fakeShell.bridge.answers.length)).toBe(0);
});

test("reopening the dialog while stop is in flight waits for settlement and avoids inverted toggles", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy", BRIDGE_RUNNING);
  const dialog = page.locator("dialog.dialog.agent-bridge-dialog");
  const toggle = page.locator("#agent-bridge-toggle");
  const pill = page.locator("#agent-bridge-pill");

  await expect(pill).toBeVisible();
  await page.evaluate(() => window.fakeShell.menu("connect-agent"));
  await expect(dialog).toBeVisible();
  await expect(toggle).toHaveText("Stop Bridge");

  // Hold stop() in flight, click Stop Bridge, close dialog via Escape, and reopen immediately.
  await page.evaluate(() => { window.fakeShell.bridge.holdStop = true; });
  await toggle.click();
  await page.keyboard.press("Escape");
  await dialogGone(page);

  await page.evaluate(() => window.fakeShell.menu("connect-agent"));
  await page.waitForTimeout(40);
  // Dialog stays closed until the in-flight stop finishes.
  await expect(dialog).toHaveCount(0);

  await page.evaluate(() => window.fakeShell.bridge.releaseStop());
  await expect(dialog).toBeVisible();
  await expect(page.locator("#agent-bridge-state")).toHaveText("Stopped · No port listening");
  await expect(toggle).toHaveText("Start Bridge");
  await expect(pill).toBeHidden();

  // Clicking Start Bridge starts cleanly instead of inverting back to stopped.
  await toggle.click();
  await expect(page.locator("#agent-bridge-state")).toHaveText("Running · Port 27302");
  await expect(toggle).toHaveText("Stop Bridge");
  await expect(pill).toBeVisible();
  await expect(pill).toContainText("Agent: 27302");
});

test("browser control loop catches sessionStorage errors without unhandled promise rejection", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy");
  const errors = [];
  const warnings = [];
  page.on("pageerror", (error) => errors.push(error.message));
  page.on("console", (msg) => {
    if (msg.type() === "warning") warnings.push(msg.text());
  });

  await page.evaluate(async () => {
    const { shell } = await import("./shell.js");
    const { ensureControl, stopControl } = await import("./agent-api.js");
    stopControl();
    delete shell.controlStart;
    shell.controlNext = async () => null;
    shell.controlDone = async () => {};
    Object.defineProperty(window, "sessionStorage", {
      configurable: true,
      get() { throw new DOMException("Storage disabled", "SecurityError"); },
    });
    await ensureControl();
    await new Promise((resolve) => setTimeout(resolve, 40));
  });

  expect(errors).toEqual([]);
  expect(warnings.some((w) => w.includes("Viewer agent control could not start"))).toBe(true);
});

test("short 480x320 viewport keeps dialog body scrollable without overlapping the Close button", async ({ page, viewer }) => {
  await page.setViewportSize({ width: 480, height: 320 });
  await viewer.open("04-hierarchy", BRIDGE_RUNNING);
  await page.evaluate(() => window.fakeShell.menu("connect-agent"));

  const dialog = page.locator("dialog.dialog.agent-bridge-dialog");
  await expect(dialog).toBeVisible();
  const layout = await dialog.evaluate((el) => {
    const body = el.querySelector(".dialog-body");
    const buttons = el.querySelector(".dialog-buttons");
    const close = buttons.querySelector("button");
    const bodyRect = body.getBoundingClientRect();
    const buttonsRect = buttons.getBoundingClientRect();
    const closeRect = close.getBoundingClientRect();
    return {
      overflowY: getComputedStyle(body).overflowY,
      bodyBottom: bodyRect.bottom,
      buttonsTop: buttonsRect.top,
      closeTop: closeRect.top,
      closeBottom: closeRect.bottom,
      closeLeft: closeRect.left,
      closeRight: closeRect.right,
      scrollHeight: body.scrollHeight,
      clientHeight: body.clientHeight,
    };
  });
  expect(layout.overflowY).toBe("auto");
  expect(layout.bodyBottom).toBeLessThanOrEqual(layout.buttonsTop + 0.5);
  expect(layout.closeTop).toBeGreaterThanOrEqual(0);
  expect(layout.closeBottom).toBeLessThanOrEqual(320);
  expect(layout.closeLeft).toBeGreaterThanOrEqual(0);
  expect(layout.closeRight).toBeLessThanOrEqual(480);
  expect(layout.scrollHeight).toBeGreaterThan(layout.clientHeight);
});

test("visual review screenshots for light/dark x stopped/running", async ({ page, viewer }) => {
  test.skip(!REVIEW_DIR, "set RNL_CONNECT_AGENT_REVIEW_DIR to capture review screenshots");
  mkdirSync(REVIEW_DIR, { recursive: true });
  await page.setViewportSize({ width: 1200, height: 800 });

  for (const theme of ["light", "dark"]) {
    await viewer.open("04-hierarchy", BRIDGE);
    await page.evaluate((t) => {
      window.viewer.command(`theme-${t}`);
      window.viewer.command(`background-${t}`);
    }, theme);
    await expect.poll(() => page.evaluate(() => document.documentElement.dataset.theme)).toBe(theme);

    await page.evaluate(() => window.fakeShell.menu("connect-agent"));
    const dialog = page.locator("dialog.dialog.agent-bridge-dialog");
    await expect(dialog).toBeVisible();
    await page.screenshot({ path: join(REVIEW_DIR, `${theme}-stopped.png`) });

    await page.locator("#agent-bridge-toggle").click();
    await expect(page.locator("#agent-bridge-state")).toHaveText("Running · Port 27301");
    await expect(page.locator("#agent-bridge-pill")).toBeVisible();
    await page.screenshot({ path: join(REVIEW_DIR, `${theme}-running.png`) });

    await dialog.locator(".dialog-buttons button").click();
    await dialogGone(page);
  }
});
