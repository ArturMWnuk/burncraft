//! REQ-19-004: import PDF i AI nie może spanikować na dowolnych danych.
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = bc_io::pdf::import(data, &bc_io::ImportOptions::default());
});
