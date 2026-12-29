//! Obrotnica, podajnik, środek przedmiotu i mapa wysokości (M5.3, ADR 0024).

use bc_doc::{Document, FeederAxis, FeederSettings, RotarySettings, StartFrom};
use bc_drivers::axes::Surface;
use bc_drivers::driver::{Axis, MachineState, RunState};
use bc_drivers::height::{HeightMap, MAX_POINTS};
use bc_drivers::machines::RotaryPreset;
use bc_geom::Point;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::edit::{add, invalid};
use crate::machine::{profile_of, reg, with};
use crate::plan::{merge, run_plan, with_inline, PlanJobParams};
use crate::{ok, parse, schema_of, CmdError, CommandSpec, Registry, SafetyTier, Session};

#[derive(Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
struct NoParams {}

// ---------- współrzędne: maszyna ↔ powierzchnia ----------

/// Przelicznik osi dla ustawień dokumentu i wybranego urządzenia.
pub(crate) fn surface(s: &Session) -> Option<Surface> {
    let board = profile_of(s, &None)
        .ok()
        .filter(|p| p.is_k40())
        .map_or(0.0, |p| p.workspace[1]);
    Surface::of(&s.doc.rotary, &s.doc.feeder, board)
}

/// Punkt projektu, który wypada w zerze roboczym maszyny.
pub(crate) fn anchor(doc: &Document, job: &bc_plan::Job) -> Point {
    let mut a = bc_drivers::gcode::job_anchor(job, &doc.start);
    // sekcje podajnika liczą się od początku projektu, nie od wybranego narożnika
    if doc.feeder.enabled
        && doc.feeder.axis != FeederAxis::Y
        && doc.start.from != StartFrom::Absolute
    {
        if let Some([_, y0, ..]) = job.stats().bbox {
            a.y = y0;
        }
    }
    a
}

/// Pozycja robocza maszyny → miejsce na powierzchni, mm.
pub(crate) fn on_surface(s: &Session, st: &MachineState) -> [f64; 2] {
    let [x, y, _] = st.wpos;
    let Some(m) = surface(s) else { return [x, y] };
    if m.letter != 'A' {
        return [x, m.to_surface(y)];
    }
    let turned = st.a.unwrap_or(0.0) / m.k;
    let lean = if s.doc.feeder.enabled {
        y
    } else if s.doc.rotary.indexed() {
        let r = s.doc.rotary.object_diameter / 2.0;
        r * (y / r).clamp(-1.0, 1.0).asin()
    } else {
        0.0
    };
    [x, turned + lean]
}

/// Przejazd nad miejsce na powierzchni.
pub(crate) fn go_to_surface(
    s: &Session,
    device: &Option<String>,
    [x, y]: [f64; 2],
) -> Result<(), CmdError> {
    let m = surface(s);
    let h = s.doc.feeder.section;
    let feeder = s.doc.feeder.enabled;
    with(s, device, |d| match m {
        None => d.move_to(Some(x), Some(y), None, None),
        Some(m) if m.letter != 'A' => d.move_to(Some(x), Some(m.to_axis(y)), None, None),
        Some(m) if feeder => {
            let from = (y / h + 1e-9).floor() * h;
            d.move_a(None, from * m.k, None)?;
            d.move_to(Some(x), Some(y - from), None, None)
        }
        Some(m) => d.move_a(Some(x), y * m.k, None),
    })
}

/// Zmiana zera albo bazowanie unieważnia zmierzone wysokości.
pub(crate) fn forget_heights(s: &mut Session) {
    s.height = Default::default();
}

// ---------- ustawienia ----------

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SettingsCmd {
    /// Zmieniane pola; pozostałe bez zmian. Bez tego parametru polecenie tylko odczytuje.
    #[serde(default)]
    settings: Option<Value>,
}

fn changed<T: Serialize + serde::de::DeserializeOwned>(
    old: &T,
    patch: &Option<Value>,
) -> Result<T, CmdError> {
    let mut v = serde_json::to_value(old).map_err(|e| CmdError::new("failed", e.to_string()))?;
    if let Some(p) = patch {
        if !p.is_object() {
            return Err(invalid("settings: obiekt"));
        }
        merge(&mut v, p);
    }
    serde_json::from_value(v).map_err(|e| invalid(format!("settings: {e}")))
}

