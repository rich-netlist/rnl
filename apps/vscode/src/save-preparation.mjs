// Only the page knows the active reading and its settings. Ask at save time, without
// changing the draft that VS Code uses for dirty tracking or waiting on an agent command.
export class SavePreparation {
  #next = 0;
  #pending = null;

  constructor(page, translate) {
    this.page = page;
    this.translate = translate;
  }

  prepare(entry, files, saveAs, token, revision) {
    const { page } = this;
    const generation = page.generation;
    const failed = this.translate("The viewer could not prepare the netlist. Open its tab and try saving again.");
    if (!page.ready || this.#pending) throw new Error(failed);
    const saveId = ++this.#next;
    return new Promise((resolve, reject) => {
      let cancellation;
      const finish = (answer) => {
        if (this.#pending?.saveId !== saveId) return;
        this.#pending = null;
        clearTimeout(timer);
        unsubscribe();
        cancellation?.dispose();
        if (answer?.error || !Array.isArray(answer?.files)) reject(new Error(answer?.error || failed));
        else resolve(answer.files);
      };
      const unavailable = () => finish(null);
      const timer = setTimeout(unavailable, 30000);
      timer.unref();
      const unsubscribe = page.onInvalidate(unavailable);
      this.#pending = { saveId, generation, finish };
      const cancel = () => finish({ error: this.translate("Save was cancelled.") });
      cancellation = token?.onCancellationRequested?.(cancel);
      if (token?.isCancellationRequested) return cancel();
      const message = { rnl: 1, kind: "prepare-save", saveId, generation, entry, files, saveAs, revision };
      void Promise.resolve().then(() => this.#pending?.saveId === saveId && page.webview.postMessage(message)).then((sent) => {
        if (!sent) unavailable();
      }, unavailable);
    });
  }

  receive(message) {
    if (message.kind !== "save-prepared") return false;
    const pending = this.#pending;
    if (pending && pending.saveId === message.saveId && pending.generation === message.generation) pending.finish(message);
    return true;
  }
}
