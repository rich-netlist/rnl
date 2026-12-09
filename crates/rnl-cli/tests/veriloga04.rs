//! Verilog-A files (2.9): in a file of 0.4, the Verilog-A file that Spectre's `ahdl_include` or
//! HSPICE's `.hdl` brings in is read for its `//` records. Each module is a level, known by its name
//! or by the name `-master` gives it, whose terminals are its ports, a vector port one terminal for
//! each bit from the left bound of its range to the right; its `# @SET-SYMBOL` gives the instances of
//! it their block symbol, and it holds nothing else: DEFINE-SYMBOL, DEFINE-STYLE and `# @SET-SYMBOL`;
//! outside its modules, a Verilog-A file holds only header records. A compiled model is not read,
//! and a file of 0.3 reads no Verilog-A file.

use std::path::Path;

use rnl_runtime::diag::{codes, Code, Severity};
use rnl_runtime::source::MemoryProvider;
use rnl_runtime::{Interpretation, Options};
use rnl_solve::interpret_file;

/// The module `vco` of the example of 2.9, with its header record.
const VCO: &str = "// @RNL(type=\"header\") { @VERSION(\"0.4\")}\n`include \"disciplines.vams\"\n\
    module vco(vin, out, vdd, vss);\n  inout vin, out, vdd, vss;\n  electrical vin, out, vdd, vss;\n  parameter real f0 = 1e9;\n\
    // @RNL {\n//   %vco = @DEFINE-SYMBOL(box=[-3, -3, 3, 3]) {\n//     @RECTANGLE {(-2, -2) (2, 2)};\n\
    //     (-3, 0) @PIN(terminal=\"vin\", direction=\"left\");\n//     (3, 0) @PIN(terminal=\"out\", direction=\"right\");\n\
    //     (0, 3) @PIN(terminal=\"vdd\", direction=\"up\");\n//     (0, -3) @PIN(terminal=\"vss\", direction=\"down\")\n\
    //   };\n//   # @SET-SYMBOL %vco\n// }\n  analog begin\n    V(out) <+ 0;\n  end\nendmodule\n";

/// A module with vector ports of both directions, and no header record: it takes the version of the
/// file that brings it in.
const DAC: &str = "module dac(d, e, out);\n  inout [3:0] d;\n  inout [0:2] e;\n  inout out;\n  electrical [3:0] d;\n\
    electrical [0:2] e;\n  electrical out;\n// @RNL {\n//   %dac = @DEFINE-SYMBOL(box=[-3, -3, 3, 3]) {\n\
    //     @RECTANGLE {(-2, -2) (2, 2)};\n//     (-3, 1) @PIN(terminal=[\"d[3]\", \"d[2]\", \"d[1]\", \"d[0]\"], direction=\"left\");\n\
    //     (-3, -1) @PIN(terminal=[\"e[0]\", \"e[1]\", \"e[2]\"], direction=\"left\");\n\
    //     (3, 0) @PIN(terminal=\"out\", direction=\"right\")\n//   };\n//   # @SET-SYMBOL %dac\n// }\nendmodule\n";

fn read(main: &str, text: &str) -> Interpretation {
    let files = MemoryProvider::new().with(main, text).with("vco.va", VCO).with("dac.va", DAC);
    interpret_file(Path::new(main), None, &files, &Options { std: false, ..Options::default() }).unwrap()
}

/// A Spectre netlist of `version`, with `lines` after its header record and `body` as its last record.
fn spectre(version: &str, lines: &str, body: &str) -> Interpretation {
    read(
        "t.scs",
        &format!("// t\n// @RNL(type=\"header\") {{ @VERSION(\"{version}\")}}\n{lines}// @RNL {{ {body} }}\n"),
    )
}

fn of(r: &Interpretation, severity: Severity) -> Vec<(Code, String)> {
    r.diagnostics().into_iter().filter(|d| d.severity == severity).map(|d| (d.code, r.sink.render(d))).collect()
}

