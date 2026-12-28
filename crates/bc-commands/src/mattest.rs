//! Testy materiałowe jako polecenia (REQ-07-094…103, ADR 0016 §4–6), własne
//! ustawienia cięcia obiektów i tekst jednokreskowy (REQ-05-003).

use bc_doc::{CutOverride, Document, Kind, Layer, LayerMode, LayerRole, Object, ObjectId};
use bc_geom::{Affine, BezPath, Rect};
use bc_materials::plate::{self, Axis, KerfMethod, Lang, Param, Spec, TestKind};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::edit::{add, invalid};
use crate::{ok, parse, CmdError, Registry, SafetyTier, Session};

const TAG: &str = "material-test";
const TAG_CELL: &str = "test-cell";
const TAG_LABEL: &str = "test-label";

/// Własne ustawienia obiektu razem z ustawieniami grup nadrzędnych.
pub(crate) fn effective_cut(doc: &Document, id: ObjectId) -> Result<CutOverride, CmdError> {
    fn walk(list: &[Object], id: ObjectId, up: CutOverride) -> Option<CutOverride> {
        list.iter().find_map(|o| {
            let c = o.cut.unwrap_or_default().or(up);
            if o.id == id {
                Some(c)
            } else {
                walk(o.children(), id, c)
            }
        })
    }
    walk(&doc.objects, id, CutOverride::default())
        .ok_or_else(|| CmdError::new("not_found", format!("nie znaleziono obiektu {id}")))
}

fn d_size() -> f64 {
    100.0
}
fn d_label() -> f64 {
    3.0
}
fn d_strips() -> u32 {
    10
}
fn yes() -> bool {
    true
}

/// Zmieniane ustawienia warstwy; brak pola = bez zmian.
#[derive(Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
struct TestSettings {
    #[serde(default)]
    mode: Option<LayerMode>,
    /// mm/s
    #[serde(default)]
    speed: Option<f64>,
    /// %
    #[serde(default)]
    power_max: Option<f64>,
    /// %
    #[serde(default)]
    power_min: Option<f64>,
    #[serde(default)]
    passes: Option<u32>,
    /// mm
    #[serde(default)]
    interval: Option<f64>,
    #[serde(default)]
    air_assist: Option<bool>,
}

