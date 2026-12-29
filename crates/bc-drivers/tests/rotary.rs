//! Obrotnica, podajnik i mapa wysokości (M5.3, ADR 0024) na emulatorze GRBL z osią Y i A oraz na
//! emulatorze K40. Testy odtwarzają z ruchów maszyny, gdzie na przedmiocie trafiła wiązka.
#![allow(clippy::field_reassign_with_default)]

mod common_emu;

use std::f64::consts::PI;
use std::time::Duration;

use bc_doc::{
    Document, FeederAxis, GcodeUnits, JobOrigin, Kind, LayerMode, RotaryAxis, RotaryKind,
    StartFrom, Taper,
};
use bc_drivers::driver::*;
use bc_drivers::emu::{Block, EmuConfig};
use bc_drivers::height::HeightMap;
use bc_drivers::{axes, compile, CompileError, Context};
use bc_geom::Point;
use common_emu::*;

fn rect(x: f64, y: f64, w: f64, h: f64) -> Kind {
    Kind::Rect {
        x,
        y,
        w,
        h,
        radius: 0.,
    }
}

/// Uchwyt, 100 jednostek osi na obrót, przedmiot 80 mm.
fn rotary_doc(axis: RotaryAxis) -> Document {
    let mut d = rect_doc();
    d.rotary.enabled = true;
    d.rotary.kind = RotaryKind::Chuck;
    d.rotary.axis = axis;
    d.rotary.mm_per_rev = 100.0;
    d.rotary.object_diameter = 80.0;
    d
}

fn four() -> EmuConfig {
    let mut c = EmuConfig::variant("grblhal");
    c.axis_a = true;
    c
}

/// Program wykonany na emulatorze: tor maszyny.
fn burn(d: &Document, cfg: EmuConfig) -> Vec<Block> {
    let f = file(d);
    let e = emu(cfg);
    let mut dr = connect(&e);
    let j = run_job(&mut dr, &f);
    assert_eq!(j.status, JobStatus::Done, "{:?}\n{}", j, f.text());
    let t = e.lock().unwrap().trace.clone();
    t
}

fn job(d: &Document) -> bc_plan::Job {
    bc_plan::plan(d, &Default::default()).unwrap()
}

fn invalid(d: &Document) -> String {
    match compile("grbl", &job(d), &Context::from_document(d)) {
        Err(CompileError::Invalid(m)) => m,
        other => panic!("{other:?}"),
    }
}

fn bbox(p: impl Iterator<Item = (f64, f64)>) -> [f64; 4] {
    p.fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, (x, y)| {
        [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)]
    })
}

fn near(a: [f64; 4], b: [f64; 4], tol: f64) {
    assert!(
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < tol),
        "{a:?} zamiast {b:?}"
    );
}

/// Punkty wiązki na powierzchni walca: (x, łuk po obwodzie), z osi `axis` i wychylenia Y głowicy.
fn on_cylinder(
    t: &[Block],
    axis: RotaryAxis,
    per_rev: f64,
    turned: f64,
    object: f64,
) -> Vec<[(f64, f64); 2]> {
    t.iter()
        .filter(|b| b.on)
        .map(|b| {
            [(b.from, b.a[0]), (b.to, b.a[1])].map(|(p, a)| {
                let (turn, gantry) = match axis {
                    RotaryAxis::Y => (p[1], 0.0),
                    RotaryAxis::A => (a, p[1]),
                };
                let r = object / 2.0;
                (p[0], turn / per_rev * PI * turned + r * (gantry / r).asin())
            })
        })
        .collect()
}

fn ends(s: &[[(f64, f64); 2]]) -> impl Iterator<Item = (f64, f64)> + '_ {
    s.iter().flatten().copied()
}

