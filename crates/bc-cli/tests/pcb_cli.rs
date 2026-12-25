//! `burncraft-cli pcb`: negatyw miedzi z wiersza poleceń (REQ-11-042).

use std::process::Command;

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_burncraft-cli"))
}

fn demo(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../bc-io/tests/fixtures/pcb")
        .join(name)
}

#[test]
fn req_11_042_pcb_from_command_line() {
    let d = std::env::temp_dir().join(format!("bc-cli-pcb-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    for name in ["plytka.gcode", "plytka.bcraft"] {
        let out = d.join(name);
        let o = cli()
            .arg("pcb")
            .arg(demo("demo-F_Cu.gbr"))
            .arg(&out)
            .arg("--outline")
            .arg(demo("demo-Edge_Cuts.gbr"))
            .arg("--drill")
            .arg(demo("demo-PTH.drl"))
            .args(["--beam", "0.25", "--speed", "50", "--power", "15"])
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(o.status.success(), "{err}");
        assert!(err.contains("40.0 × 30.0 mm"), "{err}");
        assert!(err.contains("ostrzeżenie"), "odstęp 0,2 mm: {err}");
        assert!(std::fs::metadata(&out).unwrap().len() > 1000);
    }
    let g = std::fs::read_to_string(d.join("plytka.gcode")).unwrap();
    assert!(g.contains("S150") && g.contains("F3000"), "prędkość i moc");
    // błąd: kod wyjścia 2
    let o = cli()
        .arg("pcb")
        .arg(demo("nie-ma.gbr"))
        .arg(d.join("x.gcode"))
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(2));
    // zwykła konwersja Gerber → SVG
    let svg = d.join("miedz.svg");
    assert!(cli()
        .arg("convert")
        .arg(demo("demo-F_Cu.gbr"))
        .arg(&svg)
        .status()
        .unwrap()
        .success());
    assert!(std::fs::read_to_string(&svg).unwrap().contains("<path"));
    let _ = std::fs::remove_dir_all(&d);
}
