//! REQ-19-004: pliki fontów (TTF, OTF, SHX, SVG) z obcych źródeł nie mogą spanikować programu.
#![no_main]
use bc_doc::text::{Run, TextSpec};
use bc_text::{FontSource, Library};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let mut lib = Library::empty();
    if lib.add_data("fuzz", data.to_vec(), FontSource::User).is_err() {
        return;
    }
    for f in lib.faces().iter().filter(|f| f.source == FontSource::User).take(2) {
        let spec = TextSpec {
            runs: vec![Run { text: "AVfi Zażółć\n1".into(), font: f.font(), ..Run::default() }],
            ..TextSpec::default()
        };
        let _ = bc_text::layout(&lib, &spec, None);
    }
});