#[test]
fn req_11_002_004_005_chuck_axis_moves_and_surface_speed() {
    let d = rotary_doc(RotaryAxis::Y);
    let t = burn(&d, EmuConfig::default());
    let s = on_cylinder(&t, RotaryAxis::Y, 100.0, 80.0, 80.0);
    near(bbox(ends(&s)), [10.0, 10.0, 40.0, 30.0], 2e-3);
    // ruch osi: obwód 251,33 mm odpowiada 100 jednostkom
    let top = t
        .iter()
        .filter(|b| b.on)
        .map(|b| b.to[1])
        .fold(0.0, f64::max);
    assert!((top - 30.0 * 100.0 / (PI * 80.0)).abs() < 1e-3, "{top}");
    // wiązka idzie po powierzchni 20 mm/s w obu kierunkach
    for (b, [p, q]) in t.iter().filter(|b| b.on).zip(&s) {
        let axis = Point::new(b.from[0], b.from[1]).distance(Point::new(b.to[0], b.to[1]));
        let surface = Point::new(p.0, p.1).distance(Point::new(q.0, q.1));
        let v = surface / (axis / (b.feed / 60.0));
        assert!((v - 20.0).abs() < 0.05, "{v} mm/s: {b:?}");
    }
    // jeden pełny obwód = jeden obrót
    let mut full = Document::new("obwód");
    full.rotary = d.rotary.clone();
    full.add(0, rect(0.0, 0.0, 5.0, PI * 80.0)).unwrap();
    let t = burn(&full, EmuConfig::default());
    let top = t
        .iter()
        .filter(|b| b.on)
        .map(|b| b.to[1])
        .fold(0.0, f64::max);
    assert!((top - 100.0).abs() < 1e-3, "{top}");
}

#[test]
fn req_11_001_005_roller_uses_roller_diameter() {
    let mut d = rotary_doc(RotaryAxis::Y);
    d.rotary.kind = RotaryKind::Roller;
    d.rotary.roller_diameter = 25.0;
    let s = on_cylinder(
        &burn(&d, EmuConfig::default()),
        RotaryAxis::Y,
        100.0,
        25.0,
        80.0,
    );
    near(bbox(ends(&s)), [10.0, 10.0, 40.0, 30.0], 2e-3);
    // średnica przedmiotu nie zmienia ruchu wałka
    let a = file(&d).bytes;
    d.rotary.object_diameter = 60.0;
    assert_eq!(a, file(&d).bytes);
}

#[test]
fn req_11_003_req_13_091_axis_a_and_direction() {
    let mut d = rotary_doc(RotaryAxis::A);
    let t = burn(&d, four());
    let s = on_cylinder(&t, RotaryAxis::A, 100.0, 80.0, 80.0);
    near(bbox(ends(&s)), [10.0, 10.0, 40.0, 30.0], 2e-3);
    // głowica nie rusza się w Y, także przy powrocie
    assert!(t.iter().all(|b| b.to[1] == 0.0));
    let text = file(&d).text().to_string();
    assert!(
        text.lines().all(|l| l.starts_with(';') || !l.contains('Y')),
        "{text}"
    );
    // sterownik bez osi A odrzuca program
    let e = emu(EmuConfig::default());
    let mut dr = connect(&e);
    for r in [
        dr.send_job(&file(&d), JobOptions::default()).map(|_| ()),
        dr.queue_job(&file(&d), JobOptions::default()).map(|_| ()),
    ] {
        assert!(matches!(r, Err(DriverError::Unsupported(_))), "{r:?}");
    }
    assert!(e.lock().unwrap().trace.is_empty(), "nic nie ruszyło");
    // odwrotny kierunek
    d.rotary.invert = true;
    let low = burn(&d, four())
        .iter()
        .filter(|b| b.on)
        .map(|b| b.a[1])
        .fold(0.0, f64::min);
    assert!((low + 30.0 * 100.0 / (PI * 80.0)).abs() < 1e-3, "{low}");
    // cale zmieniłyby skalę osi A
    d.gcode.units = GcodeUnits::Inch;
    assert!(invalid(&d).contains("mm"));
}

