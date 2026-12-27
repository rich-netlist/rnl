//! `rnl`: check, draw and solve Rich Netlist documents.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use rnl_cli::dump;
use rnl_files::codec::{decode, encode, OutputEncoding};
use rnl_files::FsProvider;
use rnl_runtime::diag::{codes, Code, Severity, Sink};
use rnl_runtime::source::{Layered, MemoryProvider, Provider};
use rnl_runtime::Options;
use rnl_solve::solve::Target;
use rnl_view::BuildOptions;

mod comment_args;
mod manifest_input;
mod solver_args;
mod zip_archive;

const USAGE: &str = concat!(
    "usage:
  rnl --version                   print the core version and build commit
  rnl check FILE [options]          print the diagnostics and the drawing's geometry hints; exit 1 on errors or violations
  rnl render FILE -o DIR [options]  write one SVG per drawing level, or one PNG image with --png
  rnl dump FILE [options]           print the effective model and diagnostics as JSON
  rnl view FILE [options]           print the Document a viewer shows, as JSON
  rnl explain FILE REF [options]    print the usages and groups the object REF is in, such as #M1, &vdd,
                                    #M5:d or %dp1, written as RNL refers to it
  rnl groups FILE [options]         print the tree of groups of each level, with the parts each group
                                    holds directly
  rnl problem FILE [options]        print what a solver reads of each level, with its hash, as JSON
  rnl solve FILE -o DIR [options]   solve each drawing level and write its record of the solver back
  rnl solver-defaults [--json]      print the 0.4 solver's defaults as RNL named parameters; with
                                    --json the table of the solver's settings, objectives and stages
  rnl preview FILE [options]        print the solve as the desktop viewer previews it, as JSON; writes nothing
  rnl snapshot FILE [options]       print the editor interface's snapshot, as JSON
  rnl catalog [options]             print the symbols, definitions and sets of the packages, as JSON
  rnl formats                       print the formats a file can be read with, as JSON
  rnl strip-generated FILE -o OUT [options] write FILE without its type=\"generated\" records
  rnl write REQUEST.json -o OUT     write an edit transaction's ops into its netlist
  rnl replace-records FILE --level TITLE --records RECORDS (-o DIR | --in-place) [options]
                                    replace the RNL records of one level with the records in RECORDS
  rnl comments FILE [options]       print the comments of each level, in threads, with what each is
                                    about and where that is drawn
  rnl comment ACTION … [options]    write one change to the comments of a file: new, add, reply,
                                    resolve, reopen, edit or delete

FILE is a SPICE netlist, a Spectre netlist or a package file (.rnl), which is checked on its own;
catalog and formats take none. Without --dialect or --format, a netlist is SPICE or Spectre by its
lines: the first that only one of them reads decides (line 1 only when nothing else does, or when it
is a `simulator` statement); a file that no line decides is Spectre when it is .scs, else SPICE; a
`simulator lang=spectre` among the first 50 lines makes it Spectre's. A line that neither reads,
before any decides, is an error, and the file is read all the same.
A package file is one of the format rnl, told by its content:
its first record, at the start of a line, is a header record with @PACKAGE. A .rnl file is one too
when its first record starts a line or it is empty; one whose records are in comments is a netlist.
A file whose suffix marks a hardware description language (.va, .vams, .v, .vh, .sv, .svh, .vhd,
.vhdl) is not a netlist: its format is text, and it is not read, unless a format is set for it.
options:
  --path DIR          search packages and bare include filenames here; repeatable
  --confine DIR       read files only within the folder DIR: one outside it, as an include by an absolute
                      path, or one a link leads out to, is not found (check, dump, view and preview)
  --request           FILE is a solve request, JSON, as the WebAssembly solver takes it, and nothing is
                      read from disk: its entry, files, pool, package_dirs, search_paths, auto_include and
                      formats, read as every viewer reads them (check, dump, view and preview)
  --manifest PATH|URL load an RNL manifest (Format 1, 2 or 3 JSON, project ZIP, or https:// URL);
                      repeatable to merge patch manifests in order (mutually exclusive with --request)
  --entry PATH        select the entry logical path (or Format 2 unit id) inside --manifest
  --allow-network     allow fetching remote https:// manifests and files (disabled by default)
  --offline           forbid all network access (conflicts with --allow-network)
  --package-dir DIR   look for packages in DIR as well (16.2), its .rnl files; repeatable
  --no-std            do not use the standard package at the root (16.3)
  --include-std       add the standard package to a main file that has no USE-PACKAGE of it (off
                      by default)
  --std-version V     use version V of the standard package that --include-std adds; a version
                      pinned in a header record still comes first (16.3), and V not found is an
                      error only for the files that do not pin one. rnl solve does not take it
  --no-generated      read the netlist without its type=\"generated\" records, as a solver does (2.8)
  --ignore-circuit    let a record of the solver whose circuit has changed take effect all the same,
                      with no hint; the language reading is that it takes no effect (17)
  --dialect NAME      the format of FILE, spice, spectre, rnl or text, instead of guessing from it
  --format PATH=NAME  read the file PATH with the format NAME, spice, spectre, rnl or text; repeatable.
                      PATH is relative to the current directory or absolute, as FILE may be; one
                      that the netlist does not read is warned of. A file given none is read by its own
                      suffix and first lines, a .scs file or one with simulator lang=spectre as
                      Spectre, a package file as rnl, a .va file and the like as text, and FILE by
                      --dialect before them. A file set to rnl is a package that USE-PACKAGE finds
                      by name, before those of --package-dir, whatever its suffix; FILE set to rnl
                      is checked as a package file, an error when its header has no @PACKAGE
view options:
  --primitives        give each level's primitives, in scene units with y up
  --no-svg            leave out each level's SVG
  --flylines          draw the flylines (13.3, 13.7) of every net in the SVG and the primitives, to
                      check what is not wired; view, snapshot and render take it. Each is a group of
                      class \"flyline\" in the SVG
  --hints             give each level its geometry hints, as check prints them; experimental
  --status            give each level its solve status: fixed, unsolved, solved or stale
  --constraints       give each level its constraints after expansion, what a solver takes in, tied
                      to the Document's objects; experimental, not promised to stay as it is
  --file F            print the reading of the file F of the document alone, as a viewer that reads
                      one file at a time gets it: the Document of its levels, the subcircuits they
                      instantiate and what the reading depends on
  --bind SUBCKT       show the parameters of the subcircuit SUBCKT with the values --param gives
  --param NAME=VALUE  a value for a parameter of the subcircuit --bind names, as text; repeatable.
                      Only the Document's lists of parameters change; nothing drawn does
dump options:
  --file F            build only the levels written in the file F of the document, as the reading of
                      the whole document builds them; the rest is read as for the whole document
  --each-file         read each file of the document alone, as --file does, and compare it with the
                      reading of the whole document, both with what a solver reads of the levels:
                      print the differences and the times as JSON, and exit 1 on any difference
render options:
  --png               write a PNG image of each level instead of its SVG, drawn by the command
                      itself with the fonts it holds, so that it needs no font of the computer:
                      Latin, Greek, the signs of schematics, CJK punctuation and the 3755 common
                      hanzi of GB 2312; a character they do not map is drawn as an empty box, with
                      a warning that names it
  --font FILE         with --png, draw the characters the fonts held do not map in the font of
                      FILE (OpenType, TrueType or a collection), so that the image is the same
                      wherever that file is; repeatable, the first that maps a character draws it
  --scale N           the pixels of the PNG image for a unit of the SVG, 2 by default; at most 16
  --net-names         write the name of each connected part of every net over the drawing, as a
                      viewer's View > Show Net Names does: grey, in a group of class \"net-labels\"
  --skip-empty        do not write an SVG or PNG for levels with no drawn items, wires, shapes,
                      annotations or texts (or selected comments / enabled flylines)
render options for inspection (all disabled by default):
  --comments          overlay comment marks and thread counts
  --comment-status open|resolved|all  overlay threads by status (default: all)
  --comment ID        draw only this comment; --crop context frames its marks and anchor
  --layer NAME        overlay this comment layer (default, red, orange, blue, green or a custom name)
  --dark              use dark paper for a comment overlay
  --level TITLE       select a drawing level; --host N uses its zero-based host index
  --source FILE       restrict comments to the record file shown by comments
  --usages MODE       usage frames: semantic (no drawing of their own) or all
  --currents          show in/out terminal currents, including explicit subcircuit port symbols
  --usage-roles       show role labels on enabled usage frames
  --overlay-style FILE  JSON: palette, width, dashes, current_color; independent of RNL styles
",
    solver_args::usage!(),
    "saving options (solve, strip-generated and replace-records only):
  --encoding MODE     preserve (default) or utf8; UTF-8 adds a BOM only to protect leading U+FEFF
                      copied includes that are not rewritten retain their original bytes
explain options:
  --level TITLE       look for REF only in the level with this title: a subcircuit name, or the
                      file name; otherwise in every level, each that has it in turn
  --json              print the usages as JSON
  one line for each usage: the roles the object fills · the usage · its definition · where it is
  written · where it comes from (written, a rule, a definition's body, written back by a solver) ·
  in effect, failed, overridden or disabled, with the reason; the usages that contain it follow,
  indented. A failed application, which made no usage, is listed too
groups options:
  --level TITLE       only the level with this title: a subcircuit name, or the file name
  --all               name each virtual part too, not only count them
  --json              print the trees as JSON, every virtual part named
  each level is a tree, as the solver lays it out (11.5): the level, (level), with the parts in no
  group, then each group under the smallest group that holds it, a line for each: its name, the
  devices it holds directly, those of no group under it, and how many virtual parts (usages with a
  symbol of their own: ports, grounds, dots), then its number of devices and, in brackets, where it
  is written. A group a definition's body makes is named by the usage and the definition,
  %amp1 · $TRANSCONDUCTOR_Z_AMPLIFIER, and where the file applies it. The groups outside the tree follow: one with the members of
  another, one that CROSSES another (they share members and neither holds the other), one with no
  member with a place of its own, one turned off. rnl check hints at a node of more than 20 devices
snapshot options:
  --parts LIST        the parts to give, of drawing, host and model; host,model by default
catalog options (the packages are those of --package-dir and the bundled ones, each read as rnl
check reads a package file, with --no-std and --std-version):
  --package NAME      only the packages of this name; repeatable
  --all-versions      every version of each package, not only the newest
write:
  REQUEST.json is {\"dialect\", \"netlist\", \"author\", \"ops\"}, the ops as the editor interface
  draft writes them; --dialect (spice by default) and --author NAME give the fields it leaves out
replace-records options (FILE may have RNL records already; -o DIR or --in-place is needed, as for solve):
  --level TITLE       the level whose records are replaced, a subcircuit name or the file name; needed
  --records FILE      the new records, RNL source without comment markers: one or more @RNL(...) {...},
                      the level's whole new drawing; needed
  every record of the level in the file that holds it goes, authored or type=\"generated\"; the header
  record, the comment records, the records of other levels and every other line stay as they are. The new records are
  written at the end of the level's own text, behind the comment marker of the file. It refuses,
  writing nothing, with a message that begins with the kind of the refusal, and exits with 1, where no
  level has the title or several do, where the level has no place for a record (in a region written
  to be encrypted, for one), where the records would come before the header record of the file, where
  the file declares a language version that is not interpreted, and where the records given do not
  read: the netlist is read again with them, and an error in their lines refuses
comments options:
  --summary           show counts, bounds and nearby objects instead of point arrays
  --with-marks        add mark statements, offsets and scene points to --summary
  --with-context      add revision hashes, object geometry and source excerpts to --summary
  --json-out FILE     write JSON to FILE instead of stdout (implies --json)
  --id ID             select one comment; --source FILE and --host N disambiguate records and levels
  --layer NAME        select one comment layer
  --level TITLE       only the level with this title: a subcircuit name, or the file name
  --json              print the comments of each level as JSON, as rnl view gives them
  each comment is a line: its id · open or resolved · what it is about and where that is drawn ·
  who wrote it · when · its file and line · its marks; its words follow, and the replies to it,
  indented. A level is listed when it has a comment, or when --level names it
comment (FILE, the file changed, is the netlist or a comment file that includes it; the command
knows no name for a comment file and writes only where it is told):
  rnl comment new SOURCE --out FILE   write a new comment file for the netlist SOURCE: a title, the
                                      include of SOURCE and a header record; FILE that is there
                                      already is not changed
  rnl comment add --into FILE [--text TEXT] [--layer NAME] [--level TITLE] [--scope SUBCKT] [--anchor REF]
                  [--by NAME] [--mark GRAPHIC]… [--marks-at anchor|scene]   add a comment at the
                                      end of the level, the file level by default; --mark,
                                      repeatable, is a graphic of its body, its points offsets from
                                      the anchor, or with --marks-at scene in the level's
                                      coordinates, made offsets from where the anchor is drawn
  rnl comment reply ID --into FILE --text TEXT [--by NAME] [--resolve]
  rnl comment resolve ID --into FILE  and rnl comment reopen ID --into FILE
  rnl comment edit ID --into FILE [--text TEXT] [--layer NAME] [--mark GRAPHIC … | --clear-marks] [--marks-at anchor|scene]
  rnl comment delete ID --into FILE   the comment goes, with the replies of its thread
  FILE is written over, in the encoding it was read in, and only the comment's lines change. A new
  comment has a new id and the time, UTC to the minute; resolve, reopen and edit set modified. It
  refuses, writing nothing, printing the kind of the refusal and exiting with 1, where the id is
  not in FILE, the comment or the level is in another file, a token that is not a string fits on
  no line (a long text is written in pieces), the level has no place for a record, or the comment
  does not read"
);

#[derive(Default)]
struct ReviewArgs {
    filter: rnl_view::review::Filter,
    summary: bool,
    details: rnl_view::review::SummaryOptions,
    json_out: Option<PathBuf>,
    marks: bool,
    crop: bool,
    dark: bool,
}

struct Args {
    review: ReviewArgs,
    overlays: rnl_view::OverlayOptions,
    command: String,
    file: PathBuf,
    out: Option<PathBuf>,
    package_dirs: Vec<PathBuf>,
    search_paths: Vec<PathBuf>,
    /// `--confine`: the one folder files are read from.
    confine: Option<PathBuf>,
    std: bool,
    include_std: bool,
    /// Whether `--no-std` or `--include-std` was explicitly passed on the command line.
    std_explicit: bool,
    std_version: Option<String>,
    generated: bool,
    /// `--ignore-circuit`: records of the solver take effect whatever their `circuit` (17).
    ignore_circuit: bool,
    dialect: Option<String>,
    /// `--format`: the formats set for files by path.
    formats: BTreeMap<String, String>,
    svg: bool,
    primitives: bool,
    /// `--flylines`.
    flylines: bool,
    /// `render`'s `--net-names`.
    net_names: bool,
    /// `render`'s `--skip-empty`.
    skip_empty: bool,
    /// `render`'s `--png`, and its `--scale`.
    png: bool,
    scale: f32,
    /// `render`'s `--font` files, in order.
    fonts: Vec<PathBuf>,
    /// `view`'s `--hints`.
    hints: bool,
    status: bool,
    /// `view`'s `--constraints`.
    constraints: bool,
    level: Option<String>,
    /// The options of `problem`, `solve` and `preview`.
    solver: solver_args::SolverArgs,
    author: Option<String>,
    /// `replace-records`' `--records`: the file of the new records.
    records: Option<PathBuf>,
    parts: Option<String>,
    /// `--package`: the names `catalog` lists; every name when there are none.
    packages: Vec<String>,
    all_versions: bool,
    /// `--request`: FILE is a solve request, JSON.
    request: bool,
    /// `--manifest`: repeatable manifest paths, project ZIPs, or URLs merged in order.
    manifests: Vec<String>,
    /// `--entry`: logical path (or Format 2 unit id) selected within `--manifest`.
    entry: Option<String>,
    /// `--allow-network`: opt in to fetching remote HTTPS resources (off by default).
    allow_network: bool,
    /// `--offline`: explicitly forbid all network access (conflicts with `--allow-network`).
    offline: bool,
    encoding: OutputEncoding,
    /// `explain`'s REF, and `--json`.
    reference: Option<String>,
    json: bool,
    /// `groups`' `--all`: name every virtual part.
    all: bool,
    /// `view`'s `--bind` and `--param`.
    bind: Option<rnl_view::Bind>,
    /// `dump`'s, `view`'s, `solve`'s and `preview`'s `--file`: the file whose levels alone are
    /// built.
    only_file: Option<String>,
    /// `dump`'s `--each-file`.
    each_file: bool,
    /// `comment`'s action and options.
    comment: comment_args::CommentArgs,
}

/// What the `rnl` command says of its own, printed as `error: RNL8010 cli-option-needs-value: …`:
/// its kind, and its text. A message of a library the command calls has no kind yet and is printed
/// without one.
pub(crate) struct Said {
    code: Option<Code>,
    text: String,
}

impl Said {
    pub(crate) fn new(code: Code, text: impl Into<String>) -> Said {
        Said { code: Some(code), text: text.into() }
    }
}

impl From<String> for Said {
    fn from(text: String) -> Said {
        Said { code: None, text }
    }
}

impl From<(Code, String)> for Said {
    fn from((code, text): (Code, String)) -> Said {
        Said { code: Some(code), text }
    }
}

impl From<&str> for Said {
    fn from(text: &str) -> Said {
        Said { code: None, text: text.into() }
    }
}

impl std::fmt::Display for Said {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.code {
            Some(code) => write!(f, "{code}: {}", self.text),
            None => f.write_str(&self.text),
        }
    }
}

/// An option that is last on the command line, or whose value has the wrong shape.
pub(crate) fn needs(text: &str) -> Said {
    Said::new(codes::CLI_OPTION_NEEDS_VALUE, text)
}

/// An `--encoding` that is neither preserve nor utf8.
fn unknown_encoding(text: String) -> Said {
    Said::new(codes::CLI_ENCODING_UNKNOWN, text)
}

/// The commands, as `run` takes them.
const COMMANDS: [&str; 18] = [
    "solver-defaults",
    "check",
    "dump",
    "problem",
    "view",
    "explain",
    "groups",
    "snapshot",
    "formats",
    "catalog",
    "render",
    "solve",
    "preview",
    "strip-generated",
    "write",
    "replace-records",
    "comments",
    "comment",
];

/// What `rnl upgrade` says: the command that wrote a file of 0.2 or 0.3 in 0.4 is a command of the
/// cores of 0.5.x, the last of which is 0.5.7, and not of this one, which reads only 0.4 (16.1).
const UPGRADE_GONE: &str = "rnl upgrade is not a command of this core, which reads only the language 0.4: \
     core 0.5.7, the last core that reads 0.2 and 0.3, has it, and writes a file of 0.2 or 0.3 in 0.4";

fn parse_args() -> Result<Args, Said> {
    let mut it = std::env::args().skip(1);
    let command = it.next().ok_or_else(|| Said::new(codes::CLI_USAGE, USAGE))?;
    if command == "upgrade" {
        return Err(Said::new(codes::CLI_UNKNOWN_COMMAND, UPGRADE_GONE));
    }
    if !COMMANDS.contains(&command.as_str()) && !command.starts_with('-') {
        return Err(Said::new(codes::CLI_UNKNOWN_COMMAND, format!("unknown command {command}\n{USAGE}")));
    }
    let mut positional = Vec::new();
    let mut written_options = Vec::new();
    let mut json = false;
    let mut all = false;
    let mut request = false;
    let mut manifests = Vec::new();
    let mut entry = None;
    let mut allow_network = false;
    let mut offline = false;
    let mut constraints = false;
    let mut bind_subckt: Option<String> = None;
    let mut bind_params: BTreeMap<String, String> = BTreeMap::new();
    let mut out = None;
    let mut package_dirs = Vec::new();
    let mut search_paths = Vec::new();
    let mut confine = None;
    let mut std = true;
    let mut include_std = false;
    let mut std_explicit = false;
    let mut std_version = None;
    let mut generated = true;
    let mut ignore_circuit = false;
    let mut dialect = None;
    let mut formats = BTreeMap::new();
    let (mut svg, mut primitives, mut status) = (true, false, false);
    let (mut flylines, mut hints, mut net_names, mut skip_empty) = (false, false, false, false);
    let (mut png, mut scale) = (false, None);
    let mut fonts = Vec::new();
    let mut level = None;
    let mut solver = solver_args::SolverArgs::default();
    let mut author = None;
    let mut records = None;
    let mut parts = None;
    let mut packages = Vec::new();
    let mut all_versions = false;
    let mut review = ReviewArgs::default();
    let mut overlays = rnl_view::OverlayOptions::default();
    let mut overlay_args = false;
    let mut encoding = None;
    let mut only_file = None;
    let mut each_file = false;
    let mut comment = comment_args::CommentArgs::default();
    while let Some(a) = it.next() {
        if a.starts_with('-') {
            written_options.push(a.clone());
        }
        match a.as_str() {
            "--summary" => review.summary = true,
            "--with-marks" => review.details.with_marks = true,
            "--with-context" => review.details.with_context = true,
            "--json-out" => {
                review.json_out = Some(it.next().ok_or_else(|| needs("--json-out needs a file"))?.into());
                json = true;
            }
            "--comments" => review.marks = true,
            "--comment-status" => {
                use rnl_view::review::CommentStatus;
                review.filter.status = Some(match it.next().as_deref() {
                    Some("open") => CommentStatus::Open,
                    Some("resolved") => CommentStatus::Resolved,
                    Some("all") => CommentStatus::All,
                    _ => return Err(needs("--comment-status takes open, resolved or all")),
                });
                review.marks = true;
            }
            "--dark" => review.dark = true,
            "--comment" | "--id" => review.filter.id = Some(it.next().ok_or_else(|| needs("give a comment id"))?),
            "--layer" if command != "comment" => {
                review.filter.layer = Some(it.next().ok_or_else(|| needs("--layer needs a name"))?)
            }
            "--source" => review.filter.source = Some(it.next().ok_or_else(|| needs("--source needs a file"))?),
            "--host" => {
                review.filter.host =
                    Some(it.next().and_then(|n| n.parse().ok()).ok_or_else(|| needs("--host needs a level index"))?)
            }
            "--crop" => {
                if it.next().as_deref() != Some("context") {
                    return Err(needs("--crop takes context"));
                }
                review.crop = true;
            }
            "--usages" => {
                overlay_args = true;
                overlays.usages = match it.next().as_deref() {
                    Some("all") => rnl_view::UsageMode::All,
                    Some("semantic") => rnl_view::UsageMode::Semantic,
                    _ => return Err(needs("--usages needs all or semantic")),
                };
            }
            "--currents" => {
                overlay_args = true;
                overlays.currents = true;
            }
            "--usage-roles" => {
                overlay_args = true;
                overlays.roles = true;
            }
            "--overlay-style" => {
                overlay_args = true;
                let path = it.next().ok_or_else(|| needs("--overlay-style needs a JSON file"))?;
                let text = rnl_files::read_text_bounded(&path)
                    .map_err(|e| Said::new(codes::CLI_OVERLAY_STYLE_UNREADABLE, format!("{path}: {e}")))?;
                overlays.style = serde_json::from_str(&text)
                    .map_err(|e| Said::new(codes::CLI_OVERLAY_STYLE_UNREADABLE, format!("{path}: {e}")))?;
            }
            "-o" | "--out" => out = Some(PathBuf::from(it.next().ok_or_else(|| needs("-o needs a path"))?)),
            "--package-dir" => {
                package_dirs.push(PathBuf::from(it.next().ok_or_else(|| needs("--package-dir needs a directory"))?))
            }
            "--path" => {
                let dir = PathBuf::from(it.next().ok_or_else(|| needs("--path needs a directory"))?);
                package_dirs.push(dir.clone());
                search_paths.push(dir);
            }
            "--confine" => {
                confine = Some(PathBuf::from(it.next().ok_or_else(|| needs("--confine needs a directory"))?))
            }
            "--no-std" => {
                std = false;
                include_std = false;
                std_explicit = true;
            }
            "--include-std" => {
                std = true;
                include_std = true;
                std_explicit = true;
            }
            "--std-version" => {
                std_version = Some(it.next().ok_or_else(|| needs("--std-version needs a version, such as 0.4"))?)
            }
            "--no-generated" => generated = false,
            "--ignore-circuit" => ignore_circuit = true,
            "--dialect" => {
                dialect = Some(it.next().ok_or_else(|| needs("--dialect needs spice, spectre, rnl or text"))?)
            }
            "--format" => {
                let set = it.next().ok_or_else(|| needs("--format needs PATH=NAME, such as models.inc=spectre"))?;
                let (path, name) = set
                    .rsplit_once('=')
                    .ok_or_else(|| needs("--format needs PATH=NAME, such as models.inc=spectre"))?;
                formats.insert(path.to_string(), name.to_string());
            }
            "--no-svg" => svg = false,
            "--primitives" => primitives = true,
            "--flylines" => flylines = true,
            "--net-names" => net_names = true,
            "--skip-empty" => skip_empty = true,
            "--png" => png = true,
            "--font" => fonts.push(PathBuf::from(it.next().ok_or_else(|| needs("--font needs a font file"))?)),
            "--scale" => {
                let n = it.next().ok_or_else(|| needs("--scale needs a number, such as 2"))?;
                scale = match n.parse::<f32>() {
                    Ok(n) if n > 0.0 && n <= 16.0 => Some(n),
                    _ => return Err(needs("--scale needs a number above 0 and at most 16, such as 2")),
                };
            }
            "--hints" => hints = true,
            "--status" => status = true,
            "--constraints" => constraints = true,
            "--level" => level = Some(it.next().ok_or_else(|| needs("--level needs a title"))?),
            "--author" => author = Some(it.next().ok_or_else(|| needs("--author needs a name"))?),
            "--records" => records = Some(PathBuf::from(it.next().ok_or_else(|| needs("--records needs a file"))?)),
            "--parts" => parts = Some(it.next().ok_or_else(|| needs("--parts needs a list, such as host,model"))?),
            "--package" => {
                packages.push(it.next().ok_or_else(|| needs("--package needs a name, such as rnl-std-basic"))?)
            }
            "--all-versions" => all_versions = true,
            "--json" => json = true,
            "--file" => only_file = Some(it.next().ok_or_else(|| needs("--file needs a file of the document"))?),
            "--each-file" => each_file = true,
            "--all" => all = true,
            "--request" => request = true,
            "--manifest" => manifests.push(it.next().ok_or_else(|| needs("--manifest needs a file path, ZIP or URL"))?),
            "--entry" => entry = Some(it.next().ok_or_else(|| needs("--entry needs a logical path in the manifest"))?),
            "--allow-network" => allow_network = true,
            "--offline" => offline = true,
            "--bind" => bind_subckt = Some(it.next().ok_or_else(|| needs("--bind needs a subcircuit name"))?),
            "--param" => {
                let set = it.next().ok_or_else(|| needs("--param needs NAME=VALUE, such as w=2u"))?;
                let (name, value) =
                    set.split_once('=').ok_or_else(|| needs("--param needs NAME=VALUE, such as w=2u"))?;
                bind_params.insert(name.to_string(), value.to_string());
            }
            "--encoding" => {
                encoding = Some(
                    it.next()
                        .ok_or_else(|| needs("--encoding needs preserve or utf8"))?
                        .parse()
                        .map_err(unknown_encoding)?,
                )
            }
            _ if a.starts_with("--encoding=") => encoding = Some(a[11..].parse().map_err(unknown_encoding)?),
            _ if solver.take(&a, &mut it)? => {}
            _ if comment.take(&a, &mut it)? => {}
            _ if a.starts_with('-') => {
                return Err(Said::new(codes::CLI_UNKNOWN_OPTION, format!("unknown option {a}\n{USAGE}")))
            }
            _ => positional.push(a),
        }
    }
    for option in &written_options {
        let commands: &[&str] = match option.as_str() {
            "--level" => &[
                "problem",
                "solve",
                "preview",
                "explain",
                "groups",
                "replace-records",
                "comments",
                "comment",
                "render",
            ],
            "--summary" | "--id" | "--with-marks" | "--with-context" | "--json-out" => &["comments"],
            "--comments" | "--comment-status" | "--comment" | "--crop" | "--dark" => &["render"],
            "--layer" => &["comment", "comments", "render"],
            "--source" | "--host" => &["comments", "render"],
            "--parts" => &["snapshot"],
            "--author" => &["write"],
            "--report" => &["solve"],
            "--in-place" => &["solve", "replace-records"],
            "--solver-options" | "--solver-config" | "--solver-opt" => &["problem", "solve", "preview"],
            "--progress=json" | "--respace" | "--timeall" | "--junction-work" => &["solve", "preview"],
            "--confine" | "--request" => &["check", "dump", "view", "preview"],
            "--manifest" | "--entry" | "--allow-network" | "--offline" => &[
                "check", "dump", "view", "explain", "groups", "snapshot", "render", "problem", "solve", "preview",
                "comments", "catalog",
            ],
            "--progress" | "--check" | "--with-comments" | "--external-solver" | "--external-arg"
            | "--external-timeout" => &["solve"],
            "--previous" | "--solver-input" => &["problem"],
            "--png" | "--scale" | "--font" | "--net-names" | "--skip-empty" => &["render"],
            "--all" => &["groups"],
            "--file" => &["dump", "view", "solve", "preview"],
            "--each-file" => &["dump"],
            "--primitives" | "--no-svg" | "--status" => &["view", "snapshot"],
            "--flylines" => &["view", "snapshot", "render"],
            "--hints" => &["view"],
            "--package" | "--all-versions" => &["catalog"],
            "-o" | "--out" => &["render", "solve", "strip-generated", "write", "replace-records", "comment"],
            _ => continue,
        };
        if !commands.contains(&command.as_str()) {
            return Err(Said::new(
                codes::CLI_OPTION_WRONG_COMMAND,
                format!("{option} is not an option of {command}; accepted by {}", commands.join(", ")),
            ));
        }
    }
    if !review.summary && (review.details.with_marks || review.details.with_context) {
        return Err(Said::new(codes::CLI_COMMAND_NEEDS_OPTION, "--with-marks and --with-context require --summary"));
    }
    if request && !manifests.is_empty() {
        return Err(Said::new(codes::CLI_OPTION_WRONG_COMMAND, "--request and --manifest cannot be used together"));
    }
    if allow_network && offline {
        return Err(Said::new(
            codes::CLI_OPTION_WRONG_COMMAND,
            "--allow-network and --offline cannot be used together",
        ));
    }
    if entry.is_some() && manifests.is_empty() {
        return Err(Said::new(codes::CLI_COMMAND_NEEDS_OPTION, "--entry requires --manifest"));
    }
    if let Some(name) = &dialect {
        rnl_view::validate_format(name, "--dialect")
            .map_err(|message| Said::new(codes::VIEW_FORMAT_UNKNOWN, message))?;
    }
    // explain takes FILE and REF (or just REF with --manifest); another command takes FILE (optional with --manifest)
    let reference = if command == "explain" {
        if !manifests.is_empty() {
            if positional.len() == 1 || (positional.len() == 2 && entry.is_none()) {
                positional.pop()
            } else {
                let text = format!(
                    "rnl explain --manifest takes REF (and optional --entry PATH), such as rnl explain --manifest design.rnl.json '#M1'\n{USAGE}"
                );
                return Err(Said::new(codes::CLI_EXPLAIN_ARGS, text));
            }
        } else {
            if positional.len() != 2 {
                let text = format!("rnl explain takes FILE and REF, such as rnl explain top.sp '#M1'\n{USAGE}");
                return Err(Said::new(codes::CLI_EXPLAIN_ARGS, text));
            }
            positional.pop()
        }
    } else {
        None
    };
    if !manifests.is_empty() && entry.is_some() && !positional.is_empty() {
        return Err(Said::new(
            codes::CLI_OPTION_WRONG_COMMAND,
            "cannot pass both positional FILE and --entry with --manifest",
        ));
    }
    // comment takes its action, and its file from --into or after new
    let comment_file = comment.check(&command, &mut positional, level.is_some(), out.is_some())?;
    let file = positional.pop().map(PathBuf::from).or(comment_file);
    if solver.check && out.is_some() {
        let text = "solve --check solves and writes nothing, so it takes no -o";
        return Err(Said::new(codes::CLI_OPTION_WRONG_COMMAND, text));
    }
    if json && command == "solve" && !solver.check {
        return Err(Said::new(codes::CLI_OPTION_WRONG_COMMAND, "--json is an option of solve only with --check"));
    }
    if json && !matches!(command.as_str(), "explain" | "groups" | "solve" | "solver-defaults" | "comments") {
        let text = "--json is an option of explain, groups, solver-defaults and comments";
        return Err(Said::new(codes::CLI_OPTION_WRONG_COMMAND, text));
    }
    if constraints && command != "view" {
        let text = "--constraints is an option of view; rnl problem prints what a solver reads";
        return Err(Said::new(codes::CLI_OPTION_WRONG_COMMAND, text));
    }
    if (bind_subckt.is_some() || !bind_params.is_empty()) && command != "view" {
        return Err(Said::new(codes::CLI_OPTION_WRONG_COMMAND, "--bind and --param are options of view"));
    }
    if !bind_params.is_empty() && bind_subckt.is_none() {
        let text = "--param needs --bind SUBCKT, the subcircuit whose parameters it gives";
        return Err(Said::new(codes::CLI_PARAM_NEEDS_BIND, text));
    }
    let bind = bind_subckt.map(|subckt| rnl_view::Bind { subckt, params: bind_params });
    solver.check(&command)?;
    if overlay_args && command != "render" {
        return Err(Said::new(codes::CLI_OPTION_WRONG_COMMAND, "overlay options are options of render"));
    }
    overlays.validate_coded()?;
    if encoding.is_some() && !matches!(command.as_str(), "solve" | "strip-generated" | "replace-records" | "comment") {
        let text = "--encoding is only for solve, strip-generated, replace-records and comment";
        return Err(Said::new(codes::CLI_OPTION_WRONG_COMMAND, text));
    }
    if records.is_some() && command != "replace-records" {
        return Err(Said::new(codes::CLI_OPTION_WRONG_COMMAND, "--records is an option of replace-records"));
    }
    // the catalog reads the package directories and the bundled packages, not a file
    let file = match (command.as_str(), file) {
        ("catalog" | "formats" | "solver-defaults", None) => PathBuf::new(),
        // solve --check without FILE checks the command line's settings alone
        ("solve", None) if solver.check => PathBuf::new(),
        // with --manifest, the entry comes from --entry or the manifest's default entry
        (_, None) if !manifests.is_empty() => PathBuf::new(),
        (c @ ("catalog" | "formats" | "solver-defaults"), Some(f)) => {
            let text = format!("rnl {c} takes no FILE, not {}\n{USAGE}", f.display());
            return Err(Said::new(codes::CLI_COMMAND_TAKES_NO_FILE, text));
        }
        (_, file) => file.ok_or_else(|| Said::new(codes::CLI_USAGE, USAGE))?,
    };
    let formats = if request || !manifests.is_empty() {
        formats
    } else if command == "catalog" {
        // Without an entry file there is no reference directory. Use the
        // same absolute spelling for directory listings and format keys.
        for dir in &mut package_dirs {
            *dir = std::path::absolute(&*dir).map_err(io)?;
        }
        formats
            .into_iter()
            .map(|(path, name)| {
                let absolute = std::path::absolute(path).map_err(io)?;
                Ok((rnl_files::path_str(&absolute), name))
            })
            .collect::<Result<_, Said>>()?
    } else {
        formats.into_iter().map(|(path, name)| (format_path(&path, &file), name)).collect()
    };
    if review.crop && review.filter.id.is_none() {
        return Err(needs("--crop context needs --comment ID"));
    }
    review.filter.level = level.clone();
    review.marks |= review.filter.id.is_some() || review.filter.layer.is_some() || review.filter.source.is_some();
    if review.dark && !review.marks {
        return Err(needs("--dark needs --comments, --comment-status, --comment or --layer"));
    }
    Ok(Args {
        review,
        overlays,
        command,
        file,
        out,
        package_dirs,
        search_paths,
        confine,
        std,
        include_std,
        std_explicit,
        std_version,
        generated,
        ignore_circuit,
        dialect,
        formats,
        svg,
        primitives,
        flylines,
        net_names,
        skip_empty,
        png,
        scale: scale.unwrap_or(2.0),
        fonts,
        hints,
        status,
        constraints,
        level,
        solver,
        author,
        records,
        parts,
        packages,
        all_versions,
        request,
        manifests,
        entry,
        allow_network,
        offline,
        encoding: encoding.unwrap_or_default(),
        reference,
        json,
        all,
        bind,
        only_file,
        each_file,
        comment,
    })
}

/// The stack the command runs on: the same on every platform, whatever the main thread has, such
/// as 1 MiB on Windows, so that a record nested as deep as the runtime reads
/// (`rnl_runtime::syntax::NESTING_LIMIT`) reads in a debug build too.
const STACK: usize = 8 << 20;

fn main() -> ExitCode {
    // named as the main thread is, so that what a panic or an overflow says reads the same
    let thread = std::thread::Builder::new().name("main".into()).stack_size(STACK).spawn(command);
    let thread = thread.expect("the thread of the command starts");
    thread.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

fn command() -> ExitCode {
    let argv: Vec<_> = std::env::args().skip(1).collect();
    if argv == ["--version"] || argv == ["-V"] {
        println!("rnl {} ({})", rnl_solve::CORE_VERSION, rnl_solve::BUILD_COMMIT);
        return ExitCode::SUCCESS;
    }
    // asked for, the usage is the answer, not an error
    if argv.first().is_some_and(|a| a == "-h" || a == "--help") {
        print!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    match parse_args().and_then(|args| run(&args)) {
        Ok(code) => code,
        Err(said) => {
            eprintln!("error: {said}");
            ExitCode::from(2)
        }
    }
}

/// The runtime's options the command line gives.
fn options(args: &Args) -> Options {
    Options {
        std: args.std,
        include_std: args.include_std,
        std_version: args.std_version.clone(),
        generated: args.generated,
        ignore_circuit: args.ignore_circuit,
        ..Options::default()
    }
}

/// [`options`], with the effective standard-package defaults, bindings and leaves of the input.
fn options_in(args: &Args, input: &OpenedInput<'_>) -> Options {
    Options {
        std: input.std,
        include_std: input.include_std,
        bindings: input.bindings.clone(),
        leaves: input.leaves.clone(),
        ..options(args)
    }
}

/// Prefer a fatal manifest/network error recorded by `input` over a generic read error.
fn map_input_err<T>(result: Result<T, String>, input: &OpenedInput<'_>) -> Result<T, Said> {
    match result {
        Ok(value) => {
            if let Some(fatal) = input.fatal_error() {
                return Err(fatal);
            }
            Ok(value)
        }
        Err(msg) => Err(input.fatal_error().unwrap_or_else(|| Said::from(msg))),
    }
}

/// The path of a `--format` as the reading names the files of `file`: an include resolves against
/// the directory of `file`, relative when `file` is and absolute when it is, so the path is made
/// absolute for an absolute `file`, and relative to the current directory, when it is in it, for a
/// relative one.
fn format_path(path: &str, file: &std::path::Path) -> String {
    let p = PathBuf::from(path);
    let p = if file.is_absolute() {
        std::path::absolute(&p).unwrap_or(p)
    } else {
        // the current directory compared as the file system compares paths, by case or not
        let key = |p: &std::path::Path| rnl_files::FsProvider::new(&[]).path_key(&rnl_files::path_str(p));
        let cwd = std::env::current_dir().map(|d| format!("{}/", key(&d).trim_end_matches('/')));
        match cwd {
            Ok(dir) if key(&p).starts_with(&dir) => {
                let skip = rnl_files::path_str(&p).chars().take(dir.chars().count()).map(char::len_utf8).sum::<usize>();
                PathBuf::from(&rnl_files::path_str(&p)[skip..])
            }
            _ => p,
        }
    };
    rnl_files::path_str(&p)
}

/// What `--request` reads: a solve request as the WebAssembly solver takes it, the files in it
/// ([`rnl_view::RequestFiles`]).
#[derive(serde::Deserialize)]
struct SolveRequest {
    entry: String,
    dialect: Option<String>,
    #[serde(default)]
    formats: BTreeMap<String, String>,
    /// With `--level`, the file of the document the level is written in, as `--file` gives it.
    #[serde(default)]
    file: Option<String>,
    /// The names bound to subcircuits of other files, as the WebAssembly solver's request binds
    /// them ([`rnl_runtime::Options::bindings`]).
    #[serde(default)]
    bindings: Vec<rnl_view::RequestBinding>,
    /// The subcircuit names meant to stay outside a library read in place.
    #[serde(default)]
    leaves: Vec<String>,
    #[serde(flatten)]
    workspace: rnl_view::RequestFiles,
}

/// The entry and files a command reads: from disk through [`FsProvider`], from a JSON solve
/// request (`--request`), or from merged RNL manifests (`--manifest`).
pub(crate) struct OpenedInput<'a> {
    pub entry: String,
    pub dialect: Option<String>,
    pub formats: BTreeMap<String, String>,
    pub std: bool,
    pub include_std: bool,
    /// `file` from the request JSON (used by `preview` with `--level`).
    pub request_file: Option<String>,
    /// The request's file paths by normalized path (for `preview`'s `files` output).
    pub asked: BTreeMap<String, String>,
    /// The input's bindings and leaves ([`rnl_runtime::Options::bindings`]); none from plain disk.
    pub bindings: Vec<rnl_runtime::host::Binding>,
    pub leaves: Vec<String>,
    provider: InputProvider<'a>,
}

enum InputProvider<'a> {
    Fs(&'a FsProvider),
    Request(Box<rnl_view::Opened>),
    Manifest(Box<manifest_input::ManifestProvider>),
}

impl OpenedInput<'_> {
    pub(crate) fn provider(&self) -> &dyn Provider {
        match &self.provider {
            InputProvider::Fs(p) => *p,
            InputProvider::Request(p) => p.as_ref(),
            InputProvider::Manifest(p) => p.as_ref(),
        }
    }

    pub(crate) fn manifest_provider(&self) -> Option<&manifest_input::ManifestProvider> {
        match &self.provider {
            InputProvider::Manifest(p) => Some(p.as_ref()),
            _ => None,
        }
    }

    pub(crate) fn is_manifest(&self) -> bool {
        matches!(self.provider, InputProvider::Manifest(_))
    }

    pub(crate) fn fatal_error(&self) -> Option<Said> {
        self.manifest_provider().and_then(|m| m.fatal_error())
    }
}

/// Open the workspace a command reads: from disk (`fs`), from `--manifest` (Format 1/2/3 JSON,
/// project ZIP, or remote HTTPS URL), or from the JSON solve request at `args.file` (`--request`).
fn open_input<'a>(args: &Args, fs: &'a FsProvider) -> Result<OpenedInput<'a>, Said> {
    if !args.manifests.is_empty() {
        let positional_entry = (!args.file.as_os_str().is_empty()).then(|| args.file.to_string_lossy());
        let loaded = manifest_input::load_manifests(&manifest_input::LoadParams {
            catalog: args.command == "catalog",
            specs: &args.manifests,
            entry_arg: args.entry.as_deref(),
            positional_entry: positional_entry.as_deref(),
            confine: args.confine.as_deref(),
            cli_package_dirs: &args.package_dirs,
            cli_search_paths: &args.search_paths,
            cli_formats: &args.formats,
            cli_dialect: args.dialect.as_deref(),
            cli_std_explicit: args.std_explicit,
            cli_std: args.std,
            cli_include_std: args.include_std,
            allow_network: args.allow_network,
            offline: args.offline,
        })?;
        return Ok(OpenedInput {
            entry: loaded.entry,
            dialect: loaded.dialect,
            formats: loaded.formats,
            std: loaded.std,
            include_std: loaded.include_std,
            request_file: None,
            asked: BTreeMap::new(),
            bindings: loaded.bindings,
            leaves: loaded.leaves,
            provider: InputProvider::Manifest(loaded.provider),
        });
    }
    if !args.request {
        return Ok(OpenedInput {
            entry: args.file.to_string_lossy().into_owned(),
            dialect: args.dialect.clone(),
            formats: args.formats.clone(),
            std: args.std,
            include_std: args.include_std,
            request_file: None,
            asked: BTreeMap::new(),
            bindings: Vec::new(),
            leaves: Vec::new(),
            provider: InputProvider::Fs(fs),
        });
    }
    let cannot = |e: String| Said::new(codes::CLI_CANNOT_READ, format!("cannot read {}: {e}", args.file.display()));
    let text = rnl_files::read_text_bounded(&args.file).map_err(|e| cannot(e.to_string()))?;
    let request: SolveRequest = serde_json::from_str(&text).map_err(|e| cannot(e.to_string()))?;
    let mut formats = args.formats.clone();
    formats.extend(request.formats);
    let dialect = request.dialect.or_else(|| args.dialect.clone());
    let asked = rnl_solve::preview::request_paths(request.workspace.files.keys()).map_err(cannot)?;
    let opened = request.workspace.open(&formats);
    Ok(OpenedInput {
        entry: request.entry,
        dialect,
        formats,
        std: args.std,
        include_std: args.include_std,
        request_file: request.file,
        asked,
        bindings: request.bindings.into_iter().map(Into::into).collect(),
        leaves: request.leaves,
        provider: InputProvider::Request(Box::new(opened)),
    })
}