/// The name of the symbol each instance of the main level is drawn with, "-" for none.
fn symbol(r: &Interpretation, name: &str) -> String {
    let level = r.model.levels.iter().find(|l| l.title == "t.scs" || l.title == "t.sp").unwrap();
    let o = level.objects.iter().find(|o| o.kind == "instance" && o.id == format!("#{name}")).unwrap();
    o.symbol.as_ref().map_or("-".into(), |s| s.name.clone())
}

/// No error and no violation.
fn holds(r: &Interpretation) -> bool {
    of(r, Severity::Error).is_empty() && of(r, Severity::Violation).is_empty()
}

#[test]
fn a_module_that_ahdl_include_brings_in_gives_its_instances_its_block_symbol() {
    let lines = "ahdl_include \"vco.va\"\nI1 (ctl out vdd 0) vco f0=2e9\n";
    let body = "#I1:vin @ASSERT-TERMINAL(net=\"ctl\"); #I1:vss @ASSERT-TERMINAL(net=\"0\")";
    let r = spectre("0.4", lines, body);
    assert!(holds(&r), "{:?}", r.diagnostics().iter().map(|d| r.sink.render(d)).collect::<Vec<_>>());
    assert_eq!(symbol(&r, "I1"), "%vco");
    // the file level of the Verilog-A file is below the main file's, and the module below it
    let file = r.doc.levels.iter().position(|l| l.file == "vco.va" && l.kind == rnl_runtime::host::LevelKind::File);
    let module = r.doc.levels.iter().position(|l| l.name == "vco").unwrap();
    assert_eq!(r.doc.levels[module].parent, file);
    assert_eq!(r.doc.levels[file.unwrap()].parent, Some(0));
    assert!(!r.doc.levels[module].circuit);
    assert!(r.doc.is_module(module));
    assert_eq!(r.doc.levels[module].ports, ["vin", "out", "vdd", "vss"]);
    // the wrong net does not hold
    assert!(!holds(&spectre("0.4", lines, "#I1:vin @ASSERT-TERMINAL(net=\"out\")")));
}

#[test]
fn ahdl_include_in_spice_mode_reads_a_name_in_quotes_with_spaces() {
    // Spectre switched into SPICE mode reads `ahdl_include` too (2.9), and its file name in quotes
    // may hold spaces, as in Spectre mode
    let text = "// t\n// @RNL(type=\"header\") { @VERSION(\"0.4\")}\nsimulator lang=spice\n\
                ahdl_include \"two words.va\" -master \"vco\"\nsimulator lang=spectre\nI1 (ctl out vdd 0) vco\n\
                // @RNL { #I1:vin @ASSERT-TERMINAL(net=\"ctl\") }\n";
    let files = MemoryProvider::new().with("t.scs", text).with("two words.va", VCO);
    let r = interpret_file(Path::new("t.scs"), None, &files, &Options { std: false, ..Options::default() }).unwrap();
    assert!(holds(&r), "{:?}", r.diagnostics().iter().map(|d| r.sink.render(d)).collect::<Vec<_>>());
    assert_eq!(symbol(&r, "I1"), "%vco");
    assert!(r.doc.levels.iter().any(|l| l.file == "two words.va"));
}

#[test]
fn hdl_in_the_spice_mode_of_a_spectre_file_brings_in_its_module() {
    // `.hdl` in the SPICE mode of a Spectre file reads the Verilog-A file, as in a SPICE file (2.9)
    let text = "// t\n// @RNL(type=\"header\") { @VERSION(\"0.4\")}\nsimulator lang=spice\n.hdl \"vco.va\"\n\
                simulator lang=spectre\nI1 (ctl out vdd 0) vco\n// @RNL { #I1:vin @ASSERT-TERMINAL(net=\"ctl\") }\n";
    let r = read("t.scs", text);
    assert!(holds(&r), "{:?}", r.diagnostics().iter().map(|d| r.sink.render(d)).collect::<Vec<_>>());
    assert_eq!(symbol(&r, "I1"), "%vco");
}