#[test]
fn req_11_003_axis_a_state_jog_zero_and_frame() {
    let e = emu(four());
    let mut d = connect(&e);
    d.wait_idle(Duration::from_secs(5));
    assert_eq!(d.status().a, Some(0.0));
    assert!(d.capabilities().rotary && d.capabilities().axes.contains(&"a".to_string()));
    d.jog(Axis::A, 25.0, 50.0).unwrap();
    d.wait_idle(Duration::from_secs(5));
    assert_eq!(e.lock().unwrap().apos(), 25.0);
    d.zero_a().unwrap();
    d.wait_idle(Duration::from_secs(5));
    assert_eq!(d.status().a, Some(0.0));
    d.move_a(Some(5.0), 10.0, None).unwrap();
    d.wait_idle(Duration::from_secs(5));
    assert_eq!(e.lock().unwrap().apos(), 35.0);
    assert_eq!(e.lock().unwrap().mpos()[0], 5.0);
    // ramka na osi A, bez wiązki
    let doc = rotary_doc(RotaryAxis::A);
    let (pts, letter) =
        axes::frame_points(&job(&doc), &Context::from_document(&doc), None, false).unwrap();
    assert_eq!(letter, 'A');
    let n = e.lock().unwrap().trace.len();
    d.frame_a(&pts, 50.0, None).unwrap();
    d.wait_idle(Duration::from_secs(5));
    let em = e.lock().unwrap();
    let far = em.trace[n..].iter().map(|b| b.a[1]).fold(0.0, f64::max);
    assert!(
        (far - 25.0 - 30.0 * 100.0 / (PI * 80.0)).abs() < 2e-3,
        "{far}"
    );
    assert!(em.burns().is_empty() && em.trace[n..].iter().all(|b| b.to[1] == 0.0));
    drop(em);
    // bez osi A: czytelny błąd zamiast ruchu
    let e = emu(EmuConfig::default());
    let mut d = connect(&e);
    assert!(!d.capabilities().axes.contains(&"a".to_string()));
    for r in [
        d.jog(Axis::A, 1.0, 5.0),
        d.zero_a(),
        d.move_a(None, 1.0, None),
    ] {
        assert!(matches!(r, Err(DriverError::Unsupported(_))), "{r:?}");
    }
}

#[test]
fn req_11_007_sections_finish_one_by_one() {
    let mut d = rotary_doc(RotaryAxis::Y);
    d.add(1, rect(15.0, 12.0, 20.0, 60.0)).unwrap();
    d.rotary.section = 8.0;
    let t = burn(&d, EmuConfig::default());
    let s = on_cylinder(&t, RotaryAxis::Y, 100.0, 80.0, 80.0);
    // cały projekt wypalony
    near(bbox(ends(&s)), [10.0, 10.0, 40.0, 72.0], 2e-3);
    let len: f64 = s
        .iter()
        .map(|[a, b]| Point::new(a.0, a.1).distance(Point::new(b.0, b.1)))
        .sum();
    assert!((len - 100.0 - 160.0).abs() < 0.05, "{len}");
    // środki odcinków: numer sekcji nigdy się nie cofa, a w sekcji są obie warstwy
    let n: Vec<i64> = s
        .iter()
        .map(|[a, b]| (((a.1 + b.1) / 2.0 - 10.0) / 8.0 + 1e-4).floor() as i64)
        .collect();
    assert!(n.windows(2).all(|w| w[0] <= w[1]), "{n:?}");
    assert_eq!(n.last(), Some(&7));
    let j = job(&d);
    let first: Vec<u8> = j.ops.iter().take(3).map(|o| o.layer).collect();
    assert!(first.starts_with(&[0, 1, 0]), "{first:?}");
}