/// Check the `--format`s before a command reads FILE: an unknown format name is an error, and each
/// path that FILE's netlist does not read is warned of, as it sets nothing, but for one set to `rnl`,
/// a package that USE-PACKAGE finds by name. A package file FILE reads no other file.
fn check_formats(args: &Args, input: &OpenedInput<'_>) -> Result<(), Said> {
    let formats = if args.command == "catalog" { &input.formats } else { &args.formats };
    if formats.is_empty() || matches!(args.command.as_str(), "formats" | "write") {
        return Ok(());
    }
    let provider = input.provider();
    for (path, name) in formats {
        rnl_view::validate_format(name, path).map_err(|message| Said::new(codes::VIEW_FORMAT_UNKNOWN, message))?;
    }
    if args.command == "catalog" {
        return Ok(());
    }
    let format =
        map_input_err(rnl_view::entry_format(&input.entry, input.dialect.as_deref(), &input.formats, provider), input)?;
    let read: Vec<String> = if format == rnl_runtime::host::package::NAME {
        Vec::new()
    } else {
        let mut sink = Sink::new();
        let doc = map_input_err(
            rnl_view::read_host_context(
                &input.entry,
                input.dialect.as_deref(),
                &input.formats,
                provider,
                &options_in(args, input),
                &mut sink,
            ),
            input,
        )?;
        doc.levels
            .iter()
            .filter(|l| l.kind == rnl_runtime::host::LevelKind::File)
            .map(|l| provider.path_key(&rnl_runtime::source::normalize(&l.path)))
            .collect()
    };
    for (path, name) in args.formats.iter().filter(|(_, name)| *name != rnl_runtime::host::package::NAME) {
        let key = provider.path_key(&rnl_runtime::source::normalize(path));
        if !read.contains(&key) {
            let code = codes::CLI_FORMAT_PATH_UNUSED;
            eprintln!("warning: {code}: --format {path}={name}: {} reads no such file", input.entry);
        }
    }
    Ok(())
}

