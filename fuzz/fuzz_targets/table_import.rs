//! REQ-19-004: tabele CSV i XLSX z obcych źródeł nie mogą spanikować programu.
#![no_main]
use bc_io::table::{read, TableOptions};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(t) = read(data, &TableOptions::default()) {
        assert!(t.rows.iter().all(|r| r.len() == t.columns.len()));
    }
});