#[test]
fn req_11_008_rotation_only_on_travel() {
    // oś A: w sekcji rusza się głowica, przedmiot stoi
    let mut d = rotary_doc(RotaryAxis::A);
    d.start.from = StartFrom::UserOrigin;
    d.start.origin = JobOrigin::BottomLeft;
    d.rotary.travel_only = true;
    d.rotary.section = 6.0;
    let t = burn(&d, four());
    for b in t.iter().filter(|b| b.on) {
        assert_eq!(b.a[0], b.a[1], "obrót przy włączonej wiązce: {b:?}");
        assert!(b.to[1].abs() <= 3.01, "wychylenie głowicy {b:?}");
    }
    let s = on_cylinder(&t, RotaryAxis::A, 100.0, 80.0, 80.0);
    near(bbox(ends(&s)), [0.0, 0.0, 30.0, 20.0], 3e-3);
    // po zadaniu przedmiot wraca do początku
    assert_eq!(t.last().unwrap().a[1], 0.0);
    // start od współrzędnych stołu nie mówi, gdzie jest oś przedmiotu
    d.start.from = StartFrom::Absolute;
    assert!(invalid(&d).contains("zera użytkownika"));
    // oś Y: kontur wymagałby obracania podczas cięcia, linie wzdłuż X nie
    let mut d = rotary_doc(RotaryAxis::Y);
    d.rotary.travel_only = true;
    assert!(job(&d)
        .warnings
        .iter()
        .any(|w| w.code == "rotary_turns_while_cutting"));
    assert!(invalid(&d).contains("wzdłuż X"));
    d.layer_mut(0).unwrap().mode = LayerMode::Fill;
    d.layer_mut(0).unwrap().params.scan_angle = 0.0;
    let t = burn(&d, EmuConfig::default());
    assert!(t.iter().any(|b| b.on));
    assert!(t.iter().filter(|b| b.on).all(|b| b.from[1] == b.to[1]));
}

#[test]
fn req_11_021_taper_keeps_lengths_on_the_cone() {
    let mut d = rotary_doc(RotaryAxis::Y);
    d.objects.clear();
    d.add(0, rect(0.0, 0.0, 100.0, 40.0)).unwrap();
    d.rotary.taper = Some(Taper {
        x: [0.0, 100.0],
        diameter: [80.0, 40.0],
    });
    let t = burn(&d, EmuConfig::default());
    // kąt obrotu od środka projektu; łuk = kąt · promień w danym miejscu
    let arc = |p: [f64; 3]| {
        let angle = p[1] / 100.0 * 2.0 * PI - 20.0 / 40.0;
        angle * (80.0 - 0.4 * p[0]) / 2.0
    };
    let long: Vec<&Block> = t.iter().filter(|b| b.on && b.from[0] != b.to[0]).collect();
    assert!(
        long.len() > 150,
        "krawędź stożka z odcinków: {}",
        long.len()
    );
    for b in long {
        // brzeg projektu: 20 mm od środka na każdej średnicy
        assert!((arc(b.to).abs() - 20.0).abs() < 0.01, "{} {b:?}", arc(b.to));
    }
    // bez stożka na węższym końcu wyszłoby 10 mm
    d.rotary.taper = None;
    let t = burn(&d, EmuConfig::default());
    let end = t.iter().find(|b| b.on && b.to[0] == 100.0).unwrap();
    assert!((arc(end.to).abs() - 10.0).abs() < 0.01);
}

#[test]
fn req_11_011_diameter_variables_in_custom_gcode() {
    let mut d = rotary_doc(RotaryAxis::Y);
    d.gcode.header = "; srednica {diameter} obwod {circumference} obrot {mm_per_rev}".into();
    let f = file(&d);
    assert!(
        f.text().contains("; srednica 80 obwod 251.327 obrot 100"),
        "{}",
        f.text()
    );
    assert!(!f.warnings.iter().any(|w| w.code == "unknown_placeholder"));
    // bez obrotnicy nie ma czego wstawić
    d.rotary.enabled = false;
    let f = file(&d);
    assert!(f.warnings.iter().any(|w| w.code == "unknown_placeholder"));
}