/// An error of the operating system writing a file or a directory.
fn io(e: std::io::Error) -> Said {
    Said::new(codes::CLI_IO_ERROR_BARE, e.to_string())
}

fn comment_json(args: &Args, mut text: String) -> Result<(), Said> {
    if let Some(output) = &args.review.json_out {
        text.push('\n');
        rnl_files::atomic::write_own(output, text.as_bytes()).map_err(io)
    } else {
        println!("{text}");
        Ok(())
    }
}

fn diagnostic_summary(
    r: &rnl_runtime::Interpretation,
    errors: usize,
    violations: usize,
    warnings: usize,
    hints: usize,
) -> String {
    use rnl_runtime::interp::unit::{is_read_version, scan_language_decl};
    // the counts in words of their number for a main file that declares a version this
    // implementation reads, or none, as it is then read in the default version (16.1); a main
    // file that declares another version keeps the plain plurals
    let modern = r.problems.iter().find(|problem| problem.level == 0).map_or_else(
        || {
            r.sources
                .iter()
                .find(|(file, _)| file == &r.doc.main().file)
                .and_then(|(_, text)| scan_language_decl(text))
                .is_none_or(|version| is_read_version(&version))
        },
        |problem| is_read_version(&problem.version),
    );
    if modern {
        let count = |n, noun| if n == 1 { format!("1 {noun}") } else { format!("{n} {noun}s") };
        format!(
            "{}, {}, {}, {}",
            count(errors, "error"),
            count(violations, "violation"),
            count(warnings, "warning"),
            count(hints, "hint")
        )
    } else {
        format!("{errors} errors, {violations} violations, {warnings} warnings, {hints} hints")
    }
}

