//! `rnl comment`: one change to the comments of a file (2.10, 17), written into the file `--into`
//! names, and `rnl comment new`, a comment file for a netlist. The command knows no name for a
//! comment file: it writes where it is told.

use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use rnl_edit::comments::{comment_file, edit_comments, utc_minute, CommentOp, Stamp};
use rnl_edit::replace::{Failure, Reading};
use rnl_files::FsProvider;
use rnl_runtime::diag::{codes, Sink};

use crate::{io, needs, options, Args, Said};

/// What `rnl comment` does, as the first word after it says.
const ACTIONS: [&str; 7] = ["new", "add", "reply", "resolve", "reopen", "edit", "delete"];

/// The options of `rnl comment`.
#[derive(Default)]
pub(crate) struct CommentArgs {
    /// The word after `comment`, and the argument after it: SOURCE for `new`, an `id` for the
    /// others but `add`.
    pub action: String,
    pub argument: Option<String>,
    /// `--into FILE`: the file changed.
    pub into: Option<PathBuf>,
    pub text: Option<String>,
    pub scope: Option<String>,
    pub anchor: Option<String>,
    pub layer: Option<String>,
    pub by: Option<String>,
    /// `--mark GRAPHIC`, in order.
    pub marks: Vec<String>,
    clear_marks: bool,
    /// `reply --resolve`: resolve the replied-to comment in the same write.
    resolve: bool,
    /// `--marks-at anchor|scene`: where the points of the marks are.
    pub marks_at: Option<String>,
    /// The options given, as written.
    given: Vec<&'static str>,
}

impl CommentArgs {
    /// Take `option`, with its value from `rest`: true when it is one of these.
    pub fn take(&mut self, option: &str, rest: &mut impl Iterator<Item = String>) -> Result<bool, Said> {
        if option == "--clear-marks" {
            self.given.push("--clear-marks");
            self.clear_marks = true;
            return Ok(true);
        }
        if option == "--resolve" {
            self.given.push("--resolve");
            self.resolve = true;
            return Ok(true);
        }
        let (name, what): (&'static str, &str) = match option {
            "--into" => ("--into", "--into needs the file the comment is written into"),
            "--text" => ("--text", "--text needs the words of the comment"),
            "--scope" => ("--scope", "--scope needs a subcircuit name"),
            "--anchor" => ("--anchor", "--anchor needs a reference, such as #M1"),
            "--layer" => ("--layer", "--layer needs a layer name"),
            "--by" => ("--by", "--by needs a name"),
            "--mark" => ("--mark", "--mark needs a graphic, such as '@RECTANGLE {(-2, -3) (10, 6)}'"),
            "--marks-at" => ("--marks-at", "--marks-at needs anchor or scene"),
            _ => return Ok(false),
        };
        let value = rest.next().ok_or_else(|| needs(what))?;
        match name {
            "--into" => self.into = Some(PathBuf::from(value)),
            "--text" => self.text = Some(value),
            "--scope" => self.scope = Some(value),
            "--anchor" => self.anchor = Some(value),
            "--layer" => self.layer = Some(value),
            "--by" => self.by = Some(value),
            "--marks-at" => self.marks_at = Some(value),
            _ => self.marks.push(value),
        }
        self.given.push(name);
        Ok(true)
    }

