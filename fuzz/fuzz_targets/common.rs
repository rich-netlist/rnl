//! What the targets that read a netlist share: the files beside the entry, and the build.

use rnl_runtime::source::MemoryProvider;
use rnl_view::BuildOptions;

/// A SPICE file the entry may include, with a subcircuit and an RNL record of its own.
const INCLUDED_SPICE: &str = "* included\n\
.subckt cell p q\n\
R1 p q 1k\n\
.ends\n\
* @RNL { #R1 @PLACE(0, 0) }\n";

/// A SPICE library with two sections, for `.lib lib.l tt` and `.lib lib.l ff`.
const LIBRARY_SPICE: &str = ".lib tt\n.model nch nmos\n.endl tt\n.lib ff\n.model nch nmos\n.endl ff\n";

/// A Spectre file the entry may include.
const INCLUDED_SPECTRE: &str = "simulator lang=spectre\n\
subckt cell (p q)\n\
r1 (p q) resistor r=1k\n\
ends cell\n";

/// A Spectre library with two sections, for `include "lib.scs" section=tt`.
const LIBRARY_SPECTRE: &str = "simulator lang=spectre\n\
library lib\n\
section tt\n\
model nch bsim4 type=n\n\
endsection tt\n\
section ff\n\
model nch bsim4 type=n\n\
endsection ff\n\
endlibrary lib\n";

/// A package the entry may import or include.
const PACKAGE: &str = "* @RNL(type=\"header\") { @VERSION(\"0.4\") }\n\
* @RNL { $BOX = @DEFINE-SYMBOL { (0, 1) @PIN(terminal=1); (0, -1) @PIN(terminal=2); (0, 0) @RECTANGLE(width=1, height=2) } }\n";

/// Read `text` as the file `entry`, with the files above beside it, and build its Document with
/// the parts a viewer asks for. The input is any bytes: invalid UTF-8 is replaced, as a viewer
/// replaces it.
pub fn build(entry: &str, text: &[u8]) {
    let text = String::from_utf8_lossy(text);
    let files = MemoryProvider::new()
        .with(entry, &text)
        .with("/w/inc.sp", INCLUDED_SPICE)
        .with("/w/lib.l", LIBRARY_SPICE)
        .with("/w/inc.scs", INCLUDED_SPECTRE)
        .with("/w/lib.scs", LIBRARY_SPECTRE)
        .with("/w/parts.rnl", PACKAGE);
    let options = BuildOptions {
        primitives: true,
        flylines: true,
        hints: true,
        status: true,
        constraints: true,
        ..BuildOptions::default()
    };
    let _ = rnl_view::build(entry, &files, &options);
}
