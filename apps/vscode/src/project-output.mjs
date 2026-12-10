// The planned files of one project extraction. Only the native folder choice grants a destination.
import { randomUUID } from "node:crypto";
import { promises as fs } from "node:fs";
import path from "node:path";
import { outputBytes, statTarget, writeChecked } from "./file-operations.mjs";
import { pagePath } from "./paths.mjs";
import { canonical, MAX_FILE } from "./roots.mjs";

const MAX_ENTRIES = 5000;

function components(relative) {
  if (typeof relative !== "string" || relative.length > 4096) throw new Error("invalid project path");
  const parts = relative.split("/");
  if (parts.some((name) => !name || name.startsWith(".") || /[\\:\u0000]/.test(name)
    || (process.platform === "win32" && (/[<>"|?*\u0001-\u001f]|[. ]$/.test(name)
      || /^(?:con|prn|aux|nul|com[1-9¹²³]|lpt[1-9¹²³]) *?(?:\.|$)/i.test(name))))) {
    throw new Error(`${relative} is not a visible relative project path`);
  }
  return parts;
}

const stat = (at) => fs.lstat(at).catch((error) => {
  if (error.code === "ENOENT") return null;
  throw error;
});

export class ProjectOutput {
  #plan = null;
  #written = 0;
  #bytes = 0;
  token = randomUUID();

  static async choose(root) {
    const stamp = await fs.lstat(root);
    if (!stamp.isDirectory() || await canonical(root) !== root) throw new Error("choose the project folder again");
    return new ProjectOutput(root, stamp);
  }

  constructor(root, stamp) {
    this.root = root;
    this.stamp = stamp;
  }

  async checkRoot() {
    const now = await fs.lstat(this.root);
    if (!now.isDirectory() || now.dev !== this.stamp.dev || now.ino !== this.stamp.ino || await canonical(this.root) !== this.root) {
      throw new Error("the project folder changed; choose it again");
    }
  }

  async target(parts, create = false) {
    await this.checkRoot();
    let dir = this.root;
    for (const name of parts.slice(0, -1)) {
      dir = path.join(dir, name);
      let entry = await stat(dir);
      if (!entry && !create) break;
      if (!entry) {
        await fs.mkdir(dir).catch((error) => { if (error.code !== "EEXIST") throw error; });
        entry = await fs.lstat(dir);
      }
      if (!entry.isDirectory() || await canonical(dir) !== dir) throw new Error(`${dir} is not a regular project folder`);
    }
    return path.join(this.root, ...parts);
  }

  async plan(names) {
    if (this.#plan || !Array.isArray(names) || names.length === 0 || names.length > MAX_ENTRIES) {
      throw new Error("opening a project needs a list of up to 5000 files");
    }
    const tree = new Map();
    const plan = new Map();
    const existing = [];
    for (const name of names) {
      const parts = components(name);
      let at = "";
      for (const [index, part] of parts.entries()) {
        at += `/${part}`;
        const key = process.platform === "linux" ? at : at.normalize("NFD").toLowerCase();
        const file = index === parts.length - 1;
        const seen = tree.get(key);
        if (seen && (seen.file || file || seen.at !== at)) throw new Error(`${name} conflicts with another path in the project`);
        tree.set(key, { at, file });
      }
      const to = await this.target(parts);
      const stamp = await statTarget(to);
      if (stamp) existing.push(name);
      plan.set(name, { parts, stamp });
    }
    this.#plan = plan;
    return { existing };
  }

  async write(name, bytes, overwrite) {
    try {
      const target = this.#plan?.get(name);
      if (!target || (target.stamp && !overwrite)) throw new Error("the file was not approved for extraction");
      const output = outputBytes(bytes);
      this.#bytes += output.length;
      if (this.#bytes > MAX_FILE) throw new Error("the project holds more than 256 MiB of files");
      const to = await this.target(target.parts, true);
      await writeChecked(to, output, target.stamp);
      this.#written++;
      this.#plan.delete(name);
      return { path: pagePath(to), complete: this.#plan.size === 0 };
    } catch (error) {
      const prefix = this.#written ? `${this.#written} project file(s) were extracted before the error. ` : "";
      throw new Error(`${prefix}${error.message}`);
    }
  }
}
