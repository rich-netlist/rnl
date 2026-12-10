// The user's settings of the viewer (the View menu's choices, the PATH folders, the solver's options), kept as the desktop
// app and the local program keep theirs (crates/rnl-viewer-files/src/settings.rs): a JSON object in a file of the
// extension's own (its global storage, which VS Code gives it), read once, and each setting written into it at once. Two
// windows of VS Code, each with a host of its own, may keep the same file: a setting is written under a lock (a folder
// `settings.lock` beside it, there while one host writes), into what the file holds then, so neither loses what the other
// wrote. A file that is not a JSON object is an error, and it is left as it is, for the user to look at.

import { promises as fs } from "node:fs";
import path from "node:path";

/** How long a lock is waited for, and when one is taken for left behind by a host that stopped (ms). */
const WAIT = 3000;
const STALE = 30000;

async function readFile(file) {
  let text;
  try {
    text = await fs.readFile(file, "utf8");
  } catch (e) {
    if (e.code === "ENOENT") return null;
    throw new Error(`cannot read ${file}: ${e.message}`);
  }
  let values;
  try {
    values = JSON.parse(text);
  } catch (e) {
    throw new Error(`cannot read ${file}: ${e.message}`);
  }
  if (values === null || typeof values !== "object" || Array.isArray(values)) throw new Error(`cannot read ${file}: it is not a JSON object`);
  return values;
}

/** Replace the file with `values` whole, through a file beside it. */
async function write(file, values) {
  await fs.mkdir(path.dirname(file), { recursive: true });
  const temp = `${file}.${process.pid}.tmp`;
  await fs.writeFile(temp, `${JSON.stringify(values, null, 2)}\n`);
  await fs.rename(temp, file);
}

/** Run `work` under the lock of the settings file. */
async function locked(file, work) {
  const lock = `${file.replace(/\.json$/, "")}.lock`;
  await fs.mkdir(path.dirname(file), { recursive: true });
  const start = Date.now();
  for (;;) {
    try {
      await fs.mkdir(lock);
      break;
    } catch (e) {
      if (e.code !== "EEXIST") throw e;
      const age = await fs.stat(lock).then((s) => Date.now() - s.mtimeMs, () => 0);
      if (age > STALE) await fs.rm(lock, { recursive: true, force: true });
      else if (Date.now() - start > WAIT) throw new Error(`the settings are being written by another window (${lock})`);
      else await new Promise((resolve) => setTimeout(resolve, 20));
    }
  }
  try {
    return await work();
  } finally {
    await fs.rm(lock, { recursive: true, force: true });
  }
}

/** The settings kept in the file `file`. */
export class Settings {
  #file;
  #values;

  constructor(file, values) {
    this.#file = file;
    this.#values = values;
  }

  /** The settings the file holds: none when it has none yet, which is not made until one is kept. */
  static async open(file) {
    return new Settings(file, (await readFile(file)) ?? {});
  }

  get path() {
    return this.#file;
  }

  values() {
    return structuredClone(this.#values);
  }

  /** Keep a setting: written at once, so that a closed window loses nothing, into what the file holds then. */
  async set(key, value) {
    await this.setMany({ [key]: value });
  }

  /** Keep related settings in the same write. */
  async setMany(values) {
    this.#values = await locked(this.#file, async () => {
      const next = { ...await readFile(this.#file), ...values };
      await write(this.#file, next);
      return next;
    });
  }
}