#[derive(Serialize, JsonSchema)]
struct RotaryResult {
    settings: RotarySettings,
    /// Obwód przedmiotu, mm.
    circumference: f64,
    /// Ruch osi na milimetr powierzchni i na stopień obrotu przedmiotu.
    axis_per_mm: f64,
    axis_per_degree: f64,
}

fn rotary_result(r: &RotarySettings) -> RotaryResult {
    RotaryResult {
        settings: r.clone(),
        circumference: r.circumference(),
        axis_per_mm: r.axis_per_mm(),
        axis_per_degree: r.axis_per_mm() * r.circumference() / 360.0,
    }
}

fn set_rotary(s: &mut Session, r: RotarySettings) -> Result<Value, CmdError> {
    r.validate()
        .map_err(|e| invalid(format!("settings: {e}")))?;
    if r.enabled {
        s.doc.feeder.enabled = false;
    }
    s.doc.rotary = r;
    ok(rotary_result(&s.doc.rotary))
}

fn rotary_settings(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: SettingsCmd = parse(p)?;
    let r = changed(&s.doc.rotary, &p.settings)?;
    set_rotary(s, r)
}

fn feeder_settings(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: SettingsCmd = parse(p)?;
    let f: FeederSettings = changed(&s.doc.feeder, &p.settings)?;
    f.validate()
        .map_err(|e| invalid(format!("settings: {e}")))?;
    if f.enabled {
        s.doc.rotary.enabled = false;
    }
    s.doc.feeder = f;
    ok(json!({ "settings": s.doc.feeder }))
}

// ---------- zapisane konfiguracje ----------

#[derive(Serialize, JsonSchema)]
struct Presets {
    presets: Vec<RotaryPreset>,
}

