//! The interfaces of the bindings of a build ([`rnl_runtime::host::Binding`]): a library read in
//! place, one unit at a time. Each bound entry is read for its subcircuits' ports and parameters
//! alone: its host text is parsed, with its format as the build would choose it, but its RNL is
//! not interpreted and the files it includes are not read. When the definition is not there, the
//! files it includes directly are parsed the same way, to say where it is.
//!
//! What a file gives is kept in the reading cache by its path and its text
//! ([`InterfaceCache`]): a build read again parses only the bound files that changed.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use rnl_runtime::diag::Sink;
use rnl_runtime::host::format::Reading;
use rnl_runtime::host::{Binding, HostDocument, Interface, LevelKind};
use rnl_runtime::source::{normalize, too_large, LibraryLookup, Provider, RedirectedInclude, MOST_FILE_BYTES};

use crate::formats;
use crate::library::{fingerprint, Fingerprint};
use crate::reading_cache::ReadingCache;

/// The subcircuits that one file defines, as an interface reading finds them.
#[derive(Debug, Default)]
pub(crate) struct FileInterfaces {
    defs: Vec<Def>,
    /// The paths the file's includes were looked for at, in order, the file not read.
    includes: Vec<String>,
}

/// A subcircuit's interface: its name, ports and parameters, and whether its file compares names
/// by case.
#[derive(Debug, Clone)]
struct Def {
    name: String,
    ports: Vec<String>,
    params: Vec<(String, String)>,
    case_sensitive: bool,
}

impl FileInterfaces {
    /// The definition of `name`: the one spelt as it is, else the one whose file ignores case and
    /// that matches it so; none when there is none, or more than one of the same.
    fn find(&self, name: &str) -> Result<&Def, usize> {
        let exact: Vec<&Def> = self.defs.iter().filter(|d| d.name == name).collect();
        if let [one] = exact.as_slice() {
            return Ok(one);
        }
        let folded: Vec<&Def> =
            self.defs.iter().filter(|d| !d.case_sensitive && d.name.eq_ignore_ascii_case(name)).collect();
        match folded.as_slice() {
            [one] => Ok(one),
            more => Err(more.len().max(exact.len())),
        }
    }
}

/// What the interface readings gave, by the key of each file's path ([`Provider::path_key`]),
/// with what each was read from: its text and its format.
#[derive(Default)]
pub(crate) struct InterfaceCache {
    files: HashMap<String, Kept>,
}

struct Kept {
    stamp: (Fingerprint, usize),
    read: Read,
}

/// What a file gives its interfaces, with the hash of its text ([`crate::file_result`]).
type Read = (Rc<FileInterfaces>, String);

/// The files a file is parsed from for its interface: that file alone, every other path it asks
/// for noted and not read, no package and no library.
struct OneFile<'a> {
    path: &'a str,
    text: &'a str,
    files: &'a dyn Provider,
    asked: RefCell<Vec<String>>,
}

impl Provider for OneFile<'_> {
    fn read(&self, path: &str) -> Option<String> {
        if path == self.path {
            return Some(self.text.to_string());
        }
        let mut asked = self.asked.borrow_mut();
        if !asked.iter().any(|a| a == path) {
            asked.push(path.to_string());
        }
        None
    }
    fn too_large(&self, _: &str) -> bool {
        false
    }
    fn path_key(&self, path: &str) -> String {
        self.files.path_key(path)
    }
    fn package_files(&self) -> Vec<String> {
        Vec::new()
    }
    fn package_candidates(&self, _: &str) -> Vec<String> {
        Vec::new()
    }
    fn include_candidates(&self, name: &str) -> Vec<String> {
        self.files.include_candidates(name)
    }
    fn base_dir(&self, from: &str) -> Option<String> {
        self.files.base_dir(from)
    }
    fn registers_package(&self, path: &str) -> bool {
        self.files.registers_package(path)
    }
    fn allows_reference(&self, from: &str, to: &str) -> bool {
        self.files.allows_reference(from, to)
    }
    fn relative_path(&self, from: &str, base: &str, target: &str) -> Option<String> {
        self.files.relative_path(from, base, target)
    }
    fn redirect_include(&self, from: &str, target: &str, section: Option<&str>) -> Option<RedirectedInclude> {
        self.files.redirect_include(from, target, section)
    }
    fn include_candidates_from(&self, from: &str, name: &str) -> Vec<String> {
        self.files.include_candidates_from(from, name)
    }
    fn auto_include(&self) -> Option<&dyn LibraryLookup> {
        None
    }
}