#[test]
fn hdl_brings_in_a_module_with_one_terminal_for_each_bit_of_a_vector_port() {
    let text = "* t\n* @RNL(type=\"header\") { @VERSION(\"0.4\")}\n.hdl 'dac.va'\nX1 a3 a2 a1 a0 b0 b1 b2 y DAC\n\
                * @RNL { #X1:d[3] @ASSERT-TERMINAL(net=\"a3\"); #X1:d[0] @ASSERT-TERMINAL(net=\"a0\"); \
                #X1:e[0] @ASSERT-TERMINAL(net=\"b0\"); #X1:e[2] @ASSERT-TERMINAL(net=\"b2\"); #X1:out @ASSERT-TERMINAL(net=\"y\") }\n.end\n";
    let r = read("t.sp", text);
    assert!(holds(&r), "{:?}", r.diagnostics().iter().map(|d| r.sink.render(d)).collect::<Vec<_>>());
    // an instance of HSPICE names the module in any case; the names of its terminals keep theirs
    assert_eq!(symbol(&r, "X1"), "%dac");
    let module = r.doc.levels.iter().position(|l| l.name == "dac").unwrap();
    assert_eq!(r.doc.levels[module].ports, ["d[3]", "d[2]", "d[1]", "d[0]", "e[0]", "e[1]", "e[2]", "out"]);
    let r = read("t.sp", &text.replace("\"a3\"); #X1:d[0]", "\"a0\"); #X1:d[0]"));
    assert!(!holds(&r));
}

#[test]
fn master_gives_the_module_the_name_the_netlist_knows_it_by() {
    let lines = "ahdl_include \"vco.va\" -master myvco\nI1 (ctl out vdd 0) myvco\nI2 (a b c d) vco\n";
    let r = spectre("0.4", lines, "");
    assert_eq!(symbol(&r, "I1"), "%vco");
    assert_ne!(symbol(&r, "I2"), "%vco");
    let hints = of(&r, Severity::Hint);
    assert!(hints.iter().any(|(c, m)| *c == codes::SYMBOL_SUBCKT_UNDEFINED && m.contains("I2")), "{hints:?}");
}

#[test]
fn a_compiled_model_is_not_read_and_a_file_not_found_gives_a_warning() {
    let lines = "ahdl_include \"model.osdi\"\nahdl_include \"missing.va\"\nI1 (a b) model\n";
    let r = spectre("0.4", lines, "");
    assert_eq!(of(&r, Severity::Error), Vec::new());
    let warnings = of(&r, Severity::Warning);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert_eq!(warnings[0].0, codes::HOST_VERILOGA_NOT_FOUND);
    assert!(warnings[0].1.contains("t.scs:4"), "{warnings:?}");
    assert_eq!(r.doc.sources.len(), 1);
}

#[test]
fn a_file_of_0_3_reads_no_verilog_a_file() {
    let lines = "ahdl_include \"vco.va\"\nI1 (ctl out vdd 0) vco f0=2e9\n";
    let r = spectre("0.3", lines, "");
    assert_eq!(r.doc.sources.len(), 1);
    assert!(r.doc.levels.iter().all(|l| l.file != "vco.va"));
    assert_ne!(symbol(&r, "I1"), "%vco");
    let r = read(
        "t.sp",
        "* t\n* @RNL(type=\"header\") { @VERSION(\"0.3\")}\n.hdl 'dac.va'\nX1 a3 a2 a1 a0 b0 b1 b2 y dac\n.end\n",
    );
    assert_eq!(r.doc.sources.len(), 1);
}

/// The codes of the errors of `r` with their lines in the Verilog-A file `file`.
fn errors_in(r: &Interpretation, file: &str) -> Vec<(Code, u32)> {
    r.diagnostics()
        .into_iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| (d.code, d.loc.as_ref().filter(|l| l.file == file).map_or(0, |l| l.line)))
        .collect()
}