#[test]
fn req_11_018_feeder_burns_long_design_in_sections() {
    let mut d = Document::new("podajnik");
    d.workspace.height = 200.0;
    d.add(0, rect(10.0, 0.0, 30.0, 500.0)).unwrap();
    d.feeder.enabled = true;
    d.feeder.section = 180.0;
    d.feeder.axis_per_mm = 2.0;
    // oś A: głowica pracuje na stole, materiał rusza się tylko między sekcjami
    d.feeder.axis = FeederAxis::A;
    let t = burn(&d, four());
    let on: Vec<&Block> = t.iter().filter(|b| b.on).collect();
    assert!(on.iter().all(|b| b.a[0] == b.a[1]));
    assert!(on.iter().all(|b| b.to[1] > -1e-6 && b.to[1] < 180.001));
    near(
        bbox(
            on.iter().flat_map(|b| {
                [(b.from, b.a[0]), (b.to, b.a[1])].map(|(p, a)| (p[0], p[1] + a / 2.0))
            }),
        ),
        [10.0, 0.0, 40.0, 500.0],
        2e-3,
    );
    // bez silnika: zatrzymanie z prośbą o przesunięcie materiału
    d.feeder.axis = FeederAxis::Manual;
    let f = file(&d);
    assert_eq!(
        f.text().matches("180.0 mm").count(),
        2,
        "dwa przesunięcia: {}",
        f.text()
    );
    let e = emu(EmuConfig::default());
    let mut dr = connect(&e);
    dr.send_job(&f, JobOptions::default()).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(dr.status().state, RunState::Hold, "czeka na operatora");
    dr.stop();
    // oś Y zamiast silnika stołu: ruch ciągły w skali podajnika
    d.feeder.axis = FeederAxis::Y;
    let t = burn(&d, EmuConfig::default());
    let top = t
        .iter()
        .filter(|b| b.on)
        .map(|b| b.to[1])
        .fold(0.0, f64::max);
    assert!((top - 1000.0).abs() < 1e-3, "{top}");
    // razem z obrotnicą się nie da
    d.rotary.enabled = true;
    assert!(invalid(&d).contains("nie działają razem"));
}

#[test]
fn req_11_024_two_named_sources() {
    let mut d = rect_doc();
    d.gcode.laser2.enabled = true;
    d.gcode.laser2.offset = [12.0, 4.0];
    d.gcode.laser2.name1 = "Dioda 20 W".into();
    d.gcode.laser2.name2 = "IR 2 W".into();
    let l = d.layer_mut(0).unwrap();
    l.params.power2_max = Some(80.0);
    l.params.power2_min = Some(0.0);
    let f = file(&d);
    assert!(f.text().contains("(Dioda 20 W)") || f.text().contains("Dioda 20 W"));
    assert!(f.text().contains("IR 2 W"), "{}", f.text());
    // plamka drugiego źródła trafia w ten sam prostokąt
    let e = emu(EmuConfig::default());
    let mut dr = connect(&e);
    assert_eq!(run_job(&mut dr, &f).status, JobStatus::Done);
    let em = e.lock().unwrap();
    for (tool, off) in [(0, [0.0, 0.0]), (1, [12.0, 4.0])] {
        near(
            bbox(
                em.burns()
                    .iter()
                    .filter(|b| b.tool == tool)
                    .flat_map(|b| [b.from, b.to])
                    .map(|p| (p[0] + off[0], p[1] + off[1])),
            ),
            [10.0, 10.0, 40.0, 30.0],
            1e-3,
        );
    }
    d.gcode.laser2.name2 = "a\nb".into();
    assert!(d.gcode.validate().is_err());
}

fn mesh() -> HeightMap {
    // powierzchnia: Z = −5 + 0,02·x − 0,01·y
    let mut m = HeightMap {
        area: [0.0, 0.0, 100.0, 60.0],
        cols: 6,
        rows: 4,
        z: Vec::new(),
        reference: [0.0, 0.0],
        focus: 0.0,
    };
    for r in 0..4 {
        for c in 0..6 {
            let [x, y] = m.point(c, r);
            m.z.push(-5.0 + 0.02 * x - 0.01 * y);
        }
    }
    m
}

