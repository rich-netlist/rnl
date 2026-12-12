// Plain path text: keep the filename visible while the directory shrinks in the middle.
export function setPathText(el, path) {
  if (el.dataset.path === path) return;
  el.dataset.path = path;
  el.title = path;
  const split = Math.max(path.lastIndexOf('/'), path.lastIndexOf('\\')) + 1;
  const directory = document.createElement('span'), name = document.createElement('span');
  directory.className = 'path-directory'; name.className = 'path-name';
  directory.textContent = path.slice(0, split); name.textContent = path.slice(split);
  el.replaceChildren(directory, name);
}

/** SourceFile paths are relative to Document.path, except external and bundled files. */
export function sourcePath(document, file) {
  const path = file.path.replaceAll('\\', '/');
  if (/^(?:[A-Za-z]:\/|\/|<)/.test(path)) return path;
  const entry = document.path.replaceAll('\\', '/');
  const parts = (entry.slice(0, entry.lastIndexOf('/') + 1) + path).split('/');
  const out = [];
  for (const part of parts) {
    if (part === '.') continue;
    if (part === '..' && out.length && out.at(-1) !== '..') out.pop();
    else out.push(part);
  }
  return out.join('/');
}

/** Canonical identity for matching a source file across windows without relying on bare filenames. */
export function fileIdentity(path) {
  if (typeof path !== 'string' || !path) return '';
  let normalized = path.replaceAll('\\', '/').replace(/^\/?<pool>(?=\/)/, '');
  if (!normalized.startsWith('<')) {
    const lead = normalized.startsWith('//') ? '//' : normalized.startsWith('/') ? '/' : '';
    const out = [];
    for (const part of normalized.slice(lead.length).split('/')) {
      if (part === '' || part === '.') continue;
      if (part === '..' && out.length && out.at(-1) !== '..' && !(out.length === 1 && /^[A-Za-z]:$/.test(out[0]))) out.pop();
      else out.push(part);
    }
    normalized = lead + out.join('/');
  }
  return /^\/?[A-Za-z]:\//.test(normalized) ? normalized.toLowerCase() : normalized;
}
