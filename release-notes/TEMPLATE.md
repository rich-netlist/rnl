<!-- timeline-summary
{
  "en": "Describe the main released changes in one sentence."
}
-->

# Release name and version

Describe the resulting behavior and any migration steps. Replace the summary sentence
before release. For a standard release, include the same summary block in the annotated
spec tag's message. For Viewer/core, keep it in that version's Markdown release notes.

A Viewer release ends with its downloads, which `viewer-release.yml` attaches. Update the
version in the desktop viewer's twelve filenames and in the local and VS Code filenames below.

| File | Use |
| --- | --- |
| … | (the desktop viewer's twelve files, as in the last notes) |
| `rnl-viewer-local-X.Y.Z-linux-x86_64.tar.gz` | The local viewer for older enterprise Linux (CentOS 7, RHEL 8 and 9, any Linux x86_64 of kernel 3.2 or newer): one static program that serves this viewer on this computer and shows it in a browser; with `get-firefox.sh` for a computer whose browser is too old. |
| `rnl-viewer-local-X.Y.Z-linux-x86_64-with-packages.tar.gz` | The local viewer with the public packages beside the program. |
| `rnl-viewer-local-X.Y.Z-linux-x86_64-with-firefox.tar.gz` | The local viewer with the public packages and Mozilla's official, unmodified Firefox ESR beside the program. |
| `RNL-Viewer-X.Y.Z-vscode.vsix` | The universal VS Code extension with the public packages included. |
| `SHA256SUMS.txt` | SHA-256 checksums for the sixteen downloads. |
