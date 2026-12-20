export * from "./manifest.js";
import type { Core, IncludeRule, PackageRule, SearchPath } from "./core.js";

export interface ManifestOptions {
  /**
   * Assigned by the host separately for the base and every patch.
   * local (default) is a user-opened file, agent a scoped local input, remote an HTTPS
   * manifest, archive an offline ZIP, embed an inline message and panel a pushed snapshot.
   */
  origin?: "local" | "agent" | "remote" | "archive" | "embed" | "panel";
  /** Directory for local/agent inputs or the full manifest URL for remote inputs. */
  base?: string;
  /** Host-assigned ZIP slot, default 0. */
  archiveId?: number;
}

export type TrustOrigin = "local-user" | "local-agent" | "remote" | "offline-archive" | "embed-inline" | "panel-snapshot" | "builtin";
export type PhysicalSource =
  | { kind: "local" | "builtin"; path: string }
  | { kind: "remote"; url: string }
  | { kind: "archive"; archive_id: number; member: string; origin_url?: string }
  | { kind: "inline"; key: string };

export interface ManifestPath extends Required<SearchPath> {
  anchored?: string;
  trust: TrustOrigin;
}

export interface SubcktTarget { to: string; definition?: string; symbol?: string; label?: string }
export interface RedirectTable {
  include?: Record<string, IncludeRule>;
  package?: Record<string, PackageRule>;
  subckt?: Record<string, ({ kind: "single" } & SubcktTarget) | { kind: "multi"; candidates: SubcktTarget[] }>;
}

export interface UnifiedFile {
  source:
    | { kind: "default" }
    | { kind: "src"; value: string }
    | { kind: "text"; text: string }
    | { kind: "member"; member: string; origin_url?: string };
  anchored_source?: PhysicalSource;
  /** Origin of the content provider. Use each file's own trust when resolving a merged manifest. */
  trust: TrustOrigin;
  base_dir?: string;
  sha256?: string;
  size?: number;
  format?: string;
  definitions?: string[];
  symbol?: string;
  label?: string;
  paths?: ManifestPath[];
  redirects?: RedirectTable;
  origin_unit_id?: string;
}

export interface UnitContext {
  id: string;
  logical_path: string;
  dir: string;
  entry: string;
  definitions: string[];
  symbol?: string;
  label?: string;
  uses: { name: string; target_unit_id: string; target_logical_path: string; definition: string; symbol?: string }[];
}

export interface UnifiedManifest {
  format: number;
  kind: "library" | "session";
  id?: string;
  name?: string | Record<string, string>;
  meta: Record<string, unknown>;
  entries: string[];
  leaves: string[];
  pool: string[];
  paths: ManifestPath[];
  redirects: RedirectTable;
  files: Record<string, UnifiedFile>;
  order?: string[];
  config: {
    file?: string;
    level?: string;
    auto_include?: boolean;
    include_std?: boolean;
    display?: Record<string, unknown>;
    display_ignored?: string[];
  };
  compat:
    | { mode: "native-format3" }
    | { mode: "format1"; archive: boolean; external_cross_search: boolean; force_full_verify: boolean; apply_auto_include_setting: boolean; raw_base?: string }
    | { mode: "format2"; units: Record<string, UnitContext>; entry_unit_ids: string[] };
  /** Origin of the base input. Individual files and search paths retain their own trust. */
  trust: TrustOrigin;
}

export type ManifestInput = string | object;
/** Synchronous, no I/O. Invalid inputs throw ManifestError. */
export declare function parseManifest(core: Core, input: ManifestInput, options?: ManifestOptions): UnifiedManifest;
export declare const validateManifest: typeof parseManifest;
/** A base in any supported format, followed by ordered Format 3 patches. */
export declare function mergeManifests(
  core: Core,
  inputs: readonly { manifest: ManifestInput; options?: ManifestOptions }[],
): UnifiedManifest;