/// Parse the file at `path`, of `text`, for its subcircuits, with the format `formats` and the
/// formats set for files give it, as they would in a build ([`formats::main_format`]).
fn parse(
    path: &str,
    text: &str,
    main: (usize, usize),
    set: &[(String, usize)],
    files: &dyn Provider,
) -> FileInterfaces {
    #[cfg(test)]
    tests::PARSED.with(|count| count.set(count.get() + 1));
    let one = OneFile { path, text, files, asked: RefCell::new(Vec::new()) };
    let mut sink = Sink::new();
    // its diagnostics are not kept, so whether its format is set is not asked
    let doc = formats::with(main, true, set, files, |f| Reading::read(path, &one, &mut sink, f, &[], true));
    let defs = doc.as_ref().map(defs_of).unwrap_or_default();
    FileInterfaces { defs, includes: one.asked.into_inner() }
}

/// The subcircuits of the files a document read defines, as its instances would find them, in
/// the order of their levels.
fn defs_of(doc: &HostDocument) -> Vec<Def> {
    let mut ids: Vec<usize> = doc.subckts.values().chain(doc.foreign_subckts.iter()).copied().collect();
    ids.sort_unstable();
    ids.dedup();
    ids.into_iter()
        .map(|l| &doc.levels[l])
        .filter(|lv| lv.kind == LevelKind::Subckt)
        .map(|lv| Def {
            name: lv.name.clone(),
            ports: lv.ports.clone(),
            params: lv.params.clone(),
            case_sensitive: lv.case_sensitive,
        })
        .collect()
}

/// What the file at `path` gives, read from `files`: taken from `cache` when it was read from the
/// same text in the same format, else parsed and kept there. None when it cannot be read.
fn file_interfaces(
    path: &str,
    files: &dyn Provider,
    set: &[(String, usize)],
    cache: &mut InterfaceCache,
    used: &mut HashSet<String>,
) -> Option<Read> {
    let text = files.read(path)?;
    let main = formats::main_format(path, &text, None, set, files);
    let stamp = (fingerprint(&text), main.0);
    let key = files.path_key(path);
    used.insert(key.clone());
    if let Some(kept) = cache.files.get(&key).filter(|k| k.stamp == stamp) {
        return Some(kept.read.clone());
    }
    let read = (Rc::new(parse(path, &text, main, set, files)), crate::file_result::hash(&text));
    cache.files.insert(key, Kept { stamp, read: read.clone() });
    Some(read)
}

/// The interfaces of `bindings`, read from `files` with the formats set for files `set`, each
/// file through the cache of `reading` when there is one. The cache then keeps only the files
/// these bindings read.
pub(crate) fn read_interfaces(
    doc: &mut HostDocument,
    files: &dyn Provider,
    set: &[(String, usize)],
    reading: Option<&RefCell<ReadingCache>>,
) {
    if doc.interfaces.is_empty() {
        return;
    }
    let mut own = InterfaceCache::default();
    let mut held = reading.map(|c| std::mem::take(&mut c.borrow_mut().interfaces));
    let cache = held.as_mut().unwrap_or(&mut own);
    let mut used = HashSet::new();
    let mut needed = std::collections::BTreeMap::new();
    for inst in doc.levels.iter().flat_map(|level| &level.instances) {
        if let Some(k) = doc.bound_of(inst) {
            let binding = &doc.interfaces[k].binding;
            let from = doc.instance_path(inst);
            let allowed = files.allows_reference(from, &binding.entry)
                && binding.symbol.as_deref().is_none_or(|s| files.allows_reference(from, s));
            *needed.entry(k).or_insert(true) &= allowed;
        }
    }
    for (k, allowed) in needed {
        if allowed {
            doc.interfaces[k] = interface(&doc.interfaces[k].binding, files, set, cache, &mut used);
        } else {
            doc.interfaces[k].error = Some("the binding crosses a source permission boundary".into());
        }
    }
    if let (Some(reading), Some(mut kept)) = (reading, held) {
        kept.files.retain(|key, _| used.contains(key.as_str()));
        reading.borrow_mut().interfaces = kept;
    }
}

