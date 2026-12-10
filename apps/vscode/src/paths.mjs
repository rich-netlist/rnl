// Paths as the page names them, as the local program names them (crates/rnl-viewer-serve/src/files.rs `page_path`):
// rooted and `/`-separated; on Windows, `C:\a\b` is `/C:/a/b`.

/** A path of the machine as the page names it. */
export function pagePath(p, platform = process.platform) {
  return platform === "win32" ? `/${p.replace(/\\/g, "/")}` : p;
}

/** The path of the machine of a path as the page names it: the inverse of `pagePath`. */
export function machinePath(text, platform = process.platform) {
  if (platform !== "win32") return text;
  if (/^\/[a-z]:$/i.test(text)) return text.slice(1) + "\\";
  if (/^\/[a-z]:\//i.test(text) || text.startsWith("///")) return text.slice(1).replace(/\//g, "\\");
  return text;
}
