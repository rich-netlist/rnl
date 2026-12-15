# One-shot viewer panel

Use `rnl-viewer-local` or `rnl-viewer --serve` with a matching panel page. The first argument after the program or `--serve` selects the mode. Each invocation binds IPv4 loopback for one job and exits after its result or timeout. The ordinary viewer and its control service are separate.

1. Start `rnl-viewer-local --panel-push --no-browser amp.sp`. Open the URL on the first line in a trusted tab. The second line gives the port and key for that tab. Keep both lines private. Without `--no-browser` the program also asks the system browser to open the URL.
2. Leave the tab open. Supply the same port and key on subsequent calls. Use `RNL_PANEL_KEY` in the calling process or pass `--key KEY`. Use a fresh, unguessable key for a new tab. A new push to that tab takes `--port PORT --no-browser`.
3. Run `rnl-viewer-local --panel-pull --port PORT --keep` to inspect pending comments as JSON without clearing them. Omit `--keep` to acknowledge delivery. Only `--out FILE` writes a file. It takes at most one changed file, checks the original bytes against the destination, and requires a new destination for a new comment file. A conflict leaves the edits pending. Inspect the changes before considering `--force`.
4. Use `rnl-viewer-local --panel-exec --port PORT COMMAND` with the same `--arg` and `--json` syntax as `--control`. Give `--out FILE` for a binary export. This can replace that file.

Push waits 60 seconds by default, pull and exec 15. Override with `--timeout SEC`. Push supplies a snapshot of the entry, local includes, its comment files and local packages. The panel has no live file routes. Use only trusted static assets with `--site DIR`. There is no server-side session file. The URL fragment contains the key and can appear in browser history and screenshots.

For an existing file, a pull without `--force` checks the original SHA-256 before encoding, writes and syncs a temporary file beside the destination, then checks the destination's type, permissions and hash again before renaming. If the check fails, the page keeps its edits. The conditional save refuses files it cannot safely replace, including Linux and macOS files with extended attributes it cannot preserve. It never truncates the destination or falls back to an in-place write.

On Unix the file lock is advisory. On Windows the open handle excludes other writers but allows renames. On both systems a non-cooperating process can still replace the name or write to a replacement in the short interval between the final check and completion of the OS rename.

## Page contract

Use the same loopback host spelling and port for the page and its requests, including when forwarding a port. If present, `Origin` must match the HTTP origin of `Host` and `Sec-Fetch-Site` must be `same-origin`. Each header may occur only once.

Each request to `/panel/job` or `/panel/result` sends `X-RNL: 1`, a fresh URL-safe `X-RNL-Panel-Nonce`, and `X-RNL-Panel-Key` containing HMAC-SHA256 of `request:` followed by that nonce. Use the key as ASCII bytes. Check `X-RNL-Panel: 1` and `X-RNL-Panel-Proof` (HMAC-SHA256 of the nonce alone) before acting on a response. Both digests are lowercase hexadecimal. The challenge proves possession of the key. It does not encrypt or sign the body.

One GET claims the job. Further GETs return 204. POST a JSON object with the same `id`, `ok` and either `result` or `error` (64 MiB maximum). Only clear pending edits on a verified success with `ack: true`. For a successful pull to disk, use `baseHashes` keyed by the original page path to update the baseline even when keeping the edits. A file name sent by the page never selects a disk destination.
