// Reads and writes under the file-system permissions established by the host. The encoding matches
// rnl_files::codec: UTF-8, possibly with a BOM, or Latin-1. Save prepares all files before publishing any.

import { isUtf8 } from "node:buffer";
import { randomBytes } from "node:crypto";
import { constants, promises as fs } from "node:fs";
import path from "node:path";
import { MAX_FILE, canonical, hidden } from "./roots.mjs";

const BOM = Buffer.from([0xef, 0xbb, 0xbf]);
const utf8 = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });
const lf = (text) => text.replace(/\r\n?/g, "\n");

export function outputBytes(bytes) {
  if (!(bytes instanceof ArrayBuffer) || bytes.byteLength > MAX_FILE) throw new Error("the output must contain at most 256 MiB of bytes");
  return Buffer.from(bytes);
}

export async function readRegular(file) {
  const handle = await fs.open(file, constants.O_RDONLY | (constants.O_NOFOLLOW ?? 0) | (constants.O_NONBLOCK ?? 0));
  try {
    const stamp = await handle.stat();
    if (!stamp.isFile()) throw new Error(`${file} is not a regular file`);
    if (stamp.size > MAX_FILE) throw Object.assign(new Error(`${file} is too large`), { code: "EFBIG" });
    const bytes = Buffer.allocUnsafe(stamp.size + 1);
    let total = 0;
    while (total < bytes.length) {
      const { bytesRead } = await handle.read(bytes, total, bytes.length - total, total);
      if (!bytesRead) break;
      total += bytesRead;
    }
    if (total !== stamp.size || !sameFile(stamp, await handle.stat())) throw new Error(`${file} changed while being read`);
    return { bytes: bytes.subarray(0, total), stamp };
  } finally {
    await handle.close();
  }
}

export function decode(bytes) {
  try {
    return utf8.decode(bytes).replace(/^\uFEFF/, "");
  } catch {
    return bytes.toString("latin1");
  }
}

export function fileEncoding(bytes) {
  if (!isUtf8(bytes)) return "latin1";
  return bytes.subarray(0, BOM.length).equals(BOM) ? "utf8-bom" : "utf8";
}

export function encode(original, text, encoding = "preserve") {
  return encodeSnapshot(text, encoding, original ? fileEncoding(original) : "utf8");
}

export function encodeSnapshot(text, encoding = "preserve", sourceEncoding = "utf8") {
  if (typeof text !== "string" || text.length > MAX_FILE) throw new Error("the text is missing or too large to save");
  if (!["preserve", "utf8", "utf-8"].includes(encoding)) throw new Error("use preserve or utf8 for the output encoding");
  if (encoding === "preserve" && sourceEncoding === "latin1") {
    if (/[^\x00-\xff]/u.test(text)) throw new Error("the source is Latin-1; select UTF-8 conversion to save this text");
    return Buffer.from(text, "latin1");
  }
  const length = Buffer.byteLength(text);
  const bom = (encoding === "preserve" && sourceEncoding === "utf8-bom") || text.startsWith("\uFEFF");
  if (length + (bom ? BOM.length : 0) > MAX_FILE) throw new Error("the encoded file is too large to save");
  return bom ? Buffer.concat([BOM, Buffer.from(text)]) : Buffer.from(text);
}

function sameFile(a, b) {
  return b.isFile() && a.dev === b.dev && a.ino === b.ino && a.size === b.size
    && a.mtimeMs === b.mtimeMs && a.ctimeMs === b.ctimeMs;
}

/** Opening for write checks the file's permissions even when its directory allows replacement. */
async function checkWritable(file, expected) {
  const handle = await fs.open(file, constants.O_WRONLY | (constants.O_NOFOLLOW ?? 0) | (constants.O_NONBLOCK ?? 0));
  try {
    if (!sameFile(expected, await handle.stat())) throw new Error(`${file} changed while saving; try again to review the new disk contents`);
  } finally {
    await handle.close();
  }
}

export async function statTarget(file) {
  const stat = await fs.lstat(file).catch((error) => {
    if (error.code === "ENOENT") return null;
    throw error;
  });
  if (stat && !stat.isFile()) throw new Error(`${file} is not a regular file`);
  return stat;
}

