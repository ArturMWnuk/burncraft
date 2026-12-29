//! REQ-02-105: importer STL i OBJ nie może spanikować na dowolnych danych.
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let opt = bc_io::ImportOptions::default();
    let _ = bc_io::mesh3d::import(data, "m", false, &opt);
    let _ = bc_io::mesh3d::import(data, "m", true, &opt);
});
