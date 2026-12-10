// Paths as the page names them, as the local program names them (crates/rnl-viewer-serve/src/files.rs `page_path`):
// rooted and `/`-separated; on Windows, `C:\a\b` is `/C:/a/b`.

/** A path of the machine as the page names it. */
export function pagePath(p, platform = process.platform) {
  return platform === "win32" ? `/${p.replace(/\\/g, "/")}` : p;
}

/** The path of the machine of a path as the page names it: the inverse of `pagePath`. */
export function machinePath(text, platform = process.platform) {
  return platform === "win32" && text[2] === ":" ? text.slice(1).replace(/\//g, "\\") : text;
}
