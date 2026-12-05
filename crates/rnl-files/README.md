# rnl-files

The files of RNL documents on disk, for the `rnl` command ([`rnl-cli`](../rnl-cli/README.md)) and the viewers that read and write the user's files ([`rnl-viewer-files`](../rnl-viewer-files/src/lib.rs), the desktop app and the local program). What reads no files comes from [`rnl-view`](../rnl-view/README.md) and [`rnl-runtime`](../rnl-runtime/README.md).

- `codec`: the text encodings of a netlist (§3.1): UTF-8, with or without a BOM, or Latin-1, read as they are and written back in the encoding they were read in unless UTF-8 is asked for. See [Native output encoding](../../docs/output-encoding.md).
- `provider`: `FsProvider`, the files of the file system and the package directories given on the command line (16.2), searched as [`rnl-cli`](../rnl-cli/README.md) describes the lookup; with `confined_to`, files only within one folder, links followed. `path_str` is a path as text, with `/` between its parts on every system.
- `walk`: the files a viewer shows. `path_listing` lists those of a PATH folder, as lookup finds them, with the folders lookup searches for it (the folder, then with its sub-folders up to 500 of them, depth first and by name, version folders aside). `folder_files` lists those of a folder included in the Library (up to 8 levels of folders below it and 2000 files), walked with `rnl_view::folder::walk_folder` and given as a `Listing`: the files, the folder's name in `truncated` when it had more files than are listed, and `limit`. Neither lists what is hidden, enters a folder through a link, or lists a file whose link leads out of the folder; a file is listed by its suffix (`rnl_view::is_listed`). The desktop viewer and the local viewer list files with these.
- `atomic`: a file written whole or not at all (decision 0011). `write` writes the new bytes to a new file of the folder with the owner, group and mode of the old one and renames it over it; where a rename would change what the file is (other names, another owner, extended attributes or an ACL, a folder the user may not write in, a file held open on Windows), it writes in place, never into an emptied file, and puts the old bytes back on a failure. `write_own` replaces a file of a folder alone, as opening a project does. `rnl-viewer-files` gives it as `rnl_viewer_files::atomic`.

```bash
cargo test -p rnl-files
```