/// The module `m` of `m.va`, whose record, on lines 4 to 9, writes `body` on line 8, after a style,
/// its symbol and its block symbol; `before` is written before the module, and `after` after its
/// record, from line 10.
fn module(before: &str, body: &str, after: &str) -> Interpretation {
    let va = format!(
        "// @RNL(type=\"header\") {{ @VERSION(\"0.4\")}}\n{before}module m(a, b);\n  inout a, b;\n// @RNL {{\n\
         //   $ST = @DEFINE-STYLE(linecolor=\"#123456\") {{}};\n\
         //   %s = @DEFINE-SYMBOL(box=[-2, -2, 2, 2]) {{ @RECTANGLE {{(-1, -1) (1, 1)}}; \
         (-2, 0) @PIN(terminal=\"a\", direction=\"left\"); (2, 0) @PIN(terminal=\"b\", direction=\"right\") }};\n\
         //   # @SET-SYMBOL %s;\n//   {body}\n// }}\n{after}endmodule\n"
    );
    let files = MemoryProvider::new()
        .with("t.scs", "// t\n// @RNL(type=\"header\") { @VERSION(\"0.4\")}\nahdl_include \"m.va\"\nI1 (x y) m\n")
        .with("m.va", &va);
    interpret_file(Path::new("t.scs"), None, &files, &Options { std: false, ..Options::default() }).unwrap()
}

#[test]
fn a_module_holds_only_symbols_styles_and_its_block_symbol() {
    let r = module("", "%t = @DEFINE-SYMBOL { (0, 0) @CIRCLE(radius=1) }", "");
    assert_eq!(errors_in(&r, "m.va"), Vec::new());
    assert_eq!(symbol(&r, "I1"), "%s");
    // anything else fails, with an error at the statement, and the block symbol still holds
    for body in [
        "{#R1 #R2} @ALIGN(\"y\")",
        "(0, 0) @TEXT(\"x\")",
        "%u = %s",
        "@USE-PACKAGE(name=\"rnl-std-all\", version=\"0.4\")",
        "# @SELECT-INSTANCE(name=\"*\") => @SET-SYMBOL %s",
        "&a @CURRENT(\"in\")",
    ] {
        let r = module("", body, "");
        assert_eq!(errors_in(&r, "m.va"), [(codes::KEYWORD_NOT_IN_MODULE, 8)], "{body}");
        assert_eq!(symbol(&r, "I1"), "%s", "{body}");
    }
}

#[test]
fn a_record_of_a_module_with_scope_or_of_the_solver_fails() {
    for header in ["(scope=\"m\")", "(type=\"generated\")"] {
        let r = module("", "", &format!("// @RNL{header} {{ $X = @DEFINE-STYLE {{}} }}\n"));
        assert_eq!(errors_in(&r, "m.va"), [(codes::KEYWORD_NOT_IN_MODULE, 10)], "{header}");
    }
}

#[test]
fn outside_its_modules_a_verilog_a_file_holds_only_header_records() {
    let r = module("// @RNL { $S0 = @DEFINE-STYLE {} }\n", "", "");
    assert_eq!(errors_in(&r, "m.va"), [(codes::HOST_VERILOGA_FILE_RECORD, 2)]);
    assert_eq!(symbol(&r, "I1"), "%s");
}

/// A directory of its own for a test that writes files, with the files of a Spectre netlist of 0.4
/// that brings in `vco.va`.
fn written(name: &str) -> std::path::PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("veriloga04").join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let top = "// t\n// @RNL(type=\"header\") { @VERSION(\"0.4\")}\nahdl_include \"vco.va\"\nI1 (ctl out vdd 0) vco\nR1 (out 0) resistor r=1k\n";
    std::fs::write(dir.join("t.scs"), top).unwrap();
    std::fs::write(dir.join("vco.va"), VCO).unwrap();
    dir
}