export async function checkTarget(file, expected) {
  const current = await statTarget(file);
  if (expected ? !current || !sameFile(expected, current) : current) {
    throw new Error(`${file} changed while saving; try again to review the new disk contents`);
  }
}

/** The name explicitly chosen for a new file. A link or an alternate data stream is never a destination. */
export async function destination(file, roots) {
  const dir = await canonical(path.dirname(file));
  const name = path.basename(file);
  if (!dir || (hidden(dir) && !await roots?.check(dir, true).catch(() => null)) || !name || name.startsWith(".")
    || (process.platform === "win32" && (name.includes(":") || /[. ]$/.test(name)))) {
    throw new Error("choose a visible file in an existing folder");
  }
  const to = path.join(dir, name);
  await statTarget(to);
  return to;
}

/** Replace a regular file through a short-lived staging file, or create a new file without clobbering another entry. */
export async function writeChecked(file, bytes, expected) {
  const dir = path.dirname(file);
  if (await canonical(dir) !== dir) throw new Error(`${dir} changed while saving`);
  if (expected === null) {
    const handle = await fs.open(file, "wx");
    try {
      await handle.writeFile(bytes);
      await handle.sync();
    } catch (error) {
      const own = await handle.stat();
      await handle.close();
      const current = await statTarget(file).catch(() => null);
      if (current && own.dev === current.dev && own.ino === current.ino) await fs.unlink(file).catch(() => {});
      throw error;
    }
    await handle.close();
    return;
  }
  const temp = path.join(dir, `.rnl-save-${randomBytes(12).toString("hex")}.tmp`);
  const handle = await fs.open(temp, "wx", expected.mode & 0o777);
  try {
    try {
      await handle.writeFile(bytes);
      await handle.chmod(expected.mode & 0o777);
      await handle.sync();
    } finally {
      await handle.close();
    }
    if (await canonical(dir) !== dir || !sameFile(expected, await fs.lstat(file))) {
      throw new Error(`${file} changed while saving; try again to review the new disk contents`);
    }
    await fs.rename(temp, file);
  } finally {
    await fs.unlink(temp).catch(() => {});
  }
}

export async function saveCopy(to, bytes, overwrite) {
  const current = await statTarget(to);
  if (current && !overwrite) return false;
  await writeChecked(to, bytes, current);
  return true;
}

/** `targets` has already been authorized. Prepare and check all of them before the first write. */
export async function saveFiles(targets, overwrite, encoding, wrote) {
  const prepared = [];
  const changed = [];
  const copyIfReadOnly = targets.length === 1 && targets[0].copyIfReadOnly;
  const copyOnDenial = (error) => copyIfReadOnly && ["EACCES", "EPERM", "EROFS"].includes(error.code);
  const readOnly = { written: [], changed: [], readOnly: true };
  let total = 0;
  for (const { file, name, text, read } of targets) {
    const { bytes, stamp } = await readRegular(file);
    if (lf(decode(bytes)) !== lf(read) && !overwrite) {
      changed.push(name);
      continue;
    }
    if (copyIfReadOnly && (stamp.mode & 0o222) === 0) return readOnly;
    const output = encode(bytes, text, encoding);
    total += output.length;
    if (total > MAX_FILE) throw new Error("the edited files are too large to save together");
    prepared.push({ file, name, output, stamp });
  }
  if (changed.length) return { written: [], changed };
  try {
    for (const { file, stamp } of prepared) await checkWritable(file, stamp);
  } catch (error) {
    if (copyOnDenial(error)) return readOnly;
    throw error;
  }
  const written = [];
  for (const { file, name, output, stamp } of prepared) {
    try {
      await writeChecked(file, output, stamp);
    } catch (error) {
      if (copyOnDenial(error)) return readOnly;
      const before = written.length ? ` Files saved before the error: ${written.join(", ")}.` : "";
      throw new Error(`${error.message}${before}`);
    }
    written.push(name);
    await wrote(file);
  }
  return { written, changed: [] };
}