/// The interface of one binding ([`read_interfaces`]).
fn interface(
    binding: &Binding,
    files: &dyn Provider,
    set: &[(String, usize)],
    cache: &mut InterfaceCache,
    used: &mut HashSet<String>,
) -> Interface {
    let path = normalize(&binding.entry.replace('\\', "/"));
    let mut out = Interface { binding: binding.clone(), ..Interface::default() };
    let Some((read, text_hash)) = file_interfaces(&path, files, set, cache, used) else {
        let why = if files.too_large(&path) { format!(": {}", too_large(MOST_FILE_BYTES)) } else { String::new() };
        out.error = Some(format!("{} cannot be read{why}", binding.entry));
        return out;
    };
    out.text_hash = text_hash;
    match read.find(&binding.definition) {
        Ok(def) => {
            out.ports = def.ports.clone();
            out.params = def.params.clone();
            out.case_sensitive = def.case_sensitive;
        }
        Err(n) if n > 1 => {
            out.error = Some(format!("{} defines {} {n} times", binding.entry, binding.definition));
        }
        Err(_) => {
            // where it is, when a file the entry includes defines it
            let elsewhere = read.includes.iter().find(|inc| {
                file_interfaces(inc, files, set, cache, used).is_some_and(|(r, _)| r.find(&binding.definition).is_ok())
            });
            out.error = Some(match elsewhere {
                Some(inc) => format!(
                    "{} is defined in {inc}, a file the entry includes; a bound definition must be in the \
                     unit's entry",
                    binding.definition
                ),
                None => format!("{} does not define {}", binding.entry, binding.definition),
            });
        }
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use std::cell::Cell;

    use rnl_runtime::host::Binding;
    use rnl_runtime::source::MemoryProvider;
    use rnl_runtime::Options;

    use crate::{build, build_file_cached, BuildOptions, Document, ReadingCache};

    thread_local! {
        /// How many files an interface reading parsed rather than took, on this thread.
        pub(crate) static PARSED: Cell<usize> = const { Cell::new(0) };
    }

    fn parsed() -> usize {
        PARSED.with(Cell::get)
    }

    /// The header of a top file, and a record that holds only when `#X1`'s terminal `out` is on
    /// `b`: when `#X1` has the ports of `amp`.
    const HEAD: &str =
        "* @RNL(type=\"header\") { @VERSION(\"0.4\") }\n* @RNL { #X1:out @ASSERT-TERMINAL(net=\"b\") }\n";

    fn top(body: &str) -> String {
        format!("* top\n{HEAD}{body}")
    }

    const TOP: &str = "X1 a b amp\nX2 c leaf\n.end\n";
    const AMP: &str = "// amp\nsubckt amp (in out) gain=2\nR1 (in out) resistor r=1k\nends amp\n";

    fn bound(entry: &str, definition: &str) -> Binding {
        Binding { name: "amp".into(), entry: entry.into(), definition: definition.into(), ..Binding::default() }
    }

    fn options(bindings: Vec<Binding>, leaves: &[&str]) -> BuildOptions {
        let runtime =
            Options { bindings, leaves: leaves.iter().map(|s| s.to_string()).collect(), ..Options::default() };
        BuildOptions { runtime, svg: false, ..BuildOptions::default() }
    }

    /// How many pins the instance `name` of the top level is drawn with.
    fn pins(d: &Document, name: &str) -> usize {
        let o = d.objects.iter().position(|o| o.name == name && o.level == 0 && o.pin.is_none()).unwrap();
        d.objects.iter().filter(|p| p.pin.as_ref().is_some_and(|p| p.owner == o)).count()
    }

    fn errors(d: &Document) -> Vec<&str> {
        d.diagnostics.iter().filter(|x| x.severity == "error").map(|x| x.message.as_str()).collect()
    }

    fn told<'a>(d: &'a Document, name: &str) -> Vec<&'a str> {
        d.diagnostics.iter().filter(|x| x.name == name).map(|x| x.message.as_str()).collect()
    }

    #[test]
    fn a_bound_name_takes_the_ports_of_its_definition_and_a_leaf_is_not_hinted() {
        let files = MemoryProvider::new().with("/w/top.sp", &top(TOP)).with("/w/lib/amp.scs", AMP);
        let d = build("/w/top.sp", &files, &options(vec![bound("/w/lib/amp.scs", "amp")], &["leaf"])).unwrap();
        let x1 = d.levels[0].children.iter().find(|c| c.instance == "X1").unwrap();
        let b = x1.bound.as_ref().unwrap();
        assert_eq!((b.entry.as_str(), b.definition.as_str(), x1.level), ("/w/lib/amp.scs", "amp", None));
        assert_eq!(pins(&d, "X1"), 2);
        assert!(told(&d, "symbol-subckt-undefined").is_empty(), "{:?}", d.diagnostics);
        assert!(errors(&d).is_empty(), "{:?}", d.diagnostics);
        // the interface level is not among the Document's levels
        assert_eq!(d.levels.len(), 1);
        // without the leaf, its missing definition is hinted as before
        let d = build("/w/top.sp", &files, &options(vec![bound("/w/lib/amp.scs", "amp")], &[])).unwrap();
        assert_eq!(told(&d, "symbol-subckt-undefined").len(), 1);
        // without the binding, X1 has no terminal out
        let d = build("/w/top.sp", &files, &options(vec![], &["leaf"])).unwrap();
        assert!(!errors(&d).is_empty());
    }

    #[test]
    fn a_bound_name_compares_as_the_instance_file_compares_names() {
        let files = MemoryProvider::new()
            .with("/w/top.sp", &top("X1 a b AMP\n.end\n"))
            .with("/w/top.scs", "// top\n// @RNL(type=\"header\") { @VERSION(\"0.4\") }\nX1 (a b) AMP\n")
            .with("/w/lib/amp.scs", AMP);
        let o = options(vec![bound("/w/lib/amp.scs", "amp")], &[]);
        // SPICE ignores case: bound
        let d = build("/w/top.sp", &files, &o).unwrap();
        assert!(errors(&d).is_empty(), "{:?}", d.diagnostics);
        // Spectre does not: AMP is another name, undefined
        let d = build("/w/top.scs", &files, &o).unwrap();
        assert!(d.levels[0].children[0].bound.is_none());
        assert_eq!(told(&d, "symbol-subckt-undefined").len(), 1);
    }

    #[test]
    fn a_binding_that_gives_no_ports_is_an_error_that_says_why() {
        let files = MemoryProvider::new()
            .with("/w/top.sp", &top(TOP))
            .with("/w/lib/amp.scs", AMP)
            .with("/w/lib/top.scs", "// unit\ninclude \"core.scs\"\n")
            .with("/w/lib/core.scs", AMP);
        let cases = [
            (bound("/w/lib/gone.scs", "amp"), "/w/lib/gone.scs cannot be read"),
            (bound("/w/lib/amp.scs", "opamp"), "/w/lib/amp.scs does not define opamp"),
            (
                bound("/w/lib/top.scs", "amp"),
                "amp is defined in /w/lib/core.scs, a file the entry includes; a bound definition must be in the \
                 unit's entry",
            ),
        ];
        for (b, why) in cases {
            let d = build("/w/top.sp", &files, &options(vec![b], &[])).unwrap();
            let errors = told(&d, "view-binding-undefined");
            assert_eq!(errors.len(), 1, "{why}: {:?}", d.diagnostics);
            assert!(errors[0].contains(why) && errors[0].contains("so X1 is drawn as a box"), "{}", errors[0]);
            assert!(d.levels[0].children[0].bound.is_some());
            assert!(told(&d, "symbol-subckt-undefined").len() == 1, "only leaf is undefined: {:?}", d.diagnostics);
        }
    }

    #[test]
    fn a_binding_wins_over_a_definition_of_the_same_name_with_a_hint_and_nodes_are_counted() {
        let text = top(".subckt amp p q r\n.ends\nX1 a b amp\nX2 a amp\n.end\n");
        let files = MemoryProvider::new().with("/w/top.sp", &text).with("/w/lib/amp.scs", AMP);
        let d = build("/w/top.sp", &files, &options(vec![bound("/w/lib/amp.scs", "amp")], &[])).unwrap();
        assert_eq!(pins(&d, "X1"), 2);
        assert!(errors(&d).is_empty(), "{:?}", d.diagnostics);
        let shadows = told(&d, "view-binding-shadows");
        assert_eq!(shadows.len(), 1);
        assert!(shadows[0].contains("the subcircuit amp that top.sp defines"), "{}", shadows[0]);
        let ports = told(&d, "view-binding-ports");
        assert_eq!(
            ports,
            ["X2 has 1 nodes and amp of /w/lib/amp.scs, which amp is bound to, has 2 ports: they are paired in order"]
        );
    }

    #[test]
    fn auto_include_does_not_look_for_a_bound_name() {
        // the Library defines amp twice and leaf once; amp is bound, leaf is not
        let files = MemoryProvider::new()
            .with("/w/top.sp", &top(TOP))
            .with("/w/lib/amp.scs", AMP)
            .with("/w/other/a.inc", "* a\n.subckt amp p q\n.ends\n")
            .with("/w/other/b.inc", "* b\n.subckt amp p q\n.ends\n")
            .with("/w/other/leaf.inc", "* leaf\n.subckt leaf p\n.ends\n");
        let mut index = crate::LibraryIndex::default();
        let paths: Vec<String> = ["/w/other/a.inc", "/w/other/b.inc", "/w/other/leaf.inc"].map(String::from).to_vec();
        assert!(index.update(&paths, &files, false).is_empty());
        let library = crate::LibraryProvider { files: &files, index: &index, enabled: true };
        let o = options(vec![bound("/w/lib/amp.scs", "amp")], &[]);
        let d = build("/w/top.sp", &library, &o).unwrap();
        let x1 = d.levels[0].children.iter().find(|c| c.instance == "X1").unwrap();
        assert!(x1.bound.is_some() && x1.candidates.is_empty());
        assert!(!d.diagnostics.iter().any(|x| x.message.contains("is defined 2 times in the Library")));
        assert!(errors(&d).is_empty(), "{:?}", d.diagnostics);
        // leaf is included as before; the reading depends on the Library through it alone
        let paths: Vec<&str> = d.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, ["top.sp", "other/leaf.inc"]);
        let r = crate::build_file("/w/top.sp", "top.sp", &library, &o).unwrap();
        assert!(r.inputs.library);
        // with leaf bound too, nothing is looked for
        let leaf = Binding {
            name: "leaf".into(),
            entry: "/w/other/leaf.inc".into(),
            definition: "leaf".into(),
            ..Binding::default()
        };
        let o = options(vec![bound("/w/lib/amp.scs", "amp"), leaf], &[]);
        let r = crate::build_file("/w/top.sp", "top.sp", &library, &o).unwrap();
        assert!(!r.inputs.library);
        let paths: Vec<&str> = r.document.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, ["top.sp"]);
    }

    /// Files whose `large` file is too large to read.
    struct Large<'a> {
        files: &'a MemoryProvider,
        large: &'a str,
    }

    impl rnl_runtime::source::Provider for Large<'_> {
        fn read(&self, path: &str) -> Option<String> {
            (path != self.large).then(|| self.files.read(path)).flatten()
        }
        fn too_large(&self, path: &str) -> bool {
            path == self.large
        }
    }

    /// A symbol file of `symbols`, each `(name, x)`: a symbol whose pins `in` and `out` are at
    /// `(-x, 0)` and `(x, 0)`.
    fn symbol_file(symbols: &[(&str, f64)]) -> String {
        let mut text = String::from(
            "@RNL(type=\"header\") {\n  @VERSION(\"0.4\");\n  @PACKAGE(name=\"unit-symbols\", version=\"1.0\")\n}\n@RNL {\n",
        );
        for (name, x) in symbols {
            text.push_str(&format!(
                "  ${name} = @DEFINE-SYMBOL(box=[-{x}, -1, {x}, 1]) {{ (-{x}, 0) @PIN(terminal=\"in\"); ({x}, 0) @PIN(terminal=\"out\") }};\n"
            ));
        }
        text.push_str("}\n");
        text
    }

    /// The places of the pins of the instance `name` of the top level, in its symbol.
    fn pin_places(d: &Document, name: &str) -> Vec<[f64; 2]> {
        let o = d.objects.iter().position(|o| o.name == name && o.level == 0 && o.pin.is_none()).unwrap();
        d.objects.iter().filter_map(|p| p.pin.as_ref().filter(|p| p.owner == o)).map(|p| p.local_at).collect()
    }

    #[test]
    fn a_bound_instance_is_drawn_with_the_symbol_of_its_symbol_file() {
        let with = |symbols: &[(&str, f64)]| {
            let files = MemoryProvider::new()
                .with("/w/top.sp", &top(TOP))
                .with("/w/lib/amp.scs", AMP)
                .with("/w/sym/amp.rnl", &symbol_file(symbols));
            let b = Binding { symbol: Some("/w/sym/amp.rnl".into()), ..bound("/w/lib/amp.scs", "amp") };
            build("/w/top.sp", &files, &options(vec![b], &["leaf"])).unwrap()
        };
        // the symbol named as the definition, among others
        let d = with(&[("other", 5.0), ("amp", 3.0)]);
        assert!(errors(&d).is_empty() && told(&d, "view-binding-symbol").is_empty(), "{:?}", d.diagnostics);
        assert_eq!(pin_places(&d, "X1"), [[-3.0, 0.0], [3.0, 0.0]]);
        // the only symbol, whatever its name
        let d = with(&[("amp_sym", 4.0)]);
        assert_eq!(pin_places(&d, "X1"), [[-4.0, 0.0], [4.0, 0.0]]);
        assert!(told(&d, "view-binding-symbol").is_empty());
        // several, none named so: a warning and the default box
        let d = with(&[("a", 4.0), ("b", 5.0)]);
        let told_ = told(&d, "view-binding-symbol");
        assert_eq!(told_, ["/w/sym/amp.rnl, the symbol file of amp, defines $a and $b, none named amp; its instances are drawn with the default box"]);
        assert_eq!(pin_places(&d, "X1"), [[-1.0, 0.0], [1.0, 0.0]]);
        assert!(errors(&d).is_empty(), "{:?}", d.diagnostics);
    }

    #[test]
    fn a_symbol_file_that_cannot_be_used_is_a_warning() {
        let files = MemoryProvider::new()
            .with("/w/top.sp", &top(TOP))
            .with("/w/lib/amp.scs", AMP)
            .with("/w/sym/plain.rnl", "@RNL { $amp = @DEFINE-SYMBOL { (0, 0) @PIN(terminal=\"in\") } }\n");
        for (symbol, why) in [
            ("/w/sym/gone.rnl", "cannot be read"),
            ("/w/sym/plain.rnl", "has no header record with @PACKAGE, so it is not a package (2.7, 16.2)"),
        ] {
            let b = Binding { symbol: Some(symbol.into()), ..bound("/w/lib/amp.scs", "amp") };
            let d = build("/w/top.sp", &files, &options(vec![b], &["leaf"])).unwrap();
            assert_eq!(
                told(&d, "view-binding-symbol"),
                [format!("{symbol}, the symbol file of amp, {why}; its instances are drawn with the default box")]
            );
            assert!(errors(&d).is_empty(), "{:?}", d.diagnostics);
            assert_eq!(pin_places(&d, "X1"), [[-1.0, 0.0], [1.0, 0.0]]);
        }
    }

    #[test]
    fn a_bound_entry_too_large_to_read_says_so() {
        let files = MemoryProvider::new().with("/w/top.sp", &top(TOP)).with("/w/lib/amp.scs", AMP);
        let large = Large { files: &files, large: "/w/lib/amp.scs" };
        let d = build("/w/top.sp", &large, &options(vec![bound("/w/lib/amp.scs", "amp")], &["leaf"])).unwrap();
        let errors = told(&d, "view-binding-undefined");
        assert_eq!(errors.len(), 1);
        assert!(
            errors[0]
                .contains("/w/lib/amp.scs cannot be read: it is larger than 256 MiB, a limit of this implementation"),
            "{}",
            errors[0]
        );
    }

    #[test]
    fn the_reading_cache_parses_only_the_bound_files_that_changed() {
        let mut files = MemoryProvider::new()
            .with("/w/lib/amp.scs", AMP)
            .with("/w/lib/buf.scs", AMP.replace("amp", "buf").as_str());
        files.insert("/w/top.sp", &top("X1 a b amp\nX2 a b buf\n.end\n"));
        let buf = Binding {
            name: "buf".into(),
            entry: "/w/lib/buf.scs".into(),
            definition: "buf".into(),
            ..Binding::default()
        };
        let o = options(vec![bound("/w/lib/amp.scs", "amp"), buf], &[]);
        let mut cache = ReadingCache::new();
        let before = parsed();
        let first = build_file_cached("/w/top.sp", "top.sp", &files, &o, &mut cache).unwrap();
        assert_eq!(parsed() - before, 2);
        // the same files: nothing parsed; the top file changed: its host read again, no bound file parsed
        build_file_cached("/w/top.sp", "top.sp", &files, &o, &mut cache).unwrap();
        files.insert("/w/top.sp", &top("X1 a b amp\nX2 a b buf\n* changed\n.end\n"));
        build_file_cached("/w/top.sp", "top.sp", &files, &o, &mut cache).unwrap();
        assert_eq!(parsed() - before, 2);
        // one bound file changed: that one parsed again, and the result depends on it
        files.insert("/w/lib/amp.scs", &AMP.replace("(in out)", "(in out vdd)"));
        let r = build_file_cached("/w/top.sp", "top.sp", &files, &o, &mut cache).unwrap();
        assert_eq!(parsed() - before, 3);
        // X1's two nodes now meet three ports
        assert_eq!(told(&r.document, "view-binding-ports").len(), 1);
        let hash = |r: &crate::FileResult| {
            r.inputs.files.iter().find(|f| f.role == "bound" && f.path == "/w/lib/amp.scs").map(|f| f.hash.clone())
        };
        assert!(hash(&first).is_some() && hash(&first) != hash(&r));
        assert_eq!(r.children.iter().filter(|c| c.bound.is_some()).count(), 2);
        // a cleared cache parses again
        cache.clear();
        build_file_cached("/w/top.sp", "top.sp", &files, &o, &mut cache).unwrap();
        assert_eq!(parsed() - before, 5);
    }

    /// The time a file reading takes with `n` bound children, each its own entry: without a cache,
    /// through a cache that is cold, through one warm after the top file changed (its host read
    /// again, no bound file parsed), and with nothing changed. Run with `--release --ignored
    /// --nocapture`.
    #[test]
    #[ignore]
    fn time_bound_children() {
        use std::time::Instant;
        for n in [50, 500, 10_000] {
            let mut files = MemoryProvider::new();
            let mut body = String::new();
            let mut bindings = Vec::new();
            for k in 0..n {
                let entry = format!("/w/lib/u{k}.scs");
                let mut unit = format!("// unit {k}\nsubckt u{k} (in out vdd vss b0 b1 b2 b3) gain=2\n");
                for d in 0..40 {
                    unit.push_str(&format!("M{d} (out in vss vss) nch w=1u l=0.1u\n"));
                }
                unit.push_str(&format!("ends u{k}\n"));
                files.insert(&entry, &unit);
                body.push_str(&format!("X{k} a b vdd 0 c0 c1 c2 c3 u{k}\n"));
                bindings.push(Binding {
                    name: format!("u{k}"),
                    entry,
                    definition: format!("u{k}"),
                    ..Binding::default()
                });
            }
            files.insert("/w/top.sp", &format!("* top\n{body}.end\n"));
            let o = options(bindings, &[]);
            let time = |f: &mut dyn FnMut()| {
                let t = Instant::now();
                f();
                t.elapsed().as_secs_f64() * 1000.0
            };
            let unbound = time(&mut || {
                build_file_cached("/w/top.sp", "top.sp", &files, &options(vec![], &[]), &mut ReadingCache::new())
                    .unwrap();
            });
            let plain = time(&mut || {
                crate::build_file("/w/top.sp", "top.sp", &files, &o).unwrap();
            });
            let mut cache = ReadingCache::new();
            let cold = time(&mut || {
                build_file_cached("/w/top.sp", "top.sp", &files, &o, &mut cache).unwrap();
            });
            files.insert("/w/top.sp", &format!("* top changed\n{body}.end\n"));
            let warm = time(&mut || {
                build_file_cached("/w/top.sp", "top.sp", &files, &o, &mut cache).unwrap();
            });
            let same = time(&mut || {
                build_file_cached("/w/top.sp", "top.sp", &files, &o, &mut cache).unwrap();
            });
            eprintln!(
                "{n} bound children: unbound {unbound:.1} ms, no cache {plain:.1} ms, cold {cold:.1} ms, \
                 warm (top changed) {warm:.1} ms, nothing changed {same:.1} ms"
            );
        }
    }
}