fn rnl(args: &[&str]) -> std::process::Output {
    std::process::Command::new(env!("CARGO_BIN_EXE_rnl")).args(args).output().unwrap()
}

#[test]
fn a_tool_writes_the_records_of_a_module_in_comments_of_verilog_a() {
    let dir = written("replace");
    let records = "@RNL(author=\"canvas\") {\n  %s = @DEFINE-SYMBOL(box=[-1, -1, 1, 1]) { @RECTANGLE {(-1, -1) (1, 1)}; \
        (-1, 0) @PIN(terminal=\"vin\", direction=\"left\"); (1, 0) @PIN(terminal=\"out\", direction=\"right\"); \
        (0, 1) @PIN(terminal=\"vdd\", direction=\"up\"); (0, -1) @PIN(terminal=\"vss\", direction=\"down\") };\n  # @SET-SYMBOL %s\n}\n";
    std::fs::write(dir.join("new.rnl"), records).unwrap();
    let path = |name: &str| dir.join(name).to_string_lossy().into_owned();
    let out = rnl(&["replace-records", &path("t.scs"), "--level", "vco", "--records", &path("new.rnl"), "--in-place"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let va = std::fs::read_to_string(dir.join("vco.va")).unwrap().replace("\r\n", "\n");
    // the records go before `endmodule`, each line behind `//`, and the module reads them
    let at = va.find("// @RNL(author=\"canvas\") {\n//   %s = @DEFINE-SYMBOL").expect(&va);
    assert!(at < va.find("endmodule").unwrap(), "{va}");
    assert!(!va.contains("%vco"), "{va}");
    assert_eq!(std::fs::read_to_string(dir.join("t.scs")).unwrap().lines().count(), 5);
    let files = rnl_files::FsProvider::new(&[]);
    let r = interpret_file(&dir.join("t.scs"), None, &files, &Options { std: false, ..Options::default() }).unwrap();
    assert_eq!(symbol(&r, "I1"), "%s");
}

#[test]
fn the_solver_writes_nothing_in_a_verilog_a_file() {
    let dir = written("solve");
    let out = rnl(&["solve", &dir.join("t.scs").to_string_lossy(), "-o", &dir.join("out").to_string_lossy()]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(std::fs::read_to_string(dir.join("out").join("vco.va")).unwrap(), VCO);
    assert!(std::fs::read_to_string(dir.join("out").join("t.scs")).unwrap().contains("type=\"generated\""));
}

#[test]
fn the_header_package_of_a_verilog_a_file_fills_in_for_the_level_that_brings_it_in() {
    // the main file uses no package p: the one the Verilog-A file's header record uses counts as
    // written in the main file's header record, as for any included file (2.9, 16.3)
    let header = "// @RNL(type=\"header\") { @VERSION(\"0.4\")}";
    assert!(VCO.starts_with(header));
    let vco = VCO.replacen(
        header,
        "// @RNL(type=\"header\") { @VERSION(\"0.4\"); @USE-PACKAGE(name=\"p\", version=\"1.0\", path=\"p.rnl\") }",
        1,
    );
    let package = "@RNL(type=\"header\") { @VERSION(\"0.4\"); @PACKAGE(name=\"p\", version=\"1.0\") }\n\
                   @RNL { $P_STYLE = @DEFINE-STYLE { } }\n";
    let main = "// t\n// @RNL(type=\"header\") { @VERSION(\"0.4\")}\nahdl_include \"vco.va\"\n\
                I1 (ctl out vdd 0) vco\n// @RNL { %e = $P_STYLE }\n";
    let files = MemoryProvider::new().with("t.scs", main).with("vco.va", &vco).with("p.rnl", package);
    let r = interpret_file(Path::new("t.scs"), None, &files, &Options { std: false, ..Options::default() }).unwrap();
    assert!(holds(&r), "{:?}", r.diagnostics().iter().map(|d| r.sink.render(d)).collect::<Vec<_>>());
    assert_eq!(symbol(&r, "I1"), "%vco");
}
