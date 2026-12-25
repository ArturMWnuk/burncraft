//! REQ-02-082: importer nie może spanikować na dowolnych danych.
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = bc_io::gerber::import(data, &bc_io::ImportOptions::default());
    let _ = bc_io::gerber::board_outline(data);
});
