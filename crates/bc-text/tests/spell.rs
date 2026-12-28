//! REQ-05-025: pisownia ze słownikami Hunspell wskazanymi przez użytkownika (ADR 0019 §6).
//! Słowniki testowe są własne i mają po kilka słów.

use bc_text::spell::Speller;

/// Folder tymczasowy usuwany po teście.
struct TempDir(std::path::PathBuf);

impl TempDir {
    fn new() -> TempDir {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let d = std::env::temp_dir().join(format!("bc-spell-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        TempDir(d)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn dir() -> TempDir {
    let d = TempDir::new();
    let w = |n: &str, s: &str| std::fs::write(d.path().join(n), s).unwrap();
    w(
        "pl_PL.aff",
        "SET UTF-8\nTRY aąeęijkloópsśtuwyzźż\nSFX A Y 1\nSFX A 0 em .\n",
    );
    w("pl_PL.dic", "3\nlaser/A\nżółw\nwarstwa\n");
    w("en_US.aff", "SET UTF-8\nTRY esianrtolcd\n");
    w("en_US.dic", "2\nlaser\nlayer\n");
    w("bez_pary.dic", "1\nx\n");
    d
}

#[test]
fn req_05_025_languages_come_from_the_user_folder() {
    let d = dir();
    assert_eq!(Speller::languages(d.path()).unwrap(), ["en_US", "pl_PL"]);
    assert!(Speller::languages(std::path::Path::new("nie/ma")).is_err());
    let e = Speller::load(d.path(), &["de_DE".into()])
        .unwrap_err()
        .to_string();
    assert!(e.contains("de_DE"), "{e}");
    assert!(Speller::load(d.path(), &["../pl_PL".into()]).is_err());
}

#[test]
fn req_05_025_finds_errors_with_positions_and_suggestions() {
    let d = dir();
    let s = Speller::load(d.path(), &["pl_PL".into()]).unwrap();
    let e = s.check("Laserem żułw 12, warstwa\nlayer");
    let words: Vec<(&str, usize, usize)> = e
        .iter()
        .map(|x| (x.word.as_str(), x.start, x.end))
        .collect();
    // pozycje w znakach
    assert_eq!(words, [("żułw", 8, 12), ("layer", 25, 30)]);
    assert!(e[0].suggestions.iter().any(|w| w == "żółw"), "{:?}", e[0]);
    // drugi język naraz
    let s = Speller::load(d.path(), &["pl_PL".into(), "en_US".into()]).unwrap();
    assert_eq!(s.check("layer żółw").len(), 0);
}
