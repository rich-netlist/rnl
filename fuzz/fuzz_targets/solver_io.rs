//! A solver input of any bytes, and the result a solver gives for it, decoded as the core decodes
//! them. The input and the result are separated by a NUL byte, which JSON text never holds; a
//! result is decoded against the problems of the input.
#![no_main]

use rnl_solver_io::{decode_input, decode_result, parse_json};

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let (input, result) = match data.iter().position(|&b| b == 0) {
        Some(at) => (&data[..at], Some(&data[at + 1..])),
        None => (data, None),
    };
    let problems = match parse_json(input).ok().and_then(|value| decode_input(&value).ok()) {
        Some(input) => input.levels.into_iter().map(|level| level.problem).collect::<Vec<_>>(),
        None => Vec::new(),
    };
    if let Some(value) = result.and_then(|result| parse_json(result).ok()) {
        let _ = decode_result(&value, &problems);
    }
});
