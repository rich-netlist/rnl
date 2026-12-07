//! RNL statements of any bytes, in one record of a fixed SPICE netlist, so that the fuzzer spends
//! its work on the language rather than on the host's syntax.
#![no_main]

#[path = "common.rs"]
mod common;

/// The netlist the statements are written in: a header, devices to name, a subcircuit and a bus.
const BEFORE: &str = "* fuzz\n\
* @RNL(type=\"header\") { @VERSION(\"0.4\") }\n\
R1 a b 1k\n\
R2 b c 2k\n\
C1 c 0 1p\n\
M1 d g s 0 nch\n\
X1 a c cell\n\
.subckt cell p q\n\
R3 p q 1\n\
.ends\n\
* @RNL {\n";

const AFTER: &str = "* }\n.end\n";

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let mut text = Vec::with_capacity(BEFORE.len() + data.len() + AFTER.len() + 64);
    text.extend_from_slice(BEFORE.as_bytes());
    for line in data.split(|&b| b == b'\n') {
        text.extend_from_slice(b"* ");
        text.extend_from_slice(line);
        text.push(b'\n');
    }
    text.extend_from_slice(AFTER.as_bytes());
    common::build("/w/top.sp", &text);
});
