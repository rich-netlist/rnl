//! A write request of any bytes, as an editor sends one. A JSON array is taken as the ops on a
//! fixed netlist, so that the fuzzer spends its work on the ops; an object is a whole request.
#![no_main]

use rnl_edit::WriteRequest;
use serde_json::{json, Value};

const NETLIST: &str = "* fuzz\nR1 a b 1k\nR2 b c 2k\nC1 c 0 1p\nX1 a c cell\n.subckt cell p q\nR3 p q 1\n.ends\n.end\n";

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let Ok(value) = serde_json::from_slice::<Value>(data) else { return };
    let value = match value {
        Value::Array(ops) => {
            json!({"language_version": "0.4", "dialect": "spice", "author": "fuzz", "netlist": NETLIST, "ops": ops})
        }
        other => other,
    };
    let Ok(request) = serde_json::from_value::<WriteRequest>(value) else { return };
    let _ = rnl_edit::write_diagnosed(&request);
});
