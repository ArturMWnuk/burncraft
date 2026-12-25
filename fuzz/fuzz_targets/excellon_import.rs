//! REQ-02-083: importer nie może spanikować na dowolnych danych.
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = bc_io::excellon::import(data, &bc_io::ImportOptions::default());
});