impl TestSettings {
    fn apply(&self, l: &mut Layer) -> Result<(), String> {
        let c = CutOverride {
            speed: self.speed,
            power_max: self.power_max,
            power_min: self.power_min,
            passes: self.passes,
            interval: self.interval,
            ..Default::default()
        };
        c.validate()?;
        c.apply(l);
        l.mode = self.mode.unwrap_or(l.mode);
        l.air_assist = self.air_assist.unwrap_or(l.air_assist);
        Ok(())
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CreateParams {
    /// grid (dwa parametry), interval, scan_offset, focus, kerf
    kind: TestKind,
    /// Parametr zmieniany w poziomie. Testy interval, scan_offset i focus mają tu swój parametr (z_offset dla focus).
    #[serde(default)]
    x: Option<Axis>,
    /// Parametr zmieniany w pionie (grid, interval, scan_offset).
    #[serde(default)]
    y: Option<Axis>,
    /// Szerokość płytki z etykietami, mm (10–400).
    #[serde(default = "d_size")]
    width: f64,
    /// Wysokość płytki z etykietami, mm (10–400).
    #[serde(default = "d_size")]
    height: f64,
    /// Lewy dolny róg [x, y], mm.
    #[serde(default)]
    at: [f64; 2],
    #[serde(default = "yes")]
    labels: bool,
    /// Wysokość cyfr, mm; długie napisy są zmniejszane.
    #[serde(default = "d_label")]
    label_height: f64,
    /// Napis nad płytką, np. materiał i grubość.
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    lang: Lang,
    /// Warstwa pól; brak = pierwsza pusta warstwa.
    #[serde(default)]
    layer: Option<u8>,
    /// Warstwa etykiet; brak = następna pusta warstwa.
    #[serde(default)]
    label_layer: Option<u8>,
    /// Ustawienia warstwy pól (parametry spoza osi).
    #[serde(default)]
    settings: TestSettings,
    /// Ustawienia warstwy etykiet.
    #[serde(default)]
    label_settings: TestSettings,
    /// Test ostrości na pochylonym materiale: jedna linia bez ruchów Z, wartości osi x to wysokość materiału.
    #[serde(default)]
    tilt: bool,
    /// Test kerfu: liczba pasków.
    #[serde(default = "d_strips")]
    strips: u32,
    /// Test grid: własna próbka zamiast kwadratów: kształty, tekst albo jeden obraz (warstwa pól dostaje wtedy tryb Image). Próbka jest zmniejszana do pola z zachowaniem proporcji i zostaje w projekcie.
    #[serde(default)]
    sample_ids: Option<Vec<ObjectId>>,
}

/// Własna próbka: kształt (współrzędne świata) i jego prostokąt.
struct Sample {
    kind: Kind,
    world: Affine,
    bounds: Rect,
}

fn sample_of(s: &Session, p: &CreateParams) -> Result<Option<Sample>, CmdError> {
    let Some(ids) = &p.sample_ids else {
        return Ok(None);
    };
    if p.kind != TestKind::Grid {
        return Err(invalid(
            "sample_ids: własna próbka działa tylko w teście grid",
        ));
    }
    let ids = s.targets(&Some(ids.clone()))?;
    let image = ids.iter().find_map(|id| {
        s.doc
            .find(*id)
            .filter(|o| matches!(o.kind, Kind::Image { .. }))
    });
    let empty = || invalid("sample_ids: próbka nie ma kształtu");
    if let Some(o) = image {
        if ids.len() > 1 {
            return Err(invalid("sample_ids: obraz musi być jedyną próbką"));
        }
        return Ok(Some(Sample {
            kind: o.kind.clone(),
            world: s.doc.parent_affine(o.id).unwrap_or(Affine::IDENTITY) * o.affine(),
            bounds: s.doc.bbox_of(o.id)?.ok_or_else(empty)?,
        }));
    }
    let mut d = BezPath::new();
    for id in ids {
        d.extend(crate::edit::world_path(&s.doc, id)?);
    }
    let bounds = bc_geom::bbox(&d)
        .filter(|b| b.width().max(b.height()) > 1e-6)
        .ok_or_else(empty)?;
    Ok(Some(Sample {
        kind: Kind::Path { d: d.to_svg() },
        world: Affine::IDENTITY,
        bounds,
    }))
}

/// Przesuwa i skaluje próbkę na środek pola, z zachowaniem proporcji.
fn fit_sample(b: Rect, cell: &str) -> Result<Affine, CmdError> {
    let c = bc_geom::parse_svg_path(cell)
        .ok()
        .and_then(|p| bc_geom::bbox(&p))
        .ok_or_else(|| invalid("pole testu nie ma rozmiaru"))?;
    let k = |have: f64, room: f64| if have > 1e-9 { room / have } else { f64::MAX };
    let k = k(b.width(), c.width()).min(k(b.height(), c.height()));
    Ok(Affine::translate(c.center().to_vec2())
        * Affine::scale(k)
        * Affine::translate(-b.center().to_vec2()))
}

#[derive(Serialize, JsonSchema)]
struct CellInfo {
    /// Id obiektu pola (material.from_layer z object).
    id: ObjectId,
    x: Option<f64>,
    y: Option<f64>,
    cut: CutOverride,
}

#[derive(Serialize, JsonSchema)]
struct LabelInfo {
    id: ObjectId,
    text: String,
}

#[derive(Serialize, JsonSchema)]
struct KerfInfo {
    /// Wymiar przed cięciem, mm.
    nominal: f64,
    /// Liczba szczelin do wzoru.
    cuts: u32,
}

#[derive(Serialize, JsonSchema)]
struct TestWarning {
    /// param_unsupported, z_disabled, outside_workspace, small_labels
    code: &'static str,
    message: String,
}

#[derive(Serialize, JsonSchema)]
struct CreateResult {
    /// Grupa z całą płytką (jest zaznaczona).
    id: ObjectId,
    kind: TestKind,
    layer: u8,
    label_layer: Option<u8>,
    cells: Vec<CellInfo>,
    labels: Vec<LabelInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    kerf: Option<KerfInfo>,
    warnings: Vec<TestWarning>,
}

fn used_layers(o: &Object, out: &mut Vec<u8>) {
    if o.children().is_empty() {
        out.push(o.layer);
    }
    for c in o.children() {
        used_layers(c, out);
    }
}

/// Wybrana warstwa albo pierwsza bez obiektów. Drugi element: wybrał ją program.
fn pick_layer(
    doc: &Document,
    want: Option<u8>,
    taken: &[u8],
    name: &str,
) -> Result<(u8, bool), CmdError> {
    if let Some(i) = want {
        let l = doc.layer(i).map_err(|e| invalid(e.to_string()))?;
        if l.role != LayerRole::Cut {
            return Err(invalid(format!(
                "{name}: warstwa pomocnicza nie jest cięta"
            )));
        }
        if taken.contains(&i) {
            return Err(invalid(
                "layer i label_layer muszą być różne — etykiety mają stałe ustawienia",
            ));
        }
        return Ok((i, false));
    }
    let mut used = taken.to_vec();
    doc.objects.iter().for_each(|o| used_layers(o, &mut used));
    doc.layers
        .iter()
        .find(|l| l.role == LayerRole::Cut && !used.contains(&l.index))
        .map(|l| (l.index, true))
        .ok_or_else(|| invalid(format!("nie ma pustej warstwy — podaj {name}")))
}

fn device_warnings(s: &Session, p: &CreateParams, params: &[Param]) -> Vec<TestWarning> {
    let mut out = Vec::new();
    let profile = s.device.as_ref().and_then(|n| {
        let m = s.machines.lock().expect("urządzenia");
        m.connected_profile(n).cloned().or_else(|| m.profile(n))
    });
    for q in params {
        match q {
            Param::PwmHz | Param::PulseNs => out.push(TestWarning {
                code: "param_unsupported",
                message: format!(
                    "{}: ten parametr zmieniają dopiero lasery galvo (obsługa w planie na M5) — teraz wszystkie pola wyjdą jednakowo",
                    if *q == Param::PwmHz { "częstotliwość" } else { "szerokość impulsu" }
                ),
            }),
            Param::PowerMax if profile.as_ref().is_some_and(|d| !d.pwm()) => {
                out.push(TestWarning {
                    code: "param_unsupported",
                    message: "ten laser nie ustawia mocy z programu (moc wybiera się pokrętłem) — pola o różnej mocy wyjdą jednakowo".into(),
                })
            }
            Param::ZOffset
                if !p.tilt
                    && (!s.doc.gcode.use_z || profile.as_ref().is_some_and(|d| d.is_k40())) =>
            {
                out.push(TestWarning {
                    code: "z_disabled",
                    message: "oś Z jest wyłączona — włącz ją w ustawieniach G-code albo zrób test na pochylonym materiale (tilt)".into(),
                })
            }
            _ => {}
        }
    }
    out
}

fn create(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: CreateParams = parse(p)?;
    if !p.at.iter().all(|v| v.is_finite()) {
        return Err(invalid("at: liczby skończone"));
    }
    if p.title.as_ref().is_some_and(|t| t.chars().count() > 200) {
        return Err(invalid("title: najwyżej 200 znaków"));
    }
    let spec = Spec {
        kind: p.kind,
        x: p.x,
        y: p.y,
        width: p.width,
        height: p.height,
        labels: p.labels,
        label_height: p.label_height,
        title: p.title.clone(),
        lang: p.lang,
        tilt: p.tilt,
        strips: p.strips,
    };
    let sample = sample_of(s, &p)?;
    let plate = plate::build(&spec).map_err(invalid)?;
    let (ax, ay) = spec.axes().map_err(invalid)?;
    let params: Vec<Param> = [ax, ay].iter().flatten().map(|a| a.param).collect();
    let mut warnings = device_warnings(s, &p, &params);
    if plate.small_labels {
        warnings.push(TestWarning {
            code: "small_labels",
            message: "napisy niższe niż 1,5 mm mogą być nieczytelne — zwiększ płytkę albo zmniejsz liczbę kroków".into(),
        });
    }
    let ws = &s.doc.workspace;
    let eps = 1e-6;
    if p.at[0] < -eps
        || p.at[1] < -eps
        || p.at[0] + p.width > ws.width + eps
        || p.at[1] + p.height > ws.height + eps
    {
        warnings.push(TestWarning {
            code: "outside_workspace",
            message: "płytka wystaje poza pole robocze".into(),
        });
    }

    // ---------- warstwy ----------
    let mut taken: Vec<u8> = Vec::new();
    // jawnie podana warstwa etykiet nie może trafić się polom
    taken.extend(p.label_layer.filter(|_| p.layer.is_none()));
    let (layer, free) = pick_layer(&s.doc, p.layer, &taken, "layer")?;
    let has_labels = !plate.labels.is_empty();
    let label = has_labels
        .then(|| pick_layer(&s.doc, p.label_layer, &[layer], "label_layer"))
        .transpose()?;
    let mode = spec.default_mode();
    let l = s.doc.layer_mut(layer)?;
    // test musi mieć właściwy sposób wypalania, siatka może użyć trybu wybranej warstwy
    let filled = |m: LayerMode| m != LayerMode::Line;
    if free || (p.kind != TestKind::Grid && filled(l.mode) != filled(mode)) {
        l.mode = mode;
    }
    p.settings
        .apply(l)
        .map_err(|e| invalid(format!("settings: {e}")))?;
    if matches!(&sample, Some(x) if matches!(x.kind, Kind::Image { .. })) {
        l.mode = LayerMode::Image;
    }
    if p.kind != TestKind::Grid && filled(l.mode) != filled(mode) {
        return Err(invalid(
            "settings.mode: ten test wymaga wypełnienia (interval, scan_offset) albo linii (focus, kerf)",
        ));
    }
    if p.kind == TestKind::ScanOffset {
        l.params.bidirectional = true;
    }
    if free {
        l.name = "Test".into();
        l.output = true;
        l.show = true;
    }
    if let Some((i, free)) = label {
        let l = s.doc.layer_mut(i)?;
        if free {
            l.mode = LayerMode::Line;
            l.name = match p.lang {
                Lang::Pl => "Test: opisy".into(),
                Lang::En => "Test: labels".into(),
            };
            l.output = true;
            l.show = true;
        }
        p.label_settings
            .apply(l)
            .map_err(|e| invalid(format!("label_settings: {e}")))?;
    }

    // ---------- obiekty ----------
    let shift = [1.0, 0.0, 0.0, 1.0, p.at[0], p.at[1]];
    let mut children = Vec::new();
    let (mut cells, mut labels) = (Vec::new(), Vec::new());
    for c in plate.cells {
        let id = s.doc.alloc_id();
        let mut a = Affine::new(shift);
        let kind = match &sample {
            Some(x) => {
                a = a * fit_sample(x.bounds, &c.d)? * x.world;
                x.kind.clone()
            }
            None => Kind::Path { d: c.d },
        };
        let mut o = Object::new(id, layer, kind);
        o.transform = a.as_coeffs();
        o.tags = vec![TAG_CELL.into()];
        o.cut = (!c.cut.is_empty()).then_some(c.cut);
        o.name = (!c.cut.is_empty() && p.kind != TestKind::Kerf).then(|| c.cut.describe());
        children.push(o);
        cells.push(CellInfo {
            id,
            x: c.x,
            y: c.y,
            cut: c.cut,
        });
    }
    if let Some((i, _)) = label {
        for t in plate.labels {
            let id = s.doc.alloc_id();
            let mut o = Object::new(id, i, Kind::Path { d: t.d });
            o.transform = shift;
            o.tags = vec![TAG_LABEL.into()];
            o.name = Some(t.text.clone());
            children.push(o);
            labels.push(LabelInfo { id, text: t.text });
        }
    }
    let id = s.doc.alloc_id();
    let mut g = Object::new(id, layer, Kind::Group { children });
    let name = |v: &str| v.to_string();
    let kind_name = serde_json::to_value(p.kind)
        .ok()
        .and_then(|v| v.as_str().map(name))
        .unwrap_or_default();
    let title = p.kind.title(p.lang);
    g.name = Some(match p.title.as_deref().map(str::trim) {
        Some(t) if !t.is_empty() => format!("{title} – {t}"),
        _ => title.into(),
    });
    g.tags = vec![TAG.into(), format!("{TAG}:{kind_name}")];
    for (k, a) in [("x", ax), ("y", ay)] {
        if let Some(a) = a {
            g.tags.push(format!("{k}:{}", param_name(a.param)));
        }
    }
    let kerf = (p.kind == TestKind::Kerf).then_some(KerfInfo {
        nominal: p.width,
        cuts: p.strips,
    });
    if let Some(k) = &kerf {
        g.tags.push(format!("kerf:{}:{}", k.nominal, k.cuts));
    }
    s.doc.objects.push(g);
    crate::builtin::ensure_in_range(&s.doc, &[id])?;
    s.selection = vec![id];
    ok(CreateResult {
        id,
        kind: p.kind,
        layer,
        label_layer: label.map(|l| l.0),
        cells,
        labels,
        kerf,
        warnings,
    })
}

fn param_name(p: Param) -> String {
    serde_json::to_value(p)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default()
}

// ---------- odczyt płytek z dokumentu ----------

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct NoParams {}

#[derive(Serialize, JsonSchema)]
struct TestInfo {
    id: ObjectId,
    name: Option<String>,
    kind: Option<TestKind>,
    /// Warstwa pól.
    layer: u8,
    x_param: Option<Param>,
    y_param: Option<Param>,
    #[serde(skip_serializing_if = "Option::is_none")]
    kerf: Option<KerfInfo>,
    cells: Vec<CellInfo>,
}

#[derive(Serialize, JsonSchema)]
struct TestList {
    /// Od najnowszej.
    tests: Vec<TestInfo>,
}

fn info(o: &Object) -> TestInfo {
    let tag = |k: &str| o.tags.iter().find_map(|t| t.strip_prefix(k));
    let param = |k: &str| {
        tag(k).and_then(|v| serde_json::from_value::<Param>(Value::String(v.into())).ok())
    };
    let (x_param, y_param) = (param("x:"), param("y:"));
    TestInfo {
        id: o.id,
        name: o.name.clone(),
        kind: tag("material-test:")
            .and_then(|v| serde_json::from_value(Value::String(v.into())).ok()),
        layer: o.layer,
        x_param,
        y_param,
        kerf: tag("kerf:").and_then(|v| {
            let (a, b) = v.split_once(':')?;
            Some(KerfInfo {
                nominal: a.parse().ok()?,
                cuts: b.parse().ok()?,
            })
        }),
        cells: o
            .children()
            .iter()
            .filter(|c| c.tags.iter().any(|t| t == TAG_CELL))
            .map(|c| {
                let cut = c.cut.unwrap_or_default().or(o.cut.unwrap_or_default());
                CellInfo {
                    id: c.id,
                    x: x_param.and_then(|p| p.get(&cut)),
                    y: y_param.and_then(|p| p.get(&cut)),
                    cut,
                }
            })
            .collect(),
    }
}

fn list(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let _: NoParams = parse(p)?;
    fn walk(v: &[Object], out: &mut Vec<TestInfo>) {
        for o in v {
            if o.tags.iter().any(|t| t == TAG) {
                out.push(info(o));
            } else {
                walk(o.children(), out);
            }
        }
    }
    let mut tests = Vec::new();
    walk(&s.doc.objects, &mut tests);
    tests.reverse();
    ok(TestList { tests })
}

// ---------- kerf ----------

#[derive(Deserialize, JsonSchema, Default, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
enum KerfAxis {
    #[default]
    Both,
    X,
    Y,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct KerfParams {
    /// strips (suma szerokości pasków z test.create kerf), part (wymiar wyciętej części), hole (wymiar otworu)
    method: KerfMethod,
    /// Wymiar w projekcie, mm.
    nominal: f64,
    /// Wymiar zmierzony, mm.
    measured: f64,
    /// Liczba pasków (method=strips).
    #[serde(default)]
    cuts: Option<u32>,
    /// Wpisz wynik do tej warstwy; brak = tylko oblicz.
    #[serde(default)]
    layer: Option<u8>,
    /// Oś, w której mierzono; both ustawia obie.
    #[serde(default)]
    axis: KerfAxis,
}

#[derive(Serialize, JsonSchema)]
struct KerfResult {
    /// Szerokość szczeliny, mm.
    kerf: f64,
    /// Kompensacja do warstwy (połowa szczeliny), mm.
    offset: f64,
    /// Warstwa, do której wpisano wynik.
    layer: Option<u8>,
}

fn kerf_calc(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: KerfParams = parse(p)?;
    if p.method == KerfMethod::Strips && p.cuts.is_none() {
        return Err(invalid("cuts: podaj liczbę pasków"));
    }
    let k =
        plate::kerf_width(p.method, p.nominal, p.measured, p.cuts.unwrap_or(1)).map_err(invalid)?;
    let r = |v: f64| (v * 1e4).round() / 1e4;
    let offset = r(k / 2.0);
    if let Some(i) = p.layer {
        let l = s.doc.layer_mut(i).map_err(|e| invalid(e.to_string()))?;
        if l.role != LayerRole::Cut {
            return Err(invalid("warstwa pomocnicza nie ma kompensacji kerfu"));
        }
        let q = &mut l.params;
        match p.axis {
            KerfAxis::Both => {
                q.kerf = offset;
                q.kerf_x = None;
                q.kerf_y = None;
            }
            KerfAxis::X => q.kerf_x = Some(offset),
            KerfAxis::Y => q.kerf_y = Some(offset),
        }
    }
    ok(KerfResult {
        kerf: r(k),
        offset,
        layer: p.layer,
    })
}

// ---------- własne ustawienia obiektu ----------

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ObjectCutParams {
    /// Obiekty; brak = zaznaczenie.
    #[serde(default)]
    ids: Option<Vec<ObjectId>>,
    /// Własne ustawienia; pola pominięte = z warstwy. null usuwa własne ustawienia obiektów i ich elementów.
    cut: Option<CutOverride>,
}

#[derive(Serialize, JsonSchema)]
struct ObjectCutResult {
    ids: Vec<ObjectId>,
}

fn object_cut(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: ObjectCutParams = parse(p)?;
    if let Some(c) = &p.cut {
        c.validate().map_err(|e| invalid(format!("cut: {e}")))?;
    }
    let ids = s.targets(&p.ids)?;
    crate::edit::check_unlocked(&s.doc, &ids, false)?;
    fn clear(o: &mut Object) {
        o.cut = None;
        if let Kind::Group { children } = &mut o.kind {
            children.iter_mut().for_each(clear);
        }
    }
    for id in &ids {
        let o = s.doc.find_mut(*id).expect("sprawdzone");
        match p.cut.filter(|c| !c.is_empty()) {
            Some(c) => o.cut = Some(c),
            None => clear(o),
        }
    }
    ok(ObjectCutResult { ids })
}

// ---------- tekst jednokreskowy ----------

#[derive(Deserialize, JsonSchema, Default, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum FontName {
    #[default]
    Sans,
    Serif,
    Script,
    Gothic,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct HersheyParams {
    /// Tekst; \n zaczyna nowy wiersz.
    text: String,
    #[serde(default)]
    font: FontName,
    /// Wysokość wielkiej litery, mm.
    #[serde(default = "d_text")]
    height: f64,
    /// Lewy brzeg i linia bazowa pierwszego wiersza [x, y], mm.
    #[serde(default)]
    at: [f64; 2],
    #[serde(default = "crate::builtin::default_layer")]
    layer: u8,
}

fn d_text() -> f64 {
    10.0
}

#[derive(Serialize, JsonSchema)]
struct HersheyResult {
    id: ObjectId,
    /// Szerokość tekstu, mm.
    width: f64,
    /// Znaki, których font nie ma (narysowane jako „?”).
    missing: Vec<char>,
}

fn hershey(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    use bc_text::hershey::{layout, Font};
    let p: HersheyParams = parse(p)?;
    if p.text.trim().is_empty() || p.text.chars().count() > 10_000 {
        return Err(invalid("text: 1–10 000 znaków"));
    }
    if !(0.1..=1000.0).contains(&p.height) {
        return Err(invalid("height: 0,1–1000 mm"));
    }
    if !p.at.iter().all(|v| v.is_finite()) {
        return Err(invalid("at: liczby skończone"));
    }
    let font = match p.font {
        FontName::Sans => Font::Sans,
        FontName::Serif => Font::Serif,
        FontName::Script => Font::Script,
        FontName::Gothic => Font::Gothic,
    };
    let t = layout(font, &p.text, p.height);
    let kind = Kind::Path {
        d: t.svg_path(p.at, false),
    };
    let r = crate::builtin::created(s, p.layer, kind)?;
    let id = r["id"].as_u64().expect("id obiektu");
    crate::builtin::ensure_in_range(&s.doc, &[id])?;
    s.doc.find_mut(id).expect("utworzony").name = Some(p.text.chars().take(60).collect());
    ok(HersheyResult {
        id,
        width: t.width,
        missing: t.missing,
    })
}

pub(crate) fn register_all(r: &mut Registry) {
    use SafetyTier::*;
    add::<CreateParams, CreateResult>(r, "test.create", "Test materiałowy", "Rysuje w projekcie płytkę testową: siatkę dwóch parametrów (np. moc × prędkość), test odstępu linii, scan offsetu, ostrości albo kerfu, z opisami. Każde pole ma własne ustawienia cięcia. Niczego nie wypala: do lasera wysyła osobne job.start. Zakresy mocy i prędkości podaje użytkownik.", Design, true, &["REQ-07-094", "REQ-07-095", "REQ-07-096", "REQ-07-097", "REQ-07-098", "REQ-07-099", "REQ-07-100", "REQ-07-101", "REQ-07-102", "REQ-07-103", "REQ-15-050"], create);
    add::<NoParams, TestList>(
        r,
        "test.list",
        "Płytki testowe",
        "Płytki testowe w dokumencie i ustawienia ich pól.",
        Read,
        false,
        &["REQ-07-094"],
        list,
    );
    add::<KerfParams, KerfResult>(r, "test.kerf_calc", "Kreator kerfu", "Oblicza szerokość szczeliny (kerf) z pomiaru pasków, części albo otworu i opcjonalnie wpisuje połowę do kompensacji warstwy.", Design, true, &["REQ-07-103"], kerf_calc);
    add::<ObjectCutParams, ObjectCutResult>(r, "object.cut", "Własne ustawienia cięcia", "Nadaje obiektom własną moc, prędkość, przejścia i inne ustawienia zamiast ustawień warstwy albo je usuwa (cut=null).", Design, true, &["REQ-07-095"], object_cut);
    add::<HersheyParams, HersheyResult>(r, "text.hershey", "Tekst jednokreskowy", "Rysuje tekst fontem jednokreskowym Hershey (sans, serif, script, gothic): laser prowadzi jedną linię zamiast obrysu liter. Zawiera polskie litery.", Design, true, &["REQ-05-003"], hershey);
}