    /// Check the options of `command` and take the action and its argument from `positional`;
    /// for `comment`, the file the command reads: `--into`, or SOURCE for `new`.
    pub fn check(
        &mut self,
        command: &str,
        positional: &mut Vec<String>,
        level: bool,
        out: bool,
    ) -> Result<Option<PathBuf>, Said> {
        if command != "comment" {
            return match self.given.first() {
                Some(option) => {
                    let text = format!("{option} is an option of comment");
                    Err(Said::new(codes::CLI_OPTION_WRONG_COMMAND, text))
                }
                None => Ok(None),
            };
        }
        let all = ACTIONS.join(", ");
        if positional.is_empty() {
            let text = format!("rnl comment takes one of {all}, such as rnl comment resolve k3f9ab --into amp.sp");
            return Err(Said::new(codes::CLI_COMMENT_ARGS, text));
        }
        self.action = positional.remove(0);
        let action = self.action.as_str();
        if !ACTIONS.contains(&action) {
            let text = format!("rnl comment takes one of {all}, not {action}");
            return Err(Said::new(codes::CLI_COMMENT_ARGS, text));
        }
        let (takes, example) = match action {
            "new" => (Some("SOURCE"), "rnl comment new amp.sp --out review.sp"),
            "add" => (None, "rnl comment add --into amp.sp --anchor '#M1' --text 'Why 1k?'"),
            "reply" => (Some("ID"), "rnl comment reply k3f9ab --into amp.sp --text 'It sets the gain'"),
            "edit" => (Some("ID"), "rnl comment edit k3f9ab --into amp.sp --text 'Why 2k?'"),
            _ => (Some("ID"), "rnl comment delete k3f9ab --into amp.sp"),
        };
        let fits = match takes {
            Some(_) => positional.len() == 1,
            None => positional.is_empty(),
        };
        if !fits {
            let what = takes.map_or("no argument but its options".to_string(), |t| format!("{t} and its options"));
            let text = format!("rnl comment {action} takes {what}, such as {example}");
            return Err(Said::new(codes::CLI_COMMENT_ARGS, text));
        }
        self.argument = positional.pop();
        // each option, and the actions that take it
        let mut given: Vec<&str> = self.given.clone();
        if level {
            given.push("--level");
        }
        if out {
            given.push("--out");
        }
        for option in given {
            let actions: &[&str] = match option {
                "--into" => &["add", "reply", "resolve", "reopen", "edit", "delete"],
                "--text" => &["add", "reply", "edit"],
                "--by" => &["add", "reply"],
                "--resolve" => &["reply"],
                "--clear-marks" => &["edit"],
                "--layer" | "--mark" | "--marks-at" => &["add", "edit"],
                "--out" => &["new"],
                _ => &["add"],
            };
            if !actions.contains(&action) {
                let text = format!("{option} is an option of rnl comment {}", actions.join(", "));
                return Err(Said::new(codes::CLI_OPTION_WRONG_COMMAND, text));
            }
        }
        if self.clear_marks && (!self.marks.is_empty() || self.marks_at.is_some()) {
            return Err(Said::new(
                codes::CLI_COMMENT_ARGS,
                "--clear-marks cannot be combined with --mark or --marks-at",
            ));
        }
        let needed: &[(&str, bool, &str)] = match action {
            "new" => &[("--out FILE", out, "the comment file it writes")],
            "add" | "reply" | "edit" => &[
                ("--into FILE", self.into.is_some(), "the file the comment is written into"),
                (
                    "--text TEXT",
                    self.text.is_some()
                        || !self.marks.is_empty()
                        || (action == "edit" && (self.layer.is_some() || self.clear_marks)),
                    "the words of the comment",
                ),
            ],
            _ => &[("--into FILE", self.into.is_some(), "the file that holds the comment")],
        };
        if let Some((option, _, what)) = needed.iter().find(|(_, given, _)| !given) {
            let text = format!("rnl comment {action} needs {option}, {what}");
            return Err(Said::new(codes::CLI_COMMAND_NEEDS_OPTION, text));
        }
        Ok(match action {
            "new" => self.argument.as_ref().map(PathBuf::from),
            _ => self.into.clone(),
        })
    }

    /// The change the action makes.
    fn op(&self) -> CommentOp {
        let id = self.argument.clone().unwrap_or_default();
        let text = self.text.clone().unwrap_or_default();
        match self.action.as_str() {
            "add" => CommentOp::AddComment {
                level: None,
                scope: self.scope.clone(),
                anchor: self.anchor.clone(),
                layer: self.layer.clone(),
                text,
                by: self.by.clone(),
                marks: self.marks.clone(),
                marks_at: self.marks_at.clone(),
            },
            "reply" => CommentOp::Reply { to: id, text, by: self.by.clone() },
            "resolve" => CommentOp::SetStatus { id, status: "resolved".into() },
            "reopen" => CommentOp::SetStatus { id, status: "open".into() },
            "edit" if self.clear_marks || self.layer.is_some() || !self.marks.is_empty() || self.marks_at.is_some() => {
                CommentOp::UpdateComment {
                    id,
                    text: self.text.clone(),
                    layer: self.layer.clone(),
                    marks: (self.clear_marks || !self.marks.is_empty()).then(|| self.marks.clone()),
                    marks_at: self.marks_at.clone(),
                }
            }
            "edit" => CommentOp::EditText { id, text },
            _ => CommentOp::DeleteComment { id },
        }
    }
}

