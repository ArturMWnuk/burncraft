//! REQ-02-103: HEIC przez kodek systemowy (ADR 0018 §6). Próbkę `sample.heic` zapisał
//! koder systemu Windows: 128 × 64 px, lewa połowa ciemnoczerwona, prawa jasnoszara.

use bc_image::{decode, embed, is_image};

const SAMPLE: &[u8] = include_bytes!("sample.heic");

#[test]
fn req_02_103_heic_is_recognized_and_errors_are_clear() {
    assert!(is_image(SAMPLE));
    let e = embed(&SAMPLE[..40]).unwrap_err().to_string();
    assert!(e.contains("HEIC"), "{e}");
}

#[test]
fn req_02_103_heic_imports_with_system_codec() {
    match embed(SAMPLE) {
        Ok(e) => {
            assert_eq!((e.width, e.height, e.bits), (128, 64, 8));
            assert!(e.data.starts_with(b"\x89PNG"), "w projekcie jest PNG");
            let d = decode(&e.data).unwrap();
            assert!(d.at(20, 30) < 30_000 && d.at(100, 30) > 55_000);
        }
        // bez kodeka (np. maszyna CI) komunikat mówi, co zainstalować
        Err(e) => {
            let e = e.to_string();
            assert!(e.contains("HEIC") && e.contains("kodek"), "{e}");
        }
    }
}
