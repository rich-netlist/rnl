// Keep the standalone manifest reader usable without loading WebAssembly.
export * from "./manifest.js";
import { ManifestError } from "./manifest.js";

/** Validate a base manifest and each successive patch on the already loaded core. */
export function mergeManifests(core, inputs) {
  try {
    if (!Array.isArray(inputs)) throw new ManifestError("Expected an array of manifest inputs.");
    const manifest = inputs.map(({ manifest, options }) => ({
      manifest: typeof manifest === "string" ? manifest : JSON.stringify(manifest),
      options,
    }));
    const answer = core.respond({ manifest });
    if (answer.manifest) return answer.manifest;
    const failure = answer.manifest_error;
    throw new ManifestError(failure?.message ?? answer.error ?? "The core did not return a manifest.", failure?.file);
  } catch (error) {
    if (error instanceof ManifestError) throw error;
    throw new ManifestError(error.message);
  }
}

/** Read and validate one Format 1, 2 or 3 input without fetching its files. */
export function parseManifest(core, input, options) {
  return mergeManifests(core, [{ manifest: input, options }]);
}

export const validateManifest = parseManifest;
