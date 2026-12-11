import { agentFailure } from "./agent-control.mjs";

/** A request is tied to the particular page that accepted it, even if its tab is reloaded. */
export class AgentPage {
  #generation = null;
  #id = 0;
  #pending = null;
  #invalidated = new Set();

  constructor(webview) {
    this.webview = webview;
  }

  get ready() { return this.#generation !== null; }
  get generation() { return this.#generation; }

  onInvalidate(listener) {
    this.#invalidated.add(listener);
    return () => this.#invalidated.delete(listener);
  }

  receive(message) {
    if (message.kind === "agent-ready" && typeof message.generation === "string") {
      if (this.#generation !== message.generation) this.dispose();
      this.#generation = message.generation;
      return true;
    }
    if (message.kind === "agent-closed") {
      if (message.generation === this.#generation) this.dispose();
      return true;
    }
    if (!["agent-accepted", "agent-answer"].includes(message.kind)) return false;
    const pending = this.#pending;
    if (pending && message.generation === this.#generation && message.agentId === pending.id) {
      if (message.kind === "agent-accepted") clearTimeout(pending.timer);
      else pending.finish(message.answer);
    }
    return true;
  }

  call(request, signal, generation) {
    if (generation !== this.#generation) {
      return agentFailure("failed", "the viewer page was closed or reloaded before it could run the command");
    }
    if (!this.ready || signal.aborted) return agentFailure("no-page", "no viewer page is ready to run the command");
    if (this.#pending) return agentFailure("busy", "the viewer page is still answering a command");
    return new Promise((resolve) => {
      const id = ++this.#id;
      const unavailable = agentFailure("no-page", "the viewer tab could not receive the command");
      const cancelled = () => finish(agentFailure("failed", "agent control was stopped"));
      const timer = setTimeout(() => finish(unavailable), 10000);
      timer.unref();
      const finish = (answer) => {
        if (this.#pending?.id !== id) return;
        this.#pending = null;
        clearTimeout(timer);
        signal.removeEventListener("abort", cancelled);
        resolve(answer);
      };
      this.#pending = { id, timer, finish };
      signal.addEventListener("abort", cancelled, { once: true });
      const message = { rnl: 1, agentId: id, generation, request };
      void Promise.resolve().then(() => this.#pending?.id === id && this.webview.postMessage(message)).then((sent) => {
        if (!sent) finish(unavailable);
      }, () => finish(unavailable));
    });
  }

  dispose() {
    this.#generation = null;
    const failure = agentFailure("failed", "the viewer page was closed or reloaded before it answered");
    this.#pending?.finish(failure);
    const listeners = [...this.#invalidated];
    this.#invalidated.clear();
    for (const listener of listeners) listener(failure);
  }
}
