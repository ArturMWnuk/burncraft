//! ADR 0022 §7: odpowiedź kamery sieciowej nie może spanikować ani zużyć całej pamięci.
#![no_main]
use bc_camera::frame::Raw;
use bc_camera::mjpeg::Splitter;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Some((&n, data)) = data.split_first() else {
        return;
    };
    let mut s = Splitter::default();
    // porcje różnej wielkości, tak jak z sieci
    for part in data.chunks(usize::from(n) + 1) {
        s.push(part);
        while let Ok(Some(image)) = s.next_image() {
            let raw = Raw::encoded(image);
            // duże obrazy odrzuca limit, a tu spowolniłyby przebieg
            if raw.size().is_ok_and(|[w, h]| u64::from(w) * u64::from(h) < 4_000_000) {
                let _ = raw.frame();
            }
        }
    }
});