/// `rnl comment`: the change written over the file `--into` names, in the encoding it was read in;
/// or, for `new`, a new comment file. Exits with 1, writing nothing, when the change is refused.
pub(crate) fn comment(args: &Args, provider: &FsProvider) -> Result<ExitCode, Said> {
    let c = &args.comment;
    if c.action == "new" {
        return new(args, provider);
    }
    let mut op = c.op();
    if let CommentOp::AddComment { level, .. } = &mut op {
        level.clone_from(&args.level);
    }
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    // the time and the process drawn from, so that two commands of one minute draw other ids
    let seed = (now.as_nanos() as u64) ^ (u64::from(std::process::id()) << 32);
    let stamp = Stamp { time: utc_minute(now.as_secs() as i64), seed };
    let entry = rnl_files::path_str(&args.file);
    let options = options(args);
    let reading =
        Reading { entry: &entry, dialect: args.dialect.as_deref(), formats: &args.formats, options: &options };
    let written = match edit_comments(&reading, provider, &op, &stamp) {
        Ok(written) => written,
        Err(Failure::Refused(refused)) => {
            eprintln!("error: {refused}");
            return Ok(ExitCode::from(1));
        }
        Err(Failure::Unreadable(why)) => return Err(why.into()),
    };
    let final_text = if c.action == "reply" && c.resolve {
        let target_id = c.argument.clone().unwrap_or_default();
        let mut memory = rnl_runtime::source::MemoryProvider::new().with(&entry, &written.text);
        if written.path != entry {
            memory = memory.with(&written.path, &written.text);
        }
        let layered = rnl_runtime::source::Layered { layers: vec![&memory, provider] };
        let resolve_op = CommentOp::SetStatus { id: target_id, status: "resolved".into() };
        match edit_comments(&reading, &layered, &resolve_op, &stamp) {
            Ok(resolved) => resolved.text,
            Err(Failure::Refused(refused)) => {
                eprintln!("error: {refused}");
                return Ok(ExitCode::from(1));
            }
            Err(Failure::Unreadable(why)) => return Err(why.into()),
        }
    } else {
        written.text
    };
    let bytes = rnl_files::codec::encode_file(Some(&args.file), &final_text, args.encoding)
        .map_err(|e| Said::new(codes::CODEC_LATIN1_UNREPRESENTABLE, format!("{}: {e}", args.file.display())))?;
    std::fs::write(&args.file, bytes).map_err(io)?;
    let file = args.file.display();
    let id = &written.id;
    println!(
        "{}",
        match c.action.as_str() {
            "add" => format!("added the comment {id} to {file}"),
            "reply" if c.resolve => {
                format!("added the reply {id} and resolved {} in {file}", c.argument.as_deref().unwrap_or_default())
            }
            "reply" => format!("added the reply {id} to {} in {file}", c.argument.as_deref().unwrap_or_default()),
            "resolve" => format!("resolved {id} in {file}"),
            "reopen" => format!("reopened {id} in {file}"),
            "edit" => format!("edited {id} in {file}"),
            _ => match written.replies {
                0 => format!("deleted {id} from {file}"),
                1 => format!("deleted {id} and the reply to it from {file}"),
                n => format!("deleted {id} and the {n} replies of its thread from {file}"),
            },
        }
    );
    Ok(ExitCode::SUCCESS)
}

/// `rnl comment new SOURCE --out FILE`: a comment file that includes SOURCE by its path from the
/// directory of FILE, in the dialect of SOURCE or `--dialect`. FILE that is there already is not
/// written over.
fn new(args: &Args, provider: &FsProvider) -> Result<ExitCode, Said> {
    let out = args.out.clone().unwrap_or_default();
    let dialect = match &args.dialect {
        Some(d) => d.clone(),
        None => {
            let mut sink = Sink::new();
            let entry = rnl_files::path_str(&args.file);
            rnl_view::read_host_with(&entry, None, &args.formats, provider, &mut sink)?.dialect.name
        }
    };
    let text = match comment_file(&include_path(&args.file, &out)?, &dialect) {
        Ok(text) => text,
        Err(Failure::Refused(refused)) => {
            eprintln!("error: {refused}");
            return Ok(ExitCode::from(1));
        }
        Err(Failure::Unreadable(why)) => return Err(why.into()),
    };
    let there = |e: std::io::Error| match e.kind() {
        std::io::ErrorKind::AlreadyExists => {
            let text = format!("{} is there already: rnl comment new writes a new file only", out.display());
            Said::new(codes::CLI_OUT_EXISTS, text)
        }
        _ => io(e),
    };
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(&out).map_err(there)?;
    std::io::Write::write_all(&mut file, text.as_bytes()).map_err(io)?;
    println!("wrote {}", out.display());
    Ok(ExitCode::SUCCESS)
}

/// The path of `source` from the directory of `out`, `/`-separated, as its include writes it; its
/// absolute path where they have no root in common, as on two drives.
fn include_path(source: &Path, out: &Path) -> Result<String, Said> {
    let absolute = |p: &Path| {
        std::path::absolute(p)
            .map_err(|e| Said::new(codes::CLI_CANNOT_RESOLVE_PATH, format!("cannot resolve {}: {e}", p.display())))
    };
    let source = absolute(source)?;
    let out = absolute(out)?;
    let dir = out.parent().unwrap_or(Path::new(""));
    let parts = |p: &Path| -> Vec<String> {
        p.components()
            .filter(|c| !matches!(c, Component::CurDir))
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect()
    };
    let (from, to) = (parts(dir), parts(&source));
    // the names compared as the file system of the computer compares them
    let same = |a: &String, b: &String| if cfg!(windows) { a.eq_ignore_ascii_case(b) } else { a == b };
    let common = from.iter().zip(&to).take_while(|(a, b)| same(a, b)).count();
    if common == 0 {
        return Ok(rnl_files::path_str(&source));
    }
    let up = std::iter::repeat_n("..".to_string(), from.len() - common);
    Ok(up.chain(to[common..].iter().cloned()).collect::<Vec<_>>().join("/"))
}
