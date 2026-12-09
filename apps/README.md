# apps

User-facing applications.

| Path | Content |
| --- | --- |
| [`desktop/`](desktop/README.md) | RNL Viewer: opens a netlist, draws its levels and lists its diagnostics. It can edit the text, solve a netlist as a preview and save a solved copy; it writes a file only when you have edited it and choose Save. |
| [`viewer-ui/`](viewer-ui/README.md) | The page of the viewers: the drawing, the netlist text, the problems and the hierarchy, behind a shell per platform. The desktop viewer and the web viewer show it. |
| [`web/`](web/README.md) | The web viewer: the same page in a browser, with the core as WebAssembly in a Worker. It opens files, a folder or a URL, and edits the text in memory: Save downloads the file shown. A static site, built with Node, and published on the project site at [rich-netlist.github.io/rnl/viewer/](https://rich-netlist.github.io/rnl/viewer/). |
| [`vscode/`](vscode/README.md) | RNL Viewer for VS Code: the same page in an editor of VS Code, beside a netlist's text, with the files of the workspace behind it; it draws the netlist again as soon as it changes on disk. Built with Node from the web viewer. |

See the [roadmap](../docs/roadmap.md) for planned work.
