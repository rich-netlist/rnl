import { readZip } from "../viewer-ui/zip.js";

export const translatedLocales = ["de", "es", "fr", "ja", "ko", "zh-cn", "zh-tw"];
export const englishCatalogs = ["package.nls.json", "l10n/bundle.l10n.json"];
export const translatedCatalog = (base, locale) => base.replace(/\.json$/, `.${locale}.json`);

export function verifyVsixCatalogs(bytes) {
  const archive = readZip(bytes);
  const files = englishCatalogs.flatMap((base) => [base, ...translatedLocales.map((locale) => translatedCatalog(base, locale))]);
  const missing = files.filter((file) => !archive.has(`extension/${file}`));
  if (missing.length) throw new Error(`The VSIX is missing localization catalogs: ${missing.join(", ")}`);
}
