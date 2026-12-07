//! A Spectre netlist of any bytes, with its RNL records, read and built as a viewer builds it.
#![no_main]

#[path = "common.rs"]
mod common;

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    common::build("/w/top.scs", data);
});
