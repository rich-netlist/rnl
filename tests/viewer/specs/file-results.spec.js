import { expect, test } from "@playwright/test";
import { outlineShape, readingHolds } from "../../../apps/viewer-ui/file-results.js";

test("the first spliced comment invalidates a reading that did not yet track its source", () => {
  const outline = { dialect: "spice", files: [], levels: [], roots: [], globals: [] };
  const before = outlineShape(outline);
  const withComment = outlineShape({ ...outline, spliced_comments: [2] });
  const kept = { result: { inputs: { files: [] } }, shape: before };

  expect(readingHolds(kept, new Map(), before, {})).toBe(true);
  expect(readingHolds(kept, new Map(), withComment, {})).toBe(false);

  const input = { path: "notes.inc", hash: "original" };
  const commented = { result: { inputs: { files: [input] } }, shape: withComment };
  expect(readingHolds(commented, new Map([["notes.inc", "original"]]), withComment, {})).toBe(true);
  expect(readingHolds(commented, new Map([["notes.inc", "changed"]]), withComment, {})).toBe(false);
  expect(readingHolds(commented, new Map([["notes.inc", "original"]]), before, {})).toBe(false);
});