#[test]
fn req_11_031_height_map_corrects_z_along_moves() {
    let d = rect_doc();
    let mut ctx = Context::from_document(&d);
    ctx.height = Some(mesh());
    let f = compile("grbl", &job(&d), &ctx).unwrap();
    let e = emu(EmuConfig::default());
    let mut dr = connect(&e);
    assert_eq!(run_job(&mut dr, &f).status, JobStatus::Done);
    let em = e.lock().unwrap();
    let on = em.burns();
    assert!(on.len() >= 20, "ruchy podzielone: {}", on.len());
    for b in &on {
        for p in [b.from, b.to] {
            let want = 0.02 * p[0] - 0.01 * p[1];
            assert!((p[2] - want).abs() < 1.5e-3, "{p:?} zamiast {want}");
        }
    }
    near(
        bbox(on.iter().map(|b| (b.to[0], b.to[1]))),
        [10.0, 10.0, 40.0, 30.0],
        1e-3,
    );
    drop(em);
    // projekt wychodzi poza mapę: ostrzeżenie
    let mut small = mesh();
    small.area = [0.0, 0.0, 20.0, 20.0];
    ctx.height = Some(small);
    let f = compile("grbl", &job(&d), &ctx).unwrap();
    assert!(f.warnings.iter().any(|w| w.code == "height_outside"));
    // bez znanego położenia, z obrotnicą i na K40 mapa nie ma sensu
    ctx.height = Some(mesh());
    let j = job(&d);
    let mut c = ctx.clone();
    c.start.from = StartFrom::Current;
    assert!(compile("grbl", &j, &c).is_err());
    let mut c = ctx.clone();
    c.rotary.enabled = true;
    assert!(compile("grbl", &j, &c).is_err());
    assert!(compile("lihuiyu", &j, &ctx).is_err());
    let mut bad = mesh();
    bad.z.pop();
    ctx.height = Some(bad);
    assert!(compile("grbl", &j, &ctx).is_err());
}

#[test]
fn req_11_031_probe_follows_tilted_surface() {
    let mut cfg = EmuConfig::default();
    cfg.probe_z = Some(-5.0);
    cfg.probe_tilt = [0.02, -0.01];
    let e = emu(cfg);
    let mut d = connect(&e);
    for (x, y) in [(0.0, 0.0), (50.0, 20.0), (100.0, 60.0)] {
        d.move_to(None, None, Some(0.0), None).unwrap();
        d.move_to(Some(x), Some(y), None, None).unwrap();
        d.wait_idle(Duration::from_secs(5));
        let z = d.probe_z(20.0, 5.0).unwrap();
        assert!((z - (-5.0 + 0.02 * x - 0.01 * y)).abs() < 1e-3, "{z}");
    }
}

#[test]
fn req_11_001_002_k40_board_turns_y() {
    use bc_drivers::lihuiyu::egv::Steps;
    use bc_drivers::lihuiyu::emu::LihuiyuEmulator;
    use bc_drivers::lihuiyu::BED;
    use bc_drivers::lihuiyu::{K40Settings, LihuiyuDriver, LihuiyuOptions};
    let mut d = rotary_doc(RotaryAxis::Y);
    d.workspace.width = BED[0];
    d.workspace.height = BED[1];
    d.objects.clear();
    // przy krawędzi bazowania, żeby zmieścić obrót
    d.add(0, rect(10.0, BED[1] - 60.0, 30.0, 40.0)).unwrap();
    let f = {
        let mut c = Context::from_document(&d);
        c.bed = BED;
        compile("lihuiyu", &job(&d), &c).unwrap()
    };
    let e = LihuiyuEmulator::shared(Default::default());
    let mut dr = LihuiyuDriver::connect(
        "k40",
        Box::new(bc_drivers::ch341::Shared(e.clone())),
        LihuiyuOptions {
            settings: K40Settings::default(),
            bed: BED,
        },
    )
    .unwrap();
    dr.send_job(&f, JobOptions::default()).unwrap();
    assert_eq!(dr.wait_job(Duration::from_secs(30)).status, JobStatus::Done);
    let st = Steps::new(&K40Settings::default(), BED[1]);
    let g = e.lock().unwrap();
    let b = bbox(g.trace.iter().filter(|m| m.on).flat_map(|m| {
        [m.from, m.to].map(|p| {
            let q = st.mm((p.0 as f64, p.1 as f64));
            (q.x, q.y)
        })
    }));
    let k = 100.0 / (PI * 80.0);
    near(b, [10.0, BED[1] - 60.0 * k, 40.0, BED[1] - 20.0 * k], 0.06);
    // osi A płyta nie ma
    d.rotary.axis = RotaryAxis::A;
    let mut c = Context::from_document(&d);
    c.bed = BED;
    assert!(compile("lihuiyu", &job(&d), &c).is_err());
}