fn level_is_empty(
    lv: &rnl_runtime::model::LevelView,
    selection: Option<&rnl_view::review::Selection<'_>>,
    flylines: bool,
) -> bool {
    lv.items.is_empty()
        && lv.wires.is_empty()
        && lv.shapes.is_empty()
        && lv.annotations.is_empty()
        && lv.texts.is_empty()
        && (!flylines || lv.flylines.is_empty())
        && selection.is_none_or(|s| s.indices.is_empty())
}

fn run(args: &Args) -> Result<ExitCode, Said> {
    let started = std::time::Instant::now();
    let preflight = |said: &Said| solver_args::preflight_failure(args, started, said);
    let provider = FsProvider::new(&args.package_dirs).with_search_paths(&args.search_paths);
    let provider = match &args.confine {
        Some(dir) => provider
            .confined_to(dir)
            .map_err(|e| Said::new(codes::CLI_CANNOT_RESOLVE_PATH, format!("--confine {}: {e}", dir.display())))
            .inspect_err(preflight)?,
        None => provider,
    };
    let input = open_input(args, &provider)
        .and_then(|input| {
            check_formats(args, &input)?;
            Ok(input)
        })
        .inspect_err(preflight)?;
    match args.command.as_str() {
        "solver-defaults" => {
            if args.json {
                let table = rnl_solve::solver_table::settings_table_json();
                println!("{}", serde_json::to_string_pretty(&table).unwrap());
            } else {
                println!("{}", rnl_solve::solver_table::defaults_text());
            }
            Ok(ExitCode::SUCCESS)
        }
        "check" => {
            // read with the problems too, for the lines of the records that place the objects the
            // geometry hints name
            let read = Options { problems: true, ..options_in(args, &input) };
            let r = map_input_err(
                rnl_view::interpret_with(
                    &input.entry,
                    input.dialect.as_deref(),
                    &input.formats,
                    input.provider(),
                    &read,
                ),
                &input,
            )?;
            let shown = r.diagnostics();
            for d in &shown {
                println!("{}", r.sink.render(d));
            }
            // the geometry hints of the drawing, read-only: they never block
            let geometry: Vec<rnl_view::hints::Hint> =
                rnl_view::hints::interpretation_hints(&r).into_iter().flat_map(|l| l.hints).collect();
            for g in &geometry {
                println!("{}", g.render());
            }
            let count = |sev| {
                shown.iter().filter(|d| d.severity == sev).count()
                    + geometry.iter().filter(|g| g.severity == sev).count()
            };
            let (e, v) = (count(Severity::Error), count(Severity::Violation));
            let (w, h) = (count(Severity::Warning), count(Severity::Hint));
            for line in rnl_solve::status_lines(&r) {
                println!("{line}");
            }
            println!("{}", diagnostic_summary(&r, e, v, w, h));
            // a violation fails the check as an error does: an assertion is written to be checked (7.6)
            Ok(if e > 0 || v > 0 { ExitCode::from(1) } else { ExitCode::SUCCESS })
        }
        "dump" if args.each_file => {
            let report = map_input_err(
                dump::each_file(
                    Path::new(&input.entry),
                    input.dialect.as_deref(),
                    &input.formats,
                    input.provider(),
                    &options_in(args, &input),
                ),
                &input,
            )?;
            println!("{}", serde_json::to_string_pretty(&report).unwrap());
            let differences = report["differences"].as_u64().unwrap_or(0);
            Ok(if differences == 0 { ExitCode::SUCCESS } else { ExitCode::from(1) })
        }
        "dump" => {
            let mut options = options_in(args, &input);
            if let Some(f) = &args.only_file {
                let file = map_input_err(
                    dump::file_in(
                        Path::new(&input.entry),
                        input.dialect.as_deref(),
                        &input.formats,
                        input.provider(),
                        &options,
                        f,
                    ),
                    &input,
                )?;
                options.only_file = Some(file);
            }
            let r = map_input_err(
                rnl_view::interpret_with(
                    &input.entry,
                    input.dialect.as_deref(),
                    &input.formats,
                    input.provider(),
                    &options,
                ),
                &input,
            )?;
            println!("{}", serde_json::to_string_pretty(&dump::interpretation(&r)).unwrap());
            Ok(ExitCode::SUCCESS)
        }
        "problem" => solver_args::problem(args, &input),
        "view" => {
            let options = BuildOptions {
                dialect: input.dialect.clone(),
                formats: input.formats.clone(),
                runtime: options_in(args, &input),
                svg: args.svg,
                primitives: args.primitives,
                flylines: args.flylines,
                hints: args.hints,
                status: args.status,
                constraints: args.constraints,
                bind: args.bind.clone(),
            };
            if let Some(f) = &args.only_file {
                let file = map_input_err(
                    dump::file_in(
                        Path::new(&input.entry),
                        input.dialect.as_deref(),
                        &input.formats,
                        input.provider(),
                        &options.runtime,
                        f,
                    ),
                    &input,
                )?;
                let result =
                    map_input_err(rnl_view::build_file(&input.entry, &file, input.provider(), &options), &input)?;
                println!("{}", serde_json::to_string_pretty(&result).unwrap());
                return Ok(ExitCode::SUCCESS);
            }
            let doc = map_input_err(rnl_view::build(&input.entry, input.provider(), &options), &input)?;
            println!("{}", serde_json::to_string_pretty(&doc).unwrap());
            Ok(ExitCode::SUCCESS)
        }
        "explain" => {
            let options = BuildOptions {
                dialect: input.dialect.clone(),
                formats: input.formats.clone(),
                runtime: options_in(args, &input),
                svg: false,
                primitives: false,
                flylines: true,
                hints: false,
                status: false,
                constraints: false,
                bind: None,
            };
            let doc = map_input_err(rnl_view::build(&input.entry, input.provider(), &options), &input)?;
            let reference = args.reference.as_deref().unwrap_or_default();
            let found = rnl_cli::explain::find(&doc, reference, args.level.as_deref())?;
            if args.json {
                println!("{}", serde_json::to_string_pretty(&rnl_cli::explain::json(&doc, &found)).unwrap());
            } else {
                for line in rnl_cli::explain::lines(&doc, &found) {
                    println!("{line}");
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        "groups" => {
            let r = map_input_err(
                rnl_view::interpret_with(
                    &input.entry,
                    input.dialect.as_deref(),
                    &input.formats,
                    input.provider(),
                    &options_in(args, &input),
                ),
                &input,
            )?;
            let levels = rnl_cli::groups::levels(&r, args.level.as_deref())?;
            if args.json {
                println!("{}", serde_json::to_string_pretty(&rnl_cli::groups::json(&r, &levels)).unwrap());
            } else {
                for line in rnl_cli::groups::lines(&r, &levels, args.all) {
                    println!("{line}");
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        "snapshot" => {
            let list = args.parts.as_deref().unwrap_or("host,model");
            let mut parts = rnl_view::Parts { drawing: false, host: false, model: false };
            for p in list.split(',').map(str::trim).filter(|p| !p.is_empty()) {
                match p {
                    "drawing" => parts.drawing = true,
                    "host" => parts.host = true,
                    "model" => parts.model = true,
                    _ => {
                        let text = format!("--parts: unknown part {p}; the parts are drawing, host and model");
                        return Err(Said::new(codes::CLI_PARTS_UNKNOWN, text));
                    }
                }
            }
            let options = BuildOptions {
                dialect: input.dialect.clone(),
                formats: input.formats.clone(),
                runtime: options_in(args, &input),
                svg: args.svg,
                primitives: args.primitives,
                flylines: args.flylines,
                hints: false,
                status: args.status,
                constraints: false,
                bind: None,
            };
            let snapshot = map_input_err(rnl_view::snapshot(&input.entry, input.provider(), &options, parts), &input)?;
            println!("{}", serde_json::to_string_pretty(&snapshot).unwrap());
            Ok(ExitCode::SUCCESS)
        }
        "formats" => {
            println!("{}", serde_json::to_string_pretty(&rnl_view::formats()).unwrap());
            Ok(ExitCode::SUCCESS)
        }
        "catalog" => {
            let options = rnl_view::CatalogOptions {
                packages: (!args.packages.is_empty()).then(|| args.packages.clone()),
                all_versions: args.all_versions,
                runtime: options_in(args, &input),
            };
            let cat = rnl_view::catalog_with_formats(input.provider(), &input.formats, &options);
            if let Some(fatal) = input.fatal_error() {
                return Err(fatal);
            }
            println!("{}", serde_json::to_string_pretty(&cat).unwrap());
            Ok(ExitCode::SUCCESS)
        }
        "render" => {
            let reading = map_input_err(
                rnl_view::read_noting(
                    &input.entry,
                    input.dialect.as_deref(),
                    &input.formats,
                    input.provider(),
                    &options_in(args, &input),
                ),
                &input,
            )?;
            let r = &reading.interpretation;
            let overlays =
                if args.review.marks || args.overlays.usages != rnl_view::UsageMode::None || args.overlays.currents {
                    Some(map_input_err(
                        rnl_view::build_taking(
                            &input.entry,
                            input.provider(),
                            &BuildOptions {
                                dialect: input.dialect.clone(),
                                formats: input.formats.clone(),
                                runtime: options_in(args, &input),
                                flylines: args.flylines,
                                ..BuildOptions::default()
                            },
                            &[&reading],
                        ),
                        &input,
                    )?)
                } else {
                    None
                };
            let selected = overlays
                .as_ref()
                .filter(|_| args.review.marks)
                .map(|doc| rnl_view::review::select(doc, &args.review.filter))
                .transpose()?;
            if (args.review.filter.level.is_some() || args.review.filter.host.is_some())
                && !r.model.levels.iter().any(|lv| {
                    args.level.as_ref().is_none_or(|n| n == &lv.title)
                        && args.review.filter.host.is_none_or(|n| n == lv.level)
                })
            {
                return Err(needs("no matching drawing level"));
            }
            let out = args.out.clone().ok_or_else(|| Said::new(codes::CLI_NEEDS_OUT, "render needs -o DIR"))?;
            if !args.fonts.is_empty() && !args.png {
                return Err(Said::new(
                    codes::CLI_COMMAND_NEEDS_OPTION,
                    "render needs --png, as --font gives the fonts of the PNG images",
                ));
            }
            let fonts = if args.png {
                Some(
                    rnl_cli::png::Fonts::with_files(&args.fonts)
                        .map_err(|e| Said::new(codes::CLI_FONT_UNREADABLE, format!("no font is drawn with: {e}")))?,
                )
            } else {
                None
            };
            std::fs::create_dir_all(&out).map_err(io)?;
            let stem = Path::new(&input.entry)
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "out".into());
            let suffix = if args.png { "png" } else { "svg" };
            let titles: Vec<&str> = r.model.levels.iter().map(|lv| lv.title.as_str()).collect();
            let names = level_file_names(&stem, &titles, suffix);
            for (k, lv) in r.model.levels.iter().enumerate() {
                if args.level.as_ref().is_some_and(|n| n != &lv.title)
                    || args.review.filter.host.is_some_and(|n| n != lv.level)
                {
                    continue;
                }
                let selection = selected.as_ref().and_then(|all| all.iter().find(|s| s.level.host == lv.level));
                if args.review.filter.id.is_some() && selection.is_none() {
                    continue;
                }
                if args.skip_empty && level_is_empty(lv, selection, args.flylines) {
                    continue;
                }
                let render = rnl_render::RenderOptions {
                    flylines: args.flylines,
                    net_names: args.net_names,
                    ..rnl_render::RenderOptions::default()
                };
                let svg = match &overlays {
                    Some(d) => {
                        let svg = rnl_view::overlays::svg(&d.levels[k], &args.overlays)?;
                        // the viewer's document is drawn at the default scale, as `render` is
                        if args.net_names {
                            rnl_render::with_net_names(&svg, lv, render.scale)
                        } else {
                            svg
                        }
                    }
                    None => rnl_render::svg(lv, &render),
                };
                let svg = match (&overlays, selection) {
                    (Some(d), Some(s)) => rnl_view::review::svg(d, s, svg, args.review.crop, args.review.dark)?,
                    _ => svg,
                };
                let name = &names[k];
                if let Some(fonts) = &fonts {
                    let image = rnl_cli::png::draw(&svg, args.scale, fonts).map_err(|e| {
                        Said::new(codes::CLI_RENDER_PNG_FAILED, format!("{name}: no PNG image is drawn: {e}"))
                    })?;
                    std::fs::write(out.join(name), image.png).map_err(io)?;
                    if !image.missing.is_empty() {
                        eprintln!(
                            "warning: {}: {name}: no font maps {} of its characters, drawn as empty boxes: {}; give a font that has them with --font FILE",
                            codes::CLI_PNG_MISSING_GLYPHS,
                            image.missing.len(),
                            rnl_cli::png::named(&image.missing)
                        );
                    }
                } else {
                    std::fs::write(out.join(name), svg).map_err(io)?;
                }
                println!("{}", out.join(name).display());
            }
            let errors = r.diagnostics().iter().filter(|d| d.severity == Severity::Error).count();
            if errors > 0 {
                eprintln!("warning: {}: {errors} errors; run `rnl check` to see them", codes::CLI_RENDER_HAS_ERRORS);
            }
            Ok(ExitCode::SUCCESS)
        }
        "solve" => solver_args::solve(args, &input),
        "preview" => solver_args::preview(args, &input),
        "replace-records" => replace_records(args, &provider),
        "comment" => comment_args::comment(args, &provider),
        "comments" => {
            let options = BuildOptions {
                dialect: input.dialect.clone(),
                formats: input.formats.clone(),
                runtime: options_in(args, &input),
                svg: false,
                primitives: false,
                flylines: false,
                hints: false,
                status: false,
                constraints: false,
                bind: None,
            };
            let mut doc = map_input_err(rnl_view::build(&input.entry, input.provider(), &options), &input)?;
            if let Some(out) = args.review.json_out.as_ref().filter(|p| p.exists()) {
                use rnl_runtime::source::{dirname, join};
                let same = |p: &Path| same_file::is_same_file(out, p).unwrap_or(false);
                let base = dirname(&input.entry);
                let is_input = |path: &str| match input.manifest_provider() {
                    Some(provider) => provider.physical_local_path(path).as_deref().is_some_and(same),
                    None => same(Path::new(path)),
                };
                // A relative entry can leave includes outside its directory relative to the working directory.
                let overlaps = is_input(&input.entry)
                    || doc.files.iter().any(|f| is_input(&f.path) || is_input(&join(&base, &f.path)));
                if overlaps || args.manifests.iter().any(|m| !rnl_net::is_http_url(m) && same(Path::new(m))) {
                    return Err(needs("--json-out must not overwrite an input file"));
                }
            }
            if args.review.summary || args.review.marks || args.review.filter.host.is_some() {
                let selected = rnl_view::review::select(&doc, &args.review.filter)?;
                if args.review.summary {
                    let rows = rnl_view::review::summary_with(&doc, &selected, args.review.details);
                    if args.json {
                        comment_json(args, serde_json::to_string(&rows).unwrap())?;
                    } else {
                        rnl_cli::comments::print_summary(&rows);
                    }
                    return Ok(ExitCode::SUCCESS);
                }
                let keep: BTreeMap<_, _> = selected.into_iter().map(|s| (s.level.host, s.indices)).collect();
                doc.levels.retain_mut(|lv| {
                    let Some(indices) = keep.get(&lv.host) else { return false };
                    lv.comments = std::mem::take(&mut lv.comments)
                        .into_iter()
                        .enumerate()
                        .filter_map(|(i, c)| indices.binary_search(&i).is_ok().then_some(c))
                        .collect();
                    true
                });
            }
            let level = args.level.as_deref();
            if args.json {
                let json = rnl_cli::comments::json(&doc, level)?;
                comment_json(args, serde_json::to_string_pretty(&json).unwrap())?;
            } else {
                for line in rnl_cli::comments::lines(&doc, level)? {
                    println!("{line}");
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        "strip-generated" => {
            let out =
                args.out.clone().ok_or_else(|| Said::new(codes::CLI_NEEDS_OUT, "strip-generated needs -o OUT"))?;
            // Preserve the origin of the text actually read, not the adapter's display name
            // (which can be a basename). Disk wins over an exact virtual-package lookup.
            let entry = rnl_files::path_str(&args.file);
            let (original, input) = match rnl_files::read_bounded(&args.file) {
                Ok(bytes) => {
                    let text = decode(&bytes);
                    (Some(bytes), text)
                }
                Err(e) => {
                    let text = if args.file.exists() { None } else { rnl_solve::bundled().read(&entry) };
                    let cannot =
                        || Said::new(codes::CLI_CANNOT_READ, format!("cannot read {}: {e}", args.file.display()));
                    let text = text.ok_or_else(cannot)?;
                    (None, text)
                }
            };
            // A real file can have the virtual package's relative name on Unix. The shared
            // reader reserves the <bundled> prefix, so use a physical absolute path for disk
            // sources. Do not canonicalize: relative includes retain the entered directory.
            let read_path = if original.is_some() {
                std::path::absolute(&args.file).map_err(|e| {
                    Said::new(codes::CLI_CANNOT_RESOLVE_PATH, format!("cannot resolve {}: {e}", args.file.display()))
                })?
            } else {
                args.file.clone()
            };
            // Read the captured entry, so a file changed or removed during parsing cannot change
            // which encoding belongs to its text. Includes still use the normal disk provider.
            let held = MemoryProvider::new().with(&rnl_files::path_str(&read_path), &input);
            let files = Layered { layers: vec![&held, &provider] };
            let mut sink = Sink::new();
            let read = read_path.to_string_lossy();
            // the entry read by its absolute path, the formats' paths so too
            let formats: BTreeMap<String, String> =
                args.formats.iter().map(|(p, f)| (format_path(p, &read_path), f.clone())).collect();
            let doc = rnl_view::read_host_with(&read, args.dialect.as_deref(), &formats, &files, &mut sink)?;
            let main = doc.main().file.clone();
            let cannot = || Said::new(codes::VIEW_CANNOT_READ, format!("cannot read {}", args.file.display()));
            let text = doc.source(&main).ok_or_else(cannot)?;
            // a main file, or a section of it, of a version this reading does not interpret is kept
            // as it is (16.1): its records are not this reading's to remove, and nothing is written
            let reading = rnl_view::interpret_with(&read, args.dialect.as_deref(), &formats, &files, &options(args))?;
            let in_main = |d: &&rnl_runtime::diag::Diag| {
                d.code == codes::VERSION_UNSUPPORTED
                    && d.loc.as_ref().is_some_and(|l| l.file == reading.doc.main().file)
            };
            let unsupported: Vec<_> = reading.diagnostics().into_iter().filter(in_main).collect();
            if !unsupported.is_empty() {
                for d in &unsupported {
                    eprintln!("{}", reading.sink.render(d));
                }
                return Ok(ExitCode::from(1));
            }
            let stripped = rnl_runtime::writeback::strip_generated(&doc, &main, text);
            let bytes = encode(original.as_deref(), &stripped, args.encoding)
                .map_err(|e| Said::new(codes::CODEC_LATIN1_UNREPRESENTABLE, format!("{}: {e}", args.file.display())))?;
            std::fs::write(&out, bytes).map_err(io)?;
            Ok(ExitCode::SUCCESS)
        }
        "write" => {
            let out = args.out.clone().ok_or_else(|| Said::new(codes::CLI_NEEDS_OUT, "write needs -o OUT"))?;
            let text = rnl_files::read_text_bounded(&args.file)
                .map_err(|e| Said::new(codes::CLI_CANNOT_READ, format!("cannot read {}: {e}", args.file.display())))?;
            let mut request: serde_json::Value = serde_json::from_str(&text)
                .map_err(|e| Said::new(codes::CLI_REQUEST_NOT_JSON, format!("{}: {e}", args.file.display())))?;
            let fields = request
                .as_object_mut()
                .ok_or_else(|| Said::new(codes::CLI_REQUEST_NOT_JSON, "the request is not a JSON object"))?;
            if let Some(d) = &args.dialect {
                fields.insert("dialect".into(), d.clone().into());
            }
            if let Some(a) = &args.author {
                fields.insert("author".into(), a.clone().into());
            }
            fields.entry("dialect").or_insert_with(|| "spice".into());
            // the netlist is saved as OUT, so it is read under that name unless the request names one
            if let Some(name) = out.file_name().and_then(|n| n.to_str()) {
                fields.entry("file").or_insert_with(|| name.into());
            }
            let request: rnl_edit::WriteRequest = serde_json::from_value(request)
                .map_err(|e| Said::new(codes::CLI_REQUEST_INVALID, format!("the request is not valid: {e}")))?;
            let written = rnl_edit::write_with_options_diagnosed(&request, &provider, &options_in(args, &input))
                .map(|w| w.text)
                .map_err(|e| Said::new(e.code, e.message))?;
            std::fs::write(&out, written).map_err(io)?;
            Ok(ExitCode::SUCCESS)
        }
        _ => Err(Said::new(codes::CLI_UNKNOWN_COMMAND, format!("unknown command {}\n{USAGE}", args.command))),
    }
}

/// `rnl replace-records`: the records of one level replaced in the file that holds it, written as
/// `rnl solve` writes (`-o DIR` or `--in-place`). Exits with 1, writing nothing, when it refuses; with
/// 2 when a file cannot be read or written or the arguments do not read.
fn replace_records(args: &Args, provider: &FsProvider) -> Result<ExitCode, Said> {
    let target = match (&args.out, args.solver.in_place) {
        (Some(_), true) => {
            let text = "replace-records writes under -o DIR or --in-place, not both";
            return Err(Said::new(codes::CLI_REPLACE_TARGET_BOTH, text));
        }
        (Some(dir), false) => Target::Dir(dir.clone()),
        (None, true) => Target::InPlace,
        (None, false) => {
            let text = "replace-records needs -o DIR, to write the file under DIR, or --in-place, to write it over the file read";
            return Err(Said::new(codes::CLI_REPLACE_TARGET_MISSING, text));
        }
    };
    let command = "replace-records";
    let Some(level) = &args.level else {
        let text = format!("{command} needs --level TITLE, the level whose records are replaced");
        return Err(Said::new(codes::CLI_COMMAND_NEEDS_OPTION, text));
    };
    let Some(records) = &args.records else {
        let text = format!("{command} needs --records FILE, the RNL source of the new records");
        return Err(Said::new(codes::CLI_COMMAND_NEEDS_OPTION, text));
    };
    let bytes = rnl_files::read_bounded(records)
        .map_err(|e| Said::new(codes::CLI_CANNOT_READ, format!("cannot read {}: {e}", records.display())))?;
    let options = rnl_solve::replace::ReplaceOptions {
        dialect: args.dialect.clone(),
        formats: args.formats.clone(),
        runtime: options(args),
    };
    let done = match rnl_solve::replace::replace_records(&args.file, provider, &options, level, &decode(&bytes)) {
        Ok(done) => done,
        Err(rnl_edit::replace::Failure::Refused(refused)) => {
            eprintln!("error: {refused}");
            return Ok(ExitCode::from(1));
        }
        Err(rnl_edit::replace::Failure::Unreadable(why)) => return Err(why.into()),
    };
    let writing = rnl_solve::solve::write_with_encoding(&done.run, &target, args.encoding);
    if let Some(path) = writing.written.first() {
        let was = &done.run.files[0].path;
        let line = format!("replaced the records of {level} in {was}: {} removed, {} added", done.removed, done.added);
        match target {
            Target::InPlace => println!("{line}"),
            Target::Dir(_) => println!("{line}; wrote {}", rnl_files::path_str(path)),
        }
    }
    for path in &writing.copied {
        println!("copied {}", rnl_files::path_str(path));
    }
    if let Target::Dir(dir) = &target {
        for path in &writing.outside {
            eprintln!(
                "warning: {}: {} reads {path}, which is outside its directory and is not copied under {}",
                codes::CLI_SOLVE_OUTSIDE_NOT_COPIED,
                done.run.entry,
                rnl_files::path_str(dir)
            );
        }
    }
    match writing.error {
        Some(e) => Err(e.into()),
        None => Ok(ExitCode::SUCCESS),
    }
}

fn sanitize(s: &str) -> String {
    s.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' || c == '.' { c } else { '_' }).collect()
}

/// The file each level of `render` is written to: the first level's `STEM.SUFFIX`, each other's
/// `STEM.TITLE.SUFFIX` with the characters a file name may not hold made `_`. Two titles may come to
/// one name, `A+B` and `A_B`, or to names that differ in case alone, one file on a disk that ignores
/// case: the second and any later one get `-K` after the title, K the level's number in the list,
/// and more `-K` while the name is taken, so that each level has a file of its own and the names do
/// not depend on anything but the levels.
fn level_file_names(stem: &str, titles: &[&str], suffix: &str) -> Vec<String> {
    let mut taken = std::collections::HashSet::new();
    let mut names = Vec::with_capacity(titles.len());
    for (k, title) in titles.iter().enumerate() {
        let mut base = if k == 0 { stem.to_string() } else { format!("{stem}.{}", sanitize(title)) };
        while !taken.insert(format!("{base}.{suffix}").to_lowercase()) {
            base = format!("{base}-{k}");
        }
        names.push(format!("{base}.{suffix}"));
    }
    names
}

#[cfg(test)]
mod level_file_name_tests {
    use super::level_file_names;

    #[test]
    fn each_level_is_written_to_a_file_of_its_own() {
        let names = level_file_names("t", &["t.sp", "A+B", "A_B", "a_b", "A_B-2", "C"], "svg");
        assert_eq!(names, ["t.svg", "t.A_B.svg", "t.A_B-2.svg", "t.a_b-3.svg", "t.A_B-2-4.svg", "t.C.svg"]);
        // titles that do not meet keep their names
        assert_eq!(level_file_names("t", &["t.sp", "A+B", "C"], "png"), ["t.png", "t.A_B.png", "t.C.png"]);
    }
}

#[cfg(test)]
mod count_tests {
    use super::diagnostic_summary;

    #[test]
    fn check_summary_counts_follow_the_main_language_version() {
        for version in ["0.3", "0.4"] {
            for problems in [false, true] {
                let source = format!("* counts\n* @RNL(type=\"header\") {{ @VERSION(\"{version}\") }}\nR1 a b 1k\n");
                let provider = rnl_runtime::source::MemoryProvider::new().with("counts.sp", &source);
                let r = rnl_solve::interpret_file(
                    std::path::Path::new("counts.sp"),
                    None,
                    &provider,
                    &rnl_runtime::Options { std: false, problems, ..Default::default() },
                )
                .unwrap();
                let expected = if version == "0.4" {
                    "1 error, 1 violation, 1 warning, 1 hint"
                } else {
                    "1 errors, 1 violations, 1 warnings, 1 hints"
                };
                assert_eq!(diagnostic_summary(&r, 1, 1, 1, 1), expected);
                assert_eq!(diagnostic_summary(&r, 0, 2, 2, 0), "0 errors, 2 violations, 2 warnings, 0 hints");
            }
        }
    }
}