fn rotary_presets(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let NoParams {} = parse(p)?;
    let presets = s.machines.lock().expect("urządzenia").rotaries().to_vec();
    ok(Presets { presets })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct NameParams {
    /// Nazwa konfiguracji, np. „Kubek 330 ml”.
    name: String,
}

fn preset_save(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: NameParams = parse(p)?;
    let preset = RotaryPreset {
        name: p.name.trim().into(),
        settings: s.doc.rotary.clone(),
    };
    s.machines
        .lock()
        .expect("urządzenia")
        .save_rotary(preset.clone())
        .map_err(invalid)?;
    ok(preset)
}

fn preset_apply(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: NameParams = parse(p)?;
    let found = {
        let m = s.machines.lock().expect("urządzenia");
        m.rotaries().iter().find(|r| r.name == p.name).cloned()
    }
    .ok_or_else(|| CmdError::new("not_found", format!("nieznana konfiguracja „{}”", p.name)))?;
    set_rotary(
        s,
        RotarySettings {
            enabled: true,
            ..found.settings
        },
    )
}

fn preset_delete(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: NameParams = parse(p)?;
    let removed = s
        .machines
        .lock()
        .expect("urządzenia")
        .delete_rotary(&p.name)
        .map_err(invalid)?;
    ok(json!({ "removed": removed }))
}

// ---------- jog ----------

fn d_speed() -> f64 {
    20.0
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct JogParams {
    /// Obrót przedmiotu, stopnie (tylko obrotnica).
    #[serde(default)]
    degrees: Option<f64>,
    /// Droga po powierzchni, mm (obrotnica albo podajnik).
    #[serde(default)]
    distance: Option<f64>,
    /// Prędkość na powierzchni, mm/s.
    #[serde(default = "d_speed")]
    speed: f64,
    #[serde(default)]
    device: Option<String>,
}

fn rotary_jog(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: JogParams = parse(p)?;
    let m = surface(s).ok_or_else(|| {
        CmdError::new(
            "invalid_state",
            "włącz obrotnicę albo podajnik z silnikiem (rotary.settings, feeder.settings)",
        )
    })?;
    let mm = match (p.degrees, p.distance) {
        (Some(d), None) if s.doc.rotary.enabled => d / 360.0 * s.doc.rotary.circumference(),
        (Some(_), None) => return Err(invalid("degrees: tylko dla obrotnicy")),
        (None, Some(d)) => d,
        _ => return Err(invalid("podaj degrees albo distance")),
    };
    if !(mm.is_finite() && p.speed.is_finite() && p.speed > 0.0) {
        return Err(invalid("liczby skończone, speed > 0"));
    }
    let axis = if m.letter == 'A' { Axis::A } else { Axis::Y };
    with(s, &p.device, |d| d.jog(axis, mm * m.k, p.speed * m.k.abs()))?;
    ok(json!({ "axis": axis, "moved": mm * m.k, "surface": mm }))
}

// ---------- środek przedmiotu ----------

#[derive(Deserialize, JsonSchema, Default, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum CenterAction {
    /// Tylko obliczenie.
    #[default]
    None,
    /// Przejazd nad środek.
    Move,
    /// Przejazd nad środek i ustawienie tam zera użytkownika.
    Origin,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CenterParams {
    /// Punkty krawędzi we współrzędnych roboczych maszyny, mm: dwa przeciwległe albo co najmniej
    /// trzy na okręgu.
    points: Vec<[f64; 2]>,
    #[serde(default)]
    action: CenterAction,
    #[serde(default)]
    device: Option<String>,
}

#[derive(Serialize, JsonSchema)]
struct CenterResult {
    center: [f64; 2],
    /// Średnica okręgu; przy dwóch punktach ich odległość.
    diameter: f64,
    /// Największa odległość punktu od okręgu, mm.
    error: f64,
}

/// Okrąg najlepiej dopasowany do punktów (metoda algebraiczna, najmniejsze kwadraty).
fn circle(points: &[[f64; 2]]) -> Option<([f64; 2], f64)> {
    let n = points.len() as f64;
    let (mx, my) = points
        .iter()
        .fold((0.0, 0.0), |a, p| (a.0 + p[0] / n, a.1 + p[1] / n));
    let [mut uu, mut vv, mut uv, mut a, mut b] = [0.0; 5];
    for p in points {
        let (u, v) = (p[0] - mx, p[1] - my);
        let q = u * u + v * v;
        uu += u * u;
        vv += v * v;
        uv += u * v;
        a += u * q / 2.0;
        b += v * q / 2.0;
    }
    let det = uu * vv - uv * uv;
    // punkty prawie na prostej nie wyznaczają okręgu
    if det < 1e-4 * (uu + vv) * (uu + vv) || uu + vv < 1e-6 {
        return None;
    }
    let (cu, cv) = ((a * vv - b * uv) / det, (b * uu - a * uv) / det);
    Some((
        [mx + cu, my + cv],
        2.0 * (cu * cu + cv * cv + (uu + vv) / n).sqrt(),
    ))
}

fn device_center(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: CenterParams = parse(p)?;
    if !p.points.iter().flatten().all(|v| v.is_finite()) || p.points.len() > 1000 {
        return Err(invalid("points: liczby skończone, najwyżej 1000 punktów"));
    }
    let (center, diameter) = match p.points[..] {
        [a, b] => (
            [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0],
            (a[0] - b[0]).hypot(a[1] - b[1]),
        ),
        _ if p.points.len() >= 3 => circle(&p.points).ok_or_else(|| {
            invalid("points: punkty leżą prawie na jednej prostej — wybierz je dalej od siebie")
        })?,
        _ => return Err(invalid("points: co najmniej dwa punkty")),
    };
    let error = p
        .points
        .iter()
        .map(|q| ((q[0] - center[0]).hypot(q[1] - center[1]) - diameter / 2.0).abs())
        .fold(0.0, f64::max);
    if p.action != CenterAction::None {
        with(s, &p.device, |d| {
            d.move_to(Some(center[0]), Some(center[1]), None, None)?;
            if p.action == CenterAction::Origin {
                d.set_origin(true, true, false)?;
            }
            Ok(())
        })?;
        if p.action == CenterAction::Origin {
            forget_heights(s);
        }
    }
    ok(CenterResult {
        center,
        diameter,
        error,
    })
}

// ---------- mapa wysokości ----------

/// Sondowanie siatki w toku.
#[derive(Debug, Clone)]
pub struct Probing {
    map: HeightMap,
    device: String,
    depth: f64,
    feed: f64,
    clearance: f64,
    offset: [f64; 2],
}

/// Mapa wysokości powierzchni w bieżącej zakładce.
#[derive(Debug, Clone, Default)]
pub struct Heights {
    pub map: Option<HeightMap>,
    probing: Option<Probing>,
}

#[derive(Serialize, JsonSchema)]
struct HeightStatus {
    /// Mapa używana przez zadania.
    map: Option<HeightMap>,
    /// Najniższy i najwyższy punkt względem miejsca, w którym ustawiono ostrość, mm.
    range: Option<[f64; 2]>,
    /// Trwające sondowanie: zmierzone i wszystkie punkty.
    probing: Option<[usize; 2]>,
}

fn height_result(s: &Session) -> Result<Value, CmdError> {
    let h = &s.height;
    ok(HeightStatus {
        range: h.map.as_ref().map(|m| {
            let z0 = m.height(m.reference[0], m.reference[1]);
            m.z.iter().fold([f64::MAX, f64::MIN], |a, z| {
                [a[0].min(z - z0), a[1].max(z - z0)]
            })
        }),
        map: h.map.clone(),
        probing: h
            .probing
            .as_ref()
            .map(|p| [p.map.z.len(), p.map.cols * p.map.rows]),
    })
}

fn height_status(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let NoParams {} = parse(p)?;
    height_result(s)
}

fn height_clear(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let NoParams {} = parse(p)?;
    forget_heights(s);
    height_result(s)
}

fn height_set(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let m: HeightMap = parse(p)?;
    m.validate().map_err(invalid)?;
    s.height = Heights {
        map: Some(m),
        probing: None,
    };
    height_result(s)
}

fn d_grid() -> usize {
    3
}
fn d_depth() -> f64 {
    10.0
}
fn d_feed() -> f64 {
    2.0
}
fn d_clearance() -> f64 {
    2.0
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ProbeParams {
    /// Obszar [x0, y0, x1, y1] we współrzędnych roboczych maszyny, mm; brak = ramka zadania.
    #[serde(default)]
    area: Option<[f64; 4]>,
    #[serde(default = "d_grid")]
    cols: usize,
    #[serde(default = "d_grid")]
    rows: usize,
    /// Największy ruch w dół od wysokości przejazdów, mm.
    #[serde(default = "d_depth")]
    depth: f64,
    /// Prędkość sondowania, mm/s.
    #[serde(default = "d_feed")]
    feed: f64,
    /// O ile wyżej niż bieżące Z głowica przejeżdża między punktami, mm.
    #[serde(default = "d_clearance")]
    clearance: f64,
    /// Położenie końcówki sondy względem lasera, mm.
    #[serde(default)]
    offset: [f64; 2],
}

fn idle(s: &Session) -> Result<MachineState, CmdError> {
    // stan przychodzi co 200 ms: dopiero dwa zgodne odczyty znaczą, że głowica stoi
    let before = with(s, &None, |d| Ok(d.status()))?;
    std::thread::sleep(std::time::Duration::from_millis(450));
    let st = with(s, &None, |d| Ok(d.status()))?;
    if st.state != RunState::Idle || st.mpos != before.mpos {
        return Err(CmdError::new(
            "invalid_state",
            "głowica musi stać w miejscu — poczekaj na koniec ruchu",
        ));
    }
    Ok(st)
}

fn height_probe(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: ProbeParams = parse(p)?;
    for (n, v, lo, hi) in [
        ("depth", p.depth, 0.5, 200.0),
        ("feed", p.feed, 0.1, 50.0),
        ("clearance", p.clearance, 0.0, 200.0),
        (
            "offset",
            p.offset[0].abs().max(p.offset[1].abs()),
            0.0,
            500.0,
        ),
    ] {
        if !(lo..=hi).contains(&v) {
            return Err(invalid(format!("{n}: {lo}–{hi}")));
        }
    }
    if s.doc.rotary.enabled || s.doc.feeder.enabled {
        return Err(CmdError::new(
            "invalid_state",
            "mapa wysokości nie działa z obrotnicą ani podajnikiem",
        ));
    }
    if s.doc.start.from == StartFrom::Current {
        return Err(CmdError::new(
            "invalid_state",
            "wybierz start od zera użytkownika albo współrzędnych bezwzględnych",
        ));
    }
    if !with(s, &None, |d| Ok(d.capabilities().z))? {
        return Err(CmdError::new("unsupported", "to urządzenie nie ma osi Z"));
    }
    let area = match p.area {
        Some(a) => a,
        None => {
            let job = run_plan(s, &PlanJobParams::default())?;
            let a = anchor(&s.doc, &job);
            let [x0, y0, x1, y1] = job
                .stats()
                .bbox
                .ok_or_else(|| invalid("area: brak — projekt jest pusty"))?;
            [x0 - a.x, y0 - a.y, x1 - a.x, y1 - a.y]
        }
    };
    let st = idle(s)?;
    let map = HeightMap {
        area,
        cols: p.cols,
        rows: p.rows,
        z: Vec::new(),
        reference: [st.wpos[0], st.wpos[1]],
        focus: st.wpos[2],
    };
    if p.cols.saturating_mul(p.rows) > MAX_POINTS {
        return Err(invalid(format!("cols, rows: razem do {MAX_POINTS}")));
    }
    HeightMap {
        z: vec![0.0; p.cols * p.rows],
        ..map.clone()
    }
    .validate()
    .map_err(invalid)?;
    s.height = Heights {
        map: None,
        probing: Some(Probing {
            map,
            device: s.device.clone().unwrap_or_default(),
            depth: p.depth,
            feed: p.feed,
            clearance: p.clearance,
            offset: p.offset,
        }),
    };
    height_result(s)
}

/// Jeden punkt siatki: między punktami można zatrzymać maszynę.
fn height_step(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let NoParams {} = parse(p)?;
    let mut k = s
        .height
        .probing
        .take()
        .ok_or_else(|| CmdError::new("invalid_state", "zacznij sondowanie: height.probe"))?;
    if s.device.as_deref() != Some(k.device.as_str()) {
        return Err(CmdError::new(
            "invalid_state",
            "sondowanie zaczęto na innym urządzeniu",
        ));
    }
    let n = k.map.z.len();
    let row = n / k.map.cols;
    // co drugi wiersz wstecz: krótsze przejazdy
    let along = n % k.map.cols;
    let col = if row.is_multiple_of(2) {
        along
    } else {
        k.map.cols - 1 - along
    };
    let [x, y] = k.map.point(col, row);
    let up = k.map.focus + k.clearance;
    // błąd (brak zetknięcia, alarm) kończy sondowanie: stan został już zabrany z sesji
    let z = with(s, &Some(k.device.clone()), |d| {
        d.move_to(None, None, Some(up), None)?;
        d.move_to(Some(x - k.offset[0]), Some(y - k.offset[1]), None, None)?;
        let z = d.probe_z(k.depth, k.feed)?;
        d.move_to(None, None, Some(up), None)?;
        Ok(z)
    })?;
    k.map.z.push(z);
    if k.map.z.len() < k.map.cols * k.map.rows {
        s.height.probing = Some(k);
        return height_result(s);
    }
    for r in (1..k.map.rows).step_by(2) {
        k.map.z[r * k.map.cols..(r + 1) * k.map.cols].reverse();
    }
    let [rx, ry] = k.map.reference;
    let focus = k.map.focus;
    with(s, &Some(k.device.clone()), |d| {
        d.move_to(Some(rx), Some(ry), None, None)?;
        d.move_to(None, None, Some(focus), None)
    })?;
    k.map.validate().map_err(invalid)?;
    s.height.map = Some(k.map);
    height_result(s)
}

// ---------- ramka powtarzana ----------

/// Program ramki: ruchy bez wiązki w osiach maszyny. Idzie jak zadanie, więc działają na nim
/// pauza i stop.
pub(crate) fn frame_program(
    s: &Session,
    device: &str,
    paths: &[Vec<[f64; 2]>],
    letter: char,
    speed: f64,
    pointer: Option<(&str, &str)>,
) -> Result<bc_drivers::MachineFile, CmdError> {
    use bc_plan::{Move, Op, OpKind, OpSettings};
    let mut moves = Vec::new();
    for path in paths {
        let pt = |p: &[f64; 2]| Point::new(p[0], p[1]);
        let Some(first) = path.first() else { continue };
        moves.push(Move::Travel {
            to: pt(first),
            lift: false,
        });
        moves.extend(path[1..].iter().chain([first]).map(|p| Move::Cut {
            to: pt(p),
            power: 0.0,
            speed,
        }));
    }
    let job = bc_plan::Job {
        ops: vec![Op {
            layer: 0,
            label: "ramka".into(),
            sublayer: 0,
            pass: 0,
            kind: OpKind::Vector,
            mode: bc_doc::LayerMode::Line,
            show: true,
            settings: OpSettings {
                speed,
                power_max: 0.0,
                power_min: 0.0,
                power2_max: None,
                power2_min: None,
                dynamic_power: true,
                pwm_hz: None,
                pulse_ns: None,
                air_assist: false,
            },
            pause: None,
            delay_s: 0.0,
            z: 0.0,
            stage: None,
            objects: Vec::new(),
            moves,
        }],
        ..bc_plan::Job::empty(Point::ORIGIN)
    };
    let mut ctx = crate::machine::context_of(s);
    ctx.name = "ramka".into();
    ctx.start = Default::default();
    ctx.layer_macros.clear();
    ctx.height = None;
    ctx.feeder = Default::default();
    ctx.settings = bc_doc::GcodeSettings {
        return_to_start: false,
        job_pre: pointer.map_or(String::new(), |p| p.0.into()),
        job_post: pointer.map_or(String::new(), |p| p.1.into()),
        ..Default::default()
    };
    // punkty są już w jednostkach osi: oś A bez przeliczania
    ctx.rotary = RotarySettings {
        enabled: letter == 'A',
        axis: bc_doc::RotaryAxis::A,
        kind: bc_doc::RotaryKind::Chuck,
        object_diameter: 100.0 / std::f64::consts::PI,
        mm_per_rev: 100.0,
        ..Default::default()
    };
    with(s, &Some(device.into()), |d| d.compile(&job, &ctx))
}

// ---------- rejestracja ----------

pub(crate) fn register_all(r: &mut Registry) {
    use SafetyTier::*;
    let settings = |r: &mut Registry,
                    id: &'static str,
                    title: &'static str,
                    description: &'static str,
                    inner: Value,
                    requirements: &'static [&'static str],
                    handler: crate::Handler| {
        r.register(
            CommandSpec {
                executor: crate::Executor::Document,
                id,
                title,
                description,
                params_schema: with_inline(schema_of::<SettingsCmd>(), "settings", inner),
                result_schema: json!({"type": "object"}),
                undoable: true,
                requires_device: false,
                safety_tier: Design,
                shortcut: None,
                requirements,
            },
            handler,
        );
    };
    settings(r, "rotary.settings", "Obrotnica", "Odczytuje i zmienia (częściowo) obrotnicę projektu: enabled, kind (roller = wałki, chuck = uchwyt), axis (y = zamiast silnika Y, a = osobna oś), mm_per_rev (ruch osi na obrót wałka albo uchwytu), object_diameter, roller_diameter, invert, section (wysokość sekcji, 0 = bez), travel_only (obrót tylko bez wiązki), taper {x: [x0, x1], diameter: [d0, d1]} dla stożka albo null. Projekt jest rozwinięciem powierzchni w mm: X wzdłuż osi przedmiotu, Y po obwodzie. Zwraca też obwód i przeliczniki.", schema_of::<RotarySettings>(), &["REQ-11-001", "REQ-11-002", "REQ-11-003", "REQ-11-004", "REQ-11-005", "REQ-11-007", "REQ-11-008", "REQ-11-021", "REQ-13-091"], rotary_settings);
    settings(r, "feeder.settings", "Podajnik", "Odczytuje i zmienia (częściowo) podajnik materiału dla projektów dłuższych niż stół: enabled, axis (manual = pauza z prośbą o przesunięcie, a = oś A, y = zamiast silnika Y), section (długość sekcji wzdłuż Y, mm), axis_per_mm (ruch osi na mm materiału). Włączenie wyłącza obrotnicę.", schema_of::<FeederSettings>(), &["REQ-11-018"], feeder_settings);
    add::<NoParams, Presets>(
        r,
        "rotary.presets",
        "Konfiguracje obrotnicy",
        "Lista zapisanych konfiguracji obrotnicy dla produktów.",
        Read,
        false,
        &["REQ-11-006"],
        rotary_presets,
    );
    add::<NameParams, RotaryPreset>(r, "rotary.preset_save", "Zapisz konfigurację obrotnicy", "Zapisuje bieżące ustawienia obrotnicy pod nazwą produktu (rotary.json w katalogu preferencji); ta sama nazwa zastępuje.", Design, false, &["REQ-11-006"], preset_save);
    add::<NameParams, RotaryResult>(
        r,
        "rotary.preset_apply",
        "Użyj konfiguracji obrotnicy",
        "Wstawia zapisaną konfigurację do projektu i włącza obrotnicę.",
        Design,
        true,
        &["REQ-11-006"],
        preset_apply,
    );
    add::<NameParams, Value>(
        r,
        "rotary.preset_delete",
        "Usuń konfigurację obrotnicy",
        "Usuwa zapisaną konfigurację obrotnicy.",
        Design,
        false,
        &["REQ-11-006"],
        preset_delete,
    );
    reg(r, "rotary.jog", "Obróć przedmiot", "Obraca przedmiot o kąt (degrees) albo przesuwa powierzchnię o drogę (distance, mm) według ustawień obrotnicy lub podajnika. Pełny obrót (360) sprawdza ustawienie mm na obrót.", Motion, true, schema_of::<JogParams>(), &["REQ-03-036", "REQ-11-004"], rotary_jog);
    reg(r, "device.center", "Znajdź środek przedmiotu", "Środek z punktów krawędzi (współrzędne robocze maszyny): dwa przeciwległe albo co najmniej trzy na okręgu; zwraca też średnicę i błąd. action: move = przejazd nad środek, origin = także zero użytkownika.", Motion, true, schema_of::<CenterParams>(), &["REQ-11-019"], device_center);
    reg(
        r,
        "height.status",
        "Mapa wysokości",
        "Mapa wysokości powierzchni używana przez zadania i stan sondowania.",
        Read,
        false,
        schema_of::<NoParams>(),
        &["REQ-11-031"],
        height_status,
    );
    reg(r, "height.probe", "Sonduj powierzchnię", "Zaczyna pomiar siatki punktów sondą Z (jeszcze bez ruchu). Przed poleceniem ustaw głowicę tak, żeby laser był ostry w bieżącym miejscu. Potem wywołuj height.probe_step do końca. Mapa działa do zmiany zera, bazowania albo rozłączenia.", Motion, true, schema_of::<ProbeParams>(), &["REQ-11-031"], height_probe);
    reg(r, "height.probe_step", "Zmierz następny punkt", "Mierzy jeden punkt siatki rozpoczętej przez height.probe; po ostatnim głowica wraca, a mapa zaczyna działać. Brak zetknięcia przerywa pomiar.", Motion, true, schema_of::<NoParams>(), &["REQ-11-031"], height_step);
    reg(r, "height.set", "Ustaw mapę wysokości", "Wstawia mapę wysokości z liczb: area, cols, rows, z (wierszami od y0), reference i focus (miejsce i Z ustawionej ostrości).", Config, false, schema_of::<HeightMap>(), &["REQ-11-031"], height_set);
    reg(
        r,
        "height.clear",
        "Usuń mapę wysokości",
        "Usuwa mapę wysokości i przerywa sondowanie.",
        Design,
        false,
        schema_of::<NoParams>(),
        &["REQ-11-031"],
        height_clear,
    );
}
