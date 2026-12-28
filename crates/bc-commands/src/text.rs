//! Tekst i fonty jako polecenia (M4.4, ADR 0019).

use bc_doc::text::{Align, Flow, FontRef, Run, TextSpec, Warp};
use bc_doc::{Document, Kind, Object, ObjectId};
use bc_geom::{Affine, BezPath, Point};
use bc_text::spell::Speller;
use bc_text::{FontKind, FontSource, Laid, Library};
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::builtin::{created, default_layer, ensure_in_range, finite, IdsResult};
use crate::edit::{add, check_unlocked, invalid, world_path};
use crate::fonts::{lock, text_err, FontProblem};
use crate::{ok, parse, CmdError, Registry, SafetyTier, Session};

// ---------- pomocnicze ----------

/// Rozróżnia brak pola od `null`.
pub(crate) fn some<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

fn missing(id: ObjectId) -> CmdError {
    CmdError::new("not_found", format!("nie znaleziono obiektu {id}"))
}

fn spec_of(doc: &Document, id: ObjectId) -> Result<&TextSpec, CmdError> {
    let o = doc.find(id).ok_or_else(|| missing(id))?;
    match &o.kind {
        Kind::Text { spec, .. } => Ok(spec),
        k => Err(invalid(format!(
            "obiekt {id} ({}) nie jest tekstem",
            k.type_name()
        ))),
    }
}

fn world_affine(doc: &Document, id: ObjectId) -> Affine {
    doc.parent_affine(id).unwrap_or(Affine::IDENTITY)
        * doc.find(id).map_or(Affine::IDENTITY, |o| o.affine())
}

/// Kształt innego obiektu w układzie tekstu.
fn shape_for(doc: &Document, text: ObjectId, other: ObjectId) -> Result<BezPath, CmdError> {
    let o = doc.find(other).ok_or_else(|| missing(other))?;
    if text == other || matches!(o.kind, Kind::Text { .. }) {
        return Err(invalid(format!("obiekt {other} to tekst, a nie ścieżka")));
    }
    // odwołanie w kółko: grupa, w której leży tekst
    if doc.leaves_of(other)?.iter().any(|(l, _)| l.id == text) {
        return Err(invalid(format!(
            "obiekt {other} zawiera ten tekst — wskaż samą ścieżkę"
        )));
    }
    let mut p = world_path(doc, other)?;
    if p.elements().is_empty() {
        return Err(invalid(format!("ścieżka {other} jest pusta")));
    }
    let a = world_affine(doc, text);
    if a.determinant().abs() < 1e-12 {
        return Err(invalid("tekst ma zerowy rozmiar"));
    }
    p.apply_affine(a.inverse());
    Ok(p)
}

/// Układa tekst obiektu według opisu i zapisuje kontury. Tekst z danymi zmiennymi dostaje
/// treść bieżącego rekordu; za końcem danych jest pusty, a przy kłopocie widać szablon.
pub(crate) fn relayout(
    doc: &mut Document,
    lib: &Library,
    now: chrono::NaiveDateTime,
    id: ObjectId,
) -> Result<Laid, CmdError> {
    let mut path = None;
    if let Flow::Path { object, offset, .. } = spec_of(doc, id)?.flow {
        let mut p = shape_for(doc, id, object)?;
        // początek układu tekstu leży na początku ścieżki, więc odłączony tekst
        // zostaje w tym miejscu
        let from = if bc_geom::subpaths(&p)
            .first()
            .is_some_and(bc_geom::is_closed)
        {
            0.0
        } else {
            offset.max(0.0)
        };
        if let Some((at, _)) = bc_geom::shaping::point_at_length(&p, from) {
            let v = at.to_vec2();
            p.apply_affine(Affine::translate(-v));
            let o = doc.find_mut(id).expect("sprawdzony");
            o.transform = (o.affine() * Affine::translate(v)).as_coeffs();
        }
        path = Some(p);
    }
    let mut spec = spec_of(doc, id)?.clone();
    if let Some(b) = doc.find(id).and_then(|o| o.data.as_deref()) {
        match doc
            .data
            .fill_runs(&spec.runs, b.offset, b.skip_empty_lines, now)
        {
            Ok(Some(runs)) => spec.runs = runs,
            Ok(None) => spec.set_text(""),
            Err(_) => {}
        }
    }
    let laid = bc_text::layout(lib, &spec, path.as_ref()).map_err(text_err)?;
    if let Some(Kind::Text { d, .. }) = doc.find_mut(id).map(|o| &mut o.kind) {
        *d = laid.path.to_svg();
    }
    Ok(laid)
}

/// Po poleceniu: teksty na ścieżkach idą za zmienioną ścieżką w tym samym kroku cofania.
pub(crate) fn follow_paths(s: &mut Session, before: &Document) {
    let state = |doc: &Document, id: ObjectId, path: ObjectId| {
        (world_path(doc, path).ok(), world_affine(doc, id))
    };
    let texts: Vec<(ObjectId, ObjectId)> = s
        .doc
        .texts()
        .into_iter()
        .filter_map(|(id, t)| match t.flow {
            Flow::Path { object, .. } => Some((id, object)),
            _ => None,
        })
        .collect();
    let mut lib = None;
    for (id, path) in texts {
        if shape_for(&s.doc, id, path).is_err() {
            // ścieżki już nie ma: litery zostają tam, gdzie są
            if let Some(Kind::Text { spec, .. }) = s.doc.find_mut(id).map(|o| &mut o.kind) {
                spec.flow = Flow::Point;
            }
            continue;
        }
        if before.find(id).is_some() && state(before, id, path) == state(&s.doc, id, path) {
            continue;
        }
        let lib = lib.get_or_insert_with(|| lock(&s.fonts).library(&s.doc));
        let old = s.doc.find(id).cloned();
        // brak fontu nie blokuje edycji ścieżki: kontury czekają na font
        let now = s.now();
        if relayout(&mut s.doc, lib, now, id).is_err() {
            if let (Some(o), Some(old)) = (s.doc.find_mut(id), old) {
                *o = old;
            }
        }
    }
}

/// Projekt z osadzonymi fontami dostaje też fonty dodanego tekstu.
fn keep_embedded(doc: &mut Document, lib: &Library, spec: &TextSpec) {
    if doc.fonts.is_empty() {
        return;
    }
    for r in &spec.runs {
        if let Ok((name, data)) = lib.embeddable(&r.font) {
            doc.fonts.entry(name).or_insert(data);
        }
    }
}

// ---------- parametry stylu ----------

#[derive(Default)]
struct Patch {
    font: Option<String>,
    style: Option<String>,
    size: Option<f64>,
    kerning: Option<bool>,
    ligatures: Option<bool>,
    features: Option<Vec<String>>,
    align: Option<Align>,
    letter_spacing: Option<f64>,
    line_spacing: Option<f64>,
    vertical: Option<bool>,
    weld: Option<bool>,
}

impl Patch {
    fn restyles(&self) -> bool {
        self.font.is_some()
            || self.style.is_some()
            || self.size.is_some()
            || self.kerning.is_some()
            || self.ligatures.is_some()
            || self.features.is_some()
    }

    fn run(&self, lib: &Library, r: &mut Run) {
        if let Some(f) = &self.font {
            r.font.family = f.trim().to_string();
            // nowa rodzina może nie mieć dotychczasowego stylu
            let have = lib.styles(&r.font.family);
            if self.style.is_none() && !have.contains(&r.font.style) {
                r.font.style = have.first().cloned().unwrap_or_else(|| "Regular".into());
            }
        }
        if let Some(v) = &self.style {
            r.font.style = v.clone();
        }
        r.size = self.size.unwrap_or(r.size);
        r.kerning = self.kerning.unwrap_or(r.kerning);
        r.ligatures = self.ligatures.unwrap_or(r.ligatures);
        if let Some(v) = &self.features {
            r.features = v.clone();
        }
    }

    fn block(&self, t: &mut TextSpec) {
        t.align = self.align.unwrap_or(t.align);
        t.letter_spacing = self.letter_spacing.unwrap_or(t.letter_spacing);
        t.line_spacing = self.line_spacing.unwrap_or(t.line_spacing);
        t.vertical = self.vertical.unwrap_or(t.vertical);
        t.weld = self.weld.unwrap_or(t.weld);
    }

    /// Zmienia opis: treść, styl fragmentu `range` (domyślnie całości) i układ.
    fn apply(
        &self,
        lib: &Library,
        t: &mut TextSpec,
        text: Option<&str>,
        range: Option<[usize; 2]>,
    ) -> Result<(), CmdError> {
        if let Some(v) = text {
            t.set_text(&clean(v)?);
        }
        let n = t.plain().chars().count();
        let [a, b] = range.unwrap_or([0, n]);
        if range.is_some() && (a >= b || b > n) {
            return Err(invalid(format!(
                "range: początek i koniec w znakach, od 0 do {n}"
            )));
        }
        if self.restyles() {
            t.restyle(a, b, |r| self.run(lib, r));
        }
        self.block(t);
        Ok(())
    }
}

/// Treść bez znaków sterujących; końce wierszy jako `\n`, tabulator jako spacje.
fn clean(v: &str) -> Result<String, CmdError> {
    let s: String = v
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\t', "    ")
        .chars()
        .filter(|c| *c == '\n' || !c.is_control())
        .collect();
    if s.trim().is_empty() {
        return Err(invalid("text: podaj co najmniej jeden znak"));
    }
    Ok(s)
}

macro_rules! with_style {
    ($(#[$m:meta])* struct $name:ident { $($head:tt)* }) => {
        $(#[$m])*
        #[derive(Deserialize, JsonSchema)]
        #[serde(deny_unknown_fields)]
        struct $name {
            $($head)*
            /// Rodzina fontu (nazwy: font.list).
            #[serde(default)]
            font: Option<String>,
            /// Styl, np. Regular, Bold, Italic; domyślnie pierwszy dostępny.
            #[serde(default)]
            style: Option<String>,
            /// Wysokość wielkiej litery, mm.
            #[serde(default)]
            size: Option<f64>,
            #[serde(default)]
            align: Option<Align>,
            /// Dodatkowy odstęp między literami, mm.
            #[serde(default)]
            letter_spacing: Option<f64>,
            /// Odstęp wierszy: krotność odstępu z fontu (1 = zwykły).
            #[serde(default)]
            line_spacing: Option<f64>,
            /// Litery jedna pod drugą, kolumny od prawej do lewej.
            #[serde(default)]
            vertical: Option<bool>,
            /// Połącz zachodzące na siebie litery (tylko fonty z obrysem).
            #[serde(default)]
            weld: Option<bool>,
            /// Kerning z fontu.
            #[serde(default)]
            kerning: Option<bool>,
            #[serde(default)]
            ligatures: Option<bool>,
            /// Cechy OpenType, np. ["ss01"], ["-calt"]; dostępne podaje font.list.
            #[serde(default)]
            features: Option<Vec<String>>,
        }

        impl $name {
            fn patch(&self) -> Patch {
                Patch {
                    font: self.font.clone(),
                    style: self.style.clone(),
                    size: self.size,
                    kerning: self.kerning,
                    ligatures: self.ligatures,
                    features: self.features.clone(),
                    align: self.align,
                    letter_spacing: self.letter_spacing,
                    line_spacing: self.line_spacing,
                    vertical: self.vertical,
                    weld: self.weld,
                }
            }
        }
    };
}

#[derive(Serialize, JsonSchema)]
struct TextResult {
    id: ObjectId,
    /// Tekst nie mieści się w ramce albo na ścieżce.
    overflow: bool,
    /// Znaki, których font nie ma (nic nie jest za nie rysowane).
    missing: Vec<char>,
}

fn result(id: ObjectId, l: Laid) -> Result<Value, CmdError> {
    ok(TextResult {
        id,
        overflow: l.overflow,
        missing: l.missing,
    })
}

// ---------- text.add ----------

with_style! {
    struct AddParams {
        /// Tekst; \n zaczyna nowy wiersz.
        text: String,
        /// Początek linii bazowej pierwszego wiersza albo lewy brzeg ramki, mm.
        #[serde(default)]
        x: f64,
        /// Linia bazowa pierwszego wiersza albo górny brzeg ramki, mm.
        #[serde(default)]
        y: f64,
        #[serde(default = "default_layer")]
        layer: u8,
        /// Ramka [szerokość, wysokość] mm: długie wiersze są zawijane.
        #[serde(default)]
        frame: Option<[f64; 2]>,
        /// Ścieżka, wzdłuż której biegnie tekst.
        #[serde(default)]
        path_id: Option<ObjectId>,
        /// Odstęp od początku ścieżki, mm.
        #[serde(default)]
        offset: f64,
        /// Druga strona ścieżki.
        #[serde(default)]
        flip: bool,
        /// Tekst ma pola {nazwa} z danych zmiennych (data.info).
        #[serde(default)]
        variable: bool,
    }
}

fn text_add(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let now = s.now();
    let p: AddParams = parse(p)?;
    let (x, y) = (finite("x", p.x)?, finite("y", p.y)?);
    let lib = lock(&s.fonts).library(&s.doc);
    let mut spec = TextSpec::default();
    p.patch().apply(&lib, &mut spec, Some(&p.text), None)?;
    if p.frame.is_some() && p.path_id.is_some() {
        return Err(invalid("podaj frame albo path_id, nie oba"));
    }
    if let Some([w, h]) = p.frame {
        spec.flow = Flow::Frame { w, h };
    }
    if let Some(object) = p.path_id {
        spec.flow = Flow::Path {
            object,
            offset: finite("offset", p.offset)?,
            flip: p.flip,
        };
    }
    spec.validate().map_err(invalid)?;
    keep_embedded(&mut s.doc, &lib, &spec);
    let family = spec.runs[0].font.family.clone();
    let kind = Kind::Text {
        spec: Box::new(spec),
        d: String::new(),
    };
    let r = created(s, p.layer, kind)?;
    let id = r["id"].as_u64().expect("id obiektu");
    s.doc.find_mut(id).expect("utworzony").transform = Affine::translate((x, y)).as_coeffs();
    crate::codes::set_variable(&mut s.doc, id, Some(p.variable));
    let laid = relayout(&mut s.doc, &lib, now, id)?;
    ensure_in_range(&s.doc, &[id])?;
    lock(&s.fonts).used(&family);
    result(id, laid)
}

// ---------- text.set ----------

with_style! {
    struct SetParams {
        id: ObjectId,
        /// Nowa treść; litery, które zostają, zachowują styl.
        #[serde(default)]
        text: Option<String>,
        /// Zakres znaków [od, do), którego dotyczą font, style, size, kerning, ligatures i features.
        #[serde(default)]
        range: Option<[usize; 2]>,
        /// Ramka [szerokość, wysokość] mm; null = bez ramki.
        #[serde(default, deserialize_with = "some")]
        frame: Option<Option<[f64; 2]>>,
        /// Tekst ma pola {nazwa} z danych zmiennych (data.info).
        #[serde(default)]
        variable: Option<bool>,
    }
}

/// Opis po zmianach z parametrów polecenia.
fn changed(
    lib: &Library,
    old: &TextSpec,
    patch: Patch,
    text: Option<&str>,
    range: Option<[usize; 2]>,
    frame: Option<Option<[f64; 2]>>,
) -> Result<TextSpec, CmdError> {
    let mut t = old.clone();
    patch.apply(lib, &mut t, text, range)?;
    match frame {
        Some(Some([w, h])) => t.flow = Flow::Frame { w, h },
        Some(None) if matches!(t.flow, Flow::Frame { .. }) => t.flow = Flow::Point,
        _ => {}
    }
    t.validate().map_err(invalid)?;
    Ok(t)
}

fn set_spec(doc: &mut Document, id: ObjectId, new: TextSpec) {
    if let Some(Kind::Text { spec, .. }) = doc.find_mut(id).map(|o| &mut o.kind) {
        **spec = new;
    }
}

fn text_set(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let now = s.now();
    let p: SetParams = parse(p)?;
    let lib = lock(&s.fonts).library(&s.doc);
    let old = spec_of(&s.doc, p.id)?;
    let new = changed(&lib, old, p.patch(), p.text.as_deref(), p.range, p.frame)?;
    check_unlocked(&s.doc, &[p.id], false)?;
    keep_embedded(&mut s.doc, &lib, &new);
    set_spec(&mut s.doc, p.id, new);
    crate::codes::set_variable(&mut s.doc, p.id, p.variable);
    let laid = relayout(&mut s.doc, &lib, now, p.id)?;
    ensure_in_range(&s.doc, &[p.id])?;
    if let Some(f) = &p.font {
        lock(&s.fonts).used(f.trim());
    }
    result(p.id, laid)
}

// ---------- text.layout ----------

with_style! {
    struct LayoutParams {
        /// Tekst, od którego zaczyna podgląd; brak = nowy tekst.
        #[serde(default)]
        id: Option<ObjectId>,
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        range: Option<[usize; 2]>,
        /// Ramka [szerokość, wysokość] mm; null = bez ramki.
        #[serde(default, deserialize_with = "some")]
        frame: Option<Option<[f64; 2]>>,
        /// Nowy tekst: początek linii bazowej albo lewy górny róg ramki, mm.
        #[serde(default)]
        x: f64,
        #[serde(default)]
        y: f64,
    }
}

#[derive(Serialize, JsonSchema)]
struct CaretInfo {
    /// Znak, przed którym stoi kursor.
    index: usize,
    x: f64,
    y: f64,
    height: f64,
    /// Kierunek pisania, radiany.
    angle: f64,
}

#[derive(Serialize, JsonSchema)]
struct LayoutResult {
    /// Kontury w składni SVG, w układzie tekstu.
    d: String,
    /// Transformacja [a, b, c, d, e, f] z układu tekstu do projektu.
    transform: [f64; 6],
    carets: Vec<CaretInfo>,
    overflow: bool,
    missing: Vec<char>,
}

fn text_layout(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let now = s.now();
    let p: LayoutParams = parse(p)?;
    let lib = lock(&s.fonts).library(&s.doc);
    let mut old = match p.id {
        Some(id) => spec_of(&s.doc, id)?.clone(),
        None => TextSpec::default(),
    };
    // podgląd w trakcie pisania: pusty tekst jest dozwolony
    if let Some(t) = &p.text {
        old.set_text(
            &clean(t).unwrap_or_else(|_| t.chars().filter(|c| *c == '\n' || *c == ' ').collect()),
        );
    }
    let spec = changed(&lib, &old, p.patch(), None, p.range, p.frame)?;
    let mut a = Affine::translate((finite("x", p.x)?, finite("y", p.y)?));
    let laid = match p.id {
        Some(id) => {
            // na kopii: podgląd nie zmienia dokumentu
            let mut doc = s.doc.clone();
            set_spec(&mut doc, id, spec);
            // kursor stoi w szablonie, a nie we wstawionej treści
            if let Some(o) = doc.find_mut(id) {
                o.data = None;
            }
            let l = relayout(&mut doc, &lib, now, id)?;
            a = world_affine(&doc, id);
            l
        }
        None => bc_text::layout(&lib, &spec, None).map_err(text_err)?,
    };
    ok(LayoutResult {
        d: laid.path.to_svg(),
        transform: a.as_coeffs(),
        carets: laid
            .carets
            .iter()
            .map(|c| CaretInfo {
                index: c.index,
                x: c.x,
                y: c.y,
                height: c.height,
                angle: c.angle,
            })
            .collect(),
        overflow: laid.overflow,
        missing: laid.missing,
    })
}

// ---------- text.info ----------

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct IdParams {
    id: ObjectId,
}

#[derive(Serialize, JsonSchema)]
struct InfoResult {
    id: ObjectId,
    text: String,
    /// Pełny opis: fragmenty ze stylami, wyrównanie, odstępy, ramka albo ścieżka.
    spec: TextSpec,
    /// Tekst ma pola z danych zmiennych.
    variable: bool,
    /// Liczba wierszy po ułożeniu.
    lines: usize,
    overflow: bool,
    /// Fonty tekstu, których nie ma na tym komputerze.
    missing_fonts: Vec<String>,
}

fn text_info(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let now = s.now();
    let p: IdParams = parse(p)?;
    let spec = spec_of(&s.doc, p.id)?.clone();
    let lib = lock(&s.fonts).library(&s.doc);
    let mut missing_fonts: Vec<String> = spec
        .runs
        .iter()
        .filter(|r| lib.find(&r.font).is_none())
        .map(|r| r.font.to_string())
        .collect();
    missing_fonts.sort();
    missing_fonts.dedup();
    let text = spec.plain();
    let laid = missing_fonts
        .is_empty()
        .then(|| relayout(&mut s.doc.clone(), &lib, now, p.id).ok())
        .flatten();
    ok(InfoResult {
        id: p.id,
        lines: laid
            .as_ref()
            .map_or(text.split('\n').count(), |l| l.lines.len()),
        overflow: laid.is_some_and(|l| l.overflow),
        text,
        spec,
        variable: s.doc.find(p.id).is_some_and(|o| o.data.is_some()),
        missing_fonts,
    })
}

// ---------- text.lines ----------

fn text_lines(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let now = s.now();
    let p: IdParams = parse(p)?;
    let spec = spec_of(&s.doc, p.id)?.clone();
    check_unlocked(&s.doc, &[p.id], false)?;
    if matches!(spec.flow, Flow::Path { .. }) || spec.warp.is_some() {
        return Err(invalid(
            "najpierw odłącz tekst od ścieżki i usuń wypaczenie",
        ));
    }
    let lib = lock(&s.fonts).library(&s.doc);
    let laid = bc_text::layout(&lib, &spec, None).map_err(text_err)?;
    let base = s.doc.find(p.id).expect("sprawdzony").clone();
    let mut new = Vec::new();
    for l in laid.lines.iter().filter(|l| !l.text.trim().is_empty()) {
        let t = TextSpec {
            runs: spec.slice(l.start, l.end),
            align: Align::Left,
            flow: Flow::Point,
            ..spec.clone()
        };
        let d = bc_text::layout(&lib, &t, None).map_err(text_err)?;
        let mut o = base.clone();
        o.id = s.doc.alloc_id();
        o.transform = (base.affine() * Affine::translate((l.x, l.y))).as_coeffs();
        o.kind = Kind::Text {
            spec: Box::new(t),
            d: d.path.to_svg(),
        };
        new.push(o);
    }
    let ids: Vec<ObjectId> = new.iter().map(|o| o.id).collect();
    let place = crate::edit::place_of(&s.doc, &[p.id]);
    s.doc.remove(p.id)?;
    crate::edit::insert_objects(&mut s.doc, place, new);
    if base.data.is_some() {
        for id in &ids {
            relayout(&mut s.doc, &lib, now, *id)?;
        }
    }
    s.selection = ids.clone();
    ok(IdsResult { ids })
}

// ---------- text.on_path ----------

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct OnPathParams {
    id: ObjectId,
    /// Ścieżka; null odłącza tekst.
    path_id: Option<ObjectId>,
    /// Odstęp od początku ścieżki, mm; brak = bez zmian.
    #[serde(default)]
    offset: Option<f64>,
    /// Druga strona ścieżki; brak = bez zmian.
    #[serde(default)]
    flip: Option<bool>,
}

fn text_on_path(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let now = s.now();
    let p: OnPathParams = parse(p)?;
    let mut spec = spec_of(&s.doc, p.id)?.clone();
    check_unlocked(&s.doc, &[p.id], false)?;
    let (off, side) = match spec.flow {
        Flow::Path { offset, flip, .. } => (offset, flip),
        _ => (0.0, false),
    };
    spec.flow = match p.path_id {
        None => Flow::Point,
        Some(object) => {
            shape_for(&s.doc, p.id, object)?;
            Flow::Path {
                object,
                offset: finite("offset", p.offset.unwrap_or(off))?,
                flip: p.flip.unwrap_or(side),
            }
        }
    };
    let lib = lock(&s.fonts).library(&s.doc);
    set_spec(&mut s.doc, p.id, spec);
    let laid = relayout(&mut s.doc, &lib, now, p.id)?;
    ensure_in_range(&s.doc, &[p.id])?;
    result(p.id, laid)
}

// ---------- text.warp ----------

#[derive(Deserialize, JsonSchema, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum Preset {
    /// Łuk: oba brzegi wygięte w tę samą stronę.
    Arc,
    /// Wybrzuszenie: środek wyższy (ujemne amount: niższy).
    Bulge,
    /// Pełna fala na obu brzegach.
    Wave,
    /// Fala rosnąca ku końcowi, jak flaga na wietrze.
    Flag,
    /// Zwężenie ku końcowi.
    Cone,
}

fn d_amount() -> f64 {
    50.0
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct WarpParams {
    id: ObjectId,
    /// Zamknięty kształt, który tekst ma wypełnić; null bez preset usuwa wypaczenie. Kształt zostaje w projekcie.
    #[serde(default)]
    shape_id: Option<ObjectId>,
    /// Gotowy kształt zamiast shape_id.
    #[serde(default)]
    preset: Option<Preset>,
    /// Siła gotowego kształtu, od -100 do 100.
    #[serde(default = "d_amount")]
    amount: f64,
}

/// Gotowy kształt rozpięty na prostokącie tekstu.
fn preset_shape(p: Preset, amount: f64, b: bc_geom::Rect) -> BezPath {
    use std::f64::consts::TAU;
    const N: usize = 96;
    let (h, a) = (b.height(), amount / 100.0);
    // przesunięcie dolnego i górnego brzegu w położeniu t (0–1)
    let edge = |t: f64| -> (f64, f64) {
        let hump = 4.0 * t * (1.0 - t);
        match p {
            Preset::Arc => (a * h * hump, a * h * hump),
            Preset::Bulge => (-0.45 * a * h * hump, 0.45 * a * h * hump),
            Preset::Wave => {
                let v = 0.5 * a * h * (TAU * t).sin();
                (v, v)
            }
            Preset::Flag => {
                let v = 0.6 * a * h * t * (TAU * t).sin();
                (v, v)
            }
            Preset::Cone => {
                let k = if a >= 0.0 { t } else { 1.0 - t };
                (0.45 * a.abs() * h * k, -0.45 * a.abs() * h * k)
            }
        }
    };
    let at = |i: usize, top: bool| {
        let t = i as f64 / N as f64;
        let (lo, hi) = edge(t);
        let y = if top { b.y1 + hi } else { b.y0 + lo };
        Point::new(b.x0 + t * b.width(), y)
    };
    let pts: Vec<Point> = (0..=N)
        .map(|i| at(i, false))
        .chain((0..=N).rev().map(|i| at(i, true)))
        .collect();
    bc_geom::polyline_path(&pts, true)
}

fn text_warp(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let now = s.now();
    let p: WarpParams = parse(p)?;
    let mut spec = spec_of(&s.doc, p.id)?.clone();
    check_unlocked(&s.doc, &[p.id], false)?;
    if !(-100.0..=100.0).contains(&p.amount) {
        return Err(invalid("amount: od -100 do 100"));
    }
    let lib = lock(&s.fonts).library(&s.doc);
    let shape = match (p.shape_id, p.preset) {
        (Some(_), Some(_)) => return Err(invalid("podaj shape_id albo preset, nie oba")),
        (None, None) => None,
        (Some(o), None) => Some(shape_for(&s.doc, p.id, o)?),
        (None, Some(k)) => {
            spec.warp = None;
            set_spec(&mut s.doc, p.id, spec.clone());
            let plain = relayout(&mut s.doc, &lib, now, p.id)?;
            let b = bc_geom::bbox(&plain.path)
                .filter(|b| b.width() > 1e-6 && b.height() > 1e-6)
                .ok_or_else(|| invalid("tekst nie ma konturów do wypaczenia"))?;
            Some(preset_shape(k, p.amount, b))
        }
    };
    spec.warp = shape.map(|d| Warp { shape: d.to_svg() });
    set_spec(&mut s.doc, p.id, spec);
    let laid = relayout(&mut s.doc, &lib, now, p.id)?;
    ensure_in_range(&s.doc, &[p.id])?;
    result(p.id, laid)
}

// ---------- pisownia ----------

#[derive(Serialize, JsonSchema)]
struct SpellError {
    word: String,
    /// Pierwszy znak słowa.
    start: usize,
    /// Znak za słowem.
    end: usize,
    suggestions: Vec<String>,
}

#[derive(Serialize, JsonSchema)]
struct SpellResult {
    errors: Vec<SpellError>,
}

fn text_spell(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: IdParams = parse(p)?;
    let text = spec_of(&s.doc, p.id)?.plain();
    let sp = lock(&s.fonts).speller()?;
    ok(SpellResult {
        errors: sp
            .check(&text)
            .into_iter()
            .map(|e| SpellError {
                word: e.word,
                start: e.start,
                end: e.end,
                suggestions: e.suggestions,
            })
            .collect(),
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct DictParams {
    /// Folder ze słownikami Hunspell (pary .aff i .dic); null usuwa wybór.
    #[serde(default, deserialize_with = "some")]
    folder: Option<Option<String>>,
    /// Języki do sprawdzania, np. ["pl_PL", "en_US"].
    #[serde(default)]
    languages: Option<Vec<String>>,
    /// Dodaj słowo do własnego słownika.
    #[serde(default)]
    add_word: Option<String>,
    /// Usuń słowo z własnego słownika.
    #[serde(default)]
    remove_word: Option<String>,
}

#[derive(Serialize, JsonSchema)]
struct DictResult {
    folder: Option<String>,
    /// Języki znalezione w folderze.
    available: Vec<String>,
    languages: Vec<String>,
    /// Własne słowa.
    words: Vec<String>,
}

fn text_dictionaries(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: DictParams = parse(p)?;
    let mut f = lock(&s.fonts);
    let folder = match &p.folder {
        Some(v) => v.clone(),
        None => f.prefs().dictionaries.clone(),
    };
    let available = match &folder {
        Some(d) => Speller::languages(std::path::Path::new(d)).map_err(text_err)?,
        None => Vec::new(),
    };
    let mut languages = f.prefs().languages.clone();
    if let Some(l) = p.languages {
        if let Some(bad) = l.iter().find(|l| !available.contains(l)) {
            return Err(invalid(format!(
                "languages: w folderze nie ma słownika {bad}"
            )));
        }
        languages = l;
    }
    languages.retain(|l| available.contains(l));
    // jedyny słownik w folderze nie wymaga wyboru
    if languages.is_empty() && p.folder.is_some() && available.len() == 1 {
        languages = available.clone();
    }
    let mut words = f.prefs().words.clone();
    if let Some(w) = &p.add_word {
        let w = w.trim();
        if w.is_empty() || w.chars().count() > 100 || w.contains(char::is_whitespace) {
            return Err(invalid("add_word: jedno słowo"));
        }
        words.insert(w.to_lowercase());
    }
    if let Some(w) = &p.remove_word {
        words.remove(&w.trim().to_lowercase());
    }
    let old = f.prefs();
    if old.dictionaries != folder || old.languages != languages || old.words != words {
        let e = f.edit();
        e.dictionaries = folder.clone();
        e.languages = languages.clone();
        e.words = words.clone();
        f.forget_speller();
    }
    ok(DictResult {
        folder,
        available,
        languages,
        words: words.into_iter().collect(),
    })
}

// ---------- fonty ----------

#[derive(Deserialize, Serialize, JsonSchema, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
enum KindName {
    /// Obrysy liter.
    Outline,
    /// Kreski: laser prowadzi jedną linię.
    Stroke,
}

#[derive(Serialize, JsonSchema, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum SourceName {
    User,
    Embedded,
    System,
    Builtin,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ListParams {
    /// Słowa z nazwy rodziny i stylu.
    #[serde(default)]
    query: Option<String>,
    /// Tylko ulubione.
    #[serde(default)]
    favorites: bool,
    /// Tylko ukryte (zwykle są pomijane).
    #[serde(default)]
    hidden: bool,
    #[serde(default)]
    category: Option<String>,
    #[serde(default)]
    kind: Option<KindName>,
}

#[derive(Serialize, JsonSchema)]
struct FontInfo {
    family: String,
    style: String,
    kind: KindName,
    source: SourceName,
    favorite: bool,
    hidden: bool,
    categories: Vec<String>,
}

#[derive(Serialize, JsonSchema)]
struct ListResult {
    fonts: Vec<FontInfo>,
    /// Wszystkie kategorie użytkownika.
    categories: Vec<String>,
    /// Ostatnio użyte rodziny, od najnowszej.
    recent: Vec<String>,
}

fn font_list(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: ListParams = parse(p)?;
    let mut f = lock(&s.fonts);
    let mut faces = f.library(&s.doc).faces();
    // ten sam krój z kilku miejsc jest na liście raz
    faces.sort_by_cached_key(|x| {
        (
            x.family.to_lowercase(),
            x.style != "Regular",
            x.style.clone(),
        )
    });
    faces.sort_by(|a, b| {
        (
            a.family.to_lowercase(),
            a.style != "Regular",
            &a.style,
            a.source,
        )
            .cmp(&(
                b.family.to_lowercase(),
                b.style != "Regular",
                &b.style,
                b.source,
            ))
    });
    faces.dedup_by(|a, b| a.family == b.family && a.style == b.style);
    let q = f.prefs();
    let words: Vec<String> = p
        .query
        .iter()
        .flat_map(|v| v.split_whitespace())
        .map(str::to_lowercase)
        .collect();
    let fonts = faces
        .into_iter()
        .map(|x| FontInfo {
            kind: match x.kind {
                FontKind::Outline => KindName::Outline,
                FontKind::Stroke => KindName::Stroke,
            },
            source: match x.source {
                FontSource::User => SourceName::User,
                FontSource::Embedded => SourceName::Embedded,
                FontSource::System => SourceName::System,
                FontSource::BuiltIn => SourceName::Builtin,
            },
            favorite: q.favorites.contains(&x.family),
            hidden: q.hidden.contains(&x.family),
            categories: q
                .categories
                .get(&x.family)
                .map(|c| c.iter().cloned().collect())
                .unwrap_or_default(),
            family: x.family,
            style: x.style,
        })
        .filter(|x| {
            let name = format!("{} {}", x.family, x.style).to_lowercase();
            words.iter().all(|w| name.contains(w))
                && (!p.favorites || x.favorite)
                && x.hidden == p.hidden
                && p.category.as_ref().is_none_or(|c| x.categories.contains(c))
                && p.kind.is_none_or(|k| k == x.kind)
        })
        .collect();
    let mut categories: Vec<String> = q.categories.values().flatten().cloned().collect();
    categories.sort();
    categories.dedup();
    ok(ListResult {
        fonts,
        categories,
        recent: q.recent.clone(),
    })
}

/// Najwięcej próbek w jednym poleceniu.
const MAX_SAMPLES: usize = 100;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SampleParams {
    /// Kroje do narysowania (najwyżej 100).
    fonts: Vec<FontRef>,
    /// Tekst próbki; brak = nazwa rodziny.
    #[serde(default)]
    text: Option<String>,
}

#[derive(Serialize, JsonSchema)]
struct Sample {
    family: String,
    style: String,
    /// Kontury w składni SVG: wielka litera ma 10 jednostek, oś Y w górę. Pusty = font nie ma tych znaków.
    d: String,
    width: f64,
    /// Cechy OpenType do pola features.
    features: Vec<String>,
}

#[derive(Serialize, JsonSchema)]
struct SampleResult {
    samples: Vec<Sample>,
}

fn font_sample(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: SampleParams = parse(p)?;
    if p.fonts.len() > MAX_SAMPLES || p.text.as_ref().is_some_and(|t| t.chars().count() > 200) {
        return Err(invalid(format!(
            "najwyżej {MAX_SAMPLES} krojów i 200 znaków próbki"
        )));
    }
    let lib = lock(&s.fonts).library(&s.doc);
    let samples = p
        .fonts
        .into_iter()
        .map(|f| {
            let spec = TextSpec {
                runs: vec![Run {
                    text: p.text.clone().unwrap_or_else(|| f.family.clone()),
                    font: f.clone(),
                    ..Run::default()
                }],
                ..TextSpec::default()
            };
            // uszkodzony font w systemie nie może zablokować całej listy
            let l = bc_text::layout(&lib, &spec, None).unwrap_or_default();
            Sample {
                d: l.path.to_svg(),
                width: l.lines.first().map_or(0.0, |l| l.width),
                features: lib.features(&f),
                family: f.family,
                style: f.style,
            }
        })
        .collect();
    ok(SampleResult { samples })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct MarkParams {
    family: String,
    #[serde(default)]
    favorite: Option<bool>,
    /// Ukryty font znika z listy; teksty, które go używają, działają dalej.
    #[serde(default)]
    hidden: Option<bool>,
    /// Wszystkie kategorie rodziny (zastępuje poprzednie).
    #[serde(default)]
    categories: Option<Vec<String>>,
}

#[derive(Serialize, JsonSchema)]
struct MarkResult {
    family: String,
    favorite: bool,
    hidden: bool,
    categories: Vec<String>,
}

fn font_mark(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: MarkParams = parse(p)?;
    let mut f = lock(&s.fonts);
    let q = f.prefs();
    let marked = q.favorites.contains(&p.family)
        || q.hidden.contains(&p.family)
        || q.categories.contains_key(&p.family);
    if !marked && f.library(&s.doc).styles(&p.family).is_empty() {
        return Err(CmdError::new(
            "not_found",
            format!("nie ma fontu „{}” (font.list)", p.family),
        ));
    }
    let categories: Option<std::collections::BTreeSet<String>> = p.categories.map(|c| {
        c.iter()
            .map(|c| c.trim().chars().take(60).collect::<String>())
            .filter(|c| !c.is_empty())
            .collect()
    });
    let q = f.edit();
    let set = |on: Option<bool>, list: &mut std::collections::BTreeSet<String>| match on {
        Some(true) => {
            list.insert(p.family.clone());
        }
        Some(false) => {
            list.remove(&p.family);
        }
        None => {}
    };
    set(p.favorite, &mut q.favorites);
    set(p.hidden, &mut q.hidden);
    match categories {
        Some(c) if c.is_empty() => {
            q.categories.remove(&p.family);
        }
        Some(c) => {
            q.categories.insert(p.family.clone(), c);
        }
        None => {}
    }
    ok(MarkResult {
        favorite: q.favorites.contains(&p.family),
        hidden: q.hidden.contains(&p.family),
        categories: q
            .categories
            .get(&p.family)
            .map(|c| c.iter().cloned().collect())
            .unwrap_or_default(),
        family: p.family,
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct FolderParams {
    /// Dodaj folder z fontami TTF, OTF, SHX albo SVG (razem z podfolderami).
    #[serde(default)]
    add: Option<String>,
    /// Usuń folder z listy; pliki na dysku zostają.
    #[serde(default)]
    remove: Option<String>,
}

#[derive(Serialize, JsonSchema)]
struct FolderResult {
    folders: Vec<String>,
    /// Pliki, których nie dało się odczytać.
    problems: Vec<FontProblem>,
}

fn font_folders(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: FolderParams = parse(p)?;
    let mut f = lock(&s.fonts);
    if let Some(d) = &p.add {
        std::fs::read_dir(d).map_err(|e| invalid(format!("folder {d}: {e}")))?;
        if !f.prefs().folders.contains(d) {
            f.edit().folders.push(d.clone());
            f.forget();
        }
    }
    if let Some(d) = &p.remove {
        if !f.prefs().folders.contains(d) {
            return Err(invalid(format!("folderu {d} nie ma na liście")));
        }
        f.edit().folders.retain(|x| x != d);
        f.forget();
    }
    f.library(&s.doc);
    ok(FolderResult {
        folders: f.prefs().folders.clone(),
        problems: f.problems.clone(),
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct EmbedParams {
    /// true zapisuje fonty tekstów w pliku projektu, false je usuwa.
    on: bool,
}

#[derive(Serialize, JsonSchema)]
struct EmbedResult {
    embedded: Vec<String>,
    /// Fonty, których nie wolno albo nie da się osadzić, z powodem.
    refused: Vec<String>,
}

fn font_embed(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: EmbedParams = parse(p)?;
    let lib = lock(&s.fonts).library(&s.doc);
    let mut fonts = std::collections::BTreeMap::new();
    let (mut embedded, mut refused) = (Vec::new(), Vec::new());
    if p.on {
        for f in s.doc.used_fonts() {
            if lib
                .find(&f)
                .is_some_and(|i| i.source == FontSource::BuiltIn)
            {
                continue;
            }
            match lib.embeddable(&f) {
                Ok((name, data)) => {
                    fonts.insert(name, data);
                    embedded.push(f.to_string());
                }
                Err(e) => refused.push(e.to_string()),
            }
        }
    }
    s.doc.fonts = fonts;
    ok(EmbedResult { embedded, refused })
}

// ---------- import ----------

/// Układa teksty wczytane z pliku (bez konturów). Brakujący font zastępuje wbudowany
/// jednokreskowy; zwraca ostrzeżenia.
pub(crate) fn lay_imported(s: &mut Session, ids: &[ObjectId]) -> Result<Vec<String>, CmdError> {
    let now = s.now();
    let mut todo = Vec::new();
    for id in ids {
        for o in s.doc.find(*id).into_iter() {
            o.visit(&mut |o: &Object| {
                if matches!(&o.kind, Kind::Text { d, .. } if d.is_empty()) {
                    todo.push(o.id);
                }
            });
        }
    }
    if todo.is_empty() {
        return Ok(Vec::new());
    }
    let lib = lock(&s.fonts).library(&s.doc);
    let faces = lib.faces();
    let mut replaced = std::collections::BTreeSet::new();
    let mut absent = std::collections::BTreeSet::new();
    for id in todo {
        let mut spec = spec_of(&s.doc, id)?.clone();
        for r in &mut spec.runs {
            let want = r.font.family.to_lowercase();
            let found = faces
                .iter()
                .filter(|f| f.family.to_lowercase() == want)
                .min_by_key(|f| f.style != r.font.style);
            r.font = match found {
                Some(f) => f.font(),
                None => {
                    replaced.insert(r.font.family.clone());
                    FontRef::default()
                }
            };
        }
        set_spec(&mut s.doc, id, spec);
        absent.extend(relayout(&mut s.doc, &lib, now, id)?.missing);
    }
    let mut out = Vec::new();
    if !replaced.is_empty() {
        let v: Vec<String> = replaced.into_iter().collect();
        out.push(format!(
            "brak fontów {} — tekst ma font {}",
            v.join(", "),
            FontRef::default().family
        ));
    }
    if !absent.is_empty() {
        out.push(format!(
            "font nie ma znaków: {}",
            absent.into_iter().collect::<String>()
        ));
    }
    Ok(out)
}

pub(crate) fn register_all(r: &mut Registry) {
    use SafetyTier::*;
    add::<AddParams, TextResult>(r, "text.add", "Dodaj tekst", "Dodaje tekst, który można dalej edytować: w punkcie, w ramce z zawijaniem albo na ścieżce. Rozmiar to wysokość wielkiej litery w mm. Bez podanego fontu używa jednokreskowego Hershey Sans.", Design, true, &["REQ-02-012", "REQ-02-013", "REQ-02-014", "REQ-02-015", "REQ-05-001", "REQ-05-012", "REQ-15-033"], text_add);
    add::<SetParams, TextResult>(r, "text.set", "Zmień tekst", "Zmienia treść, font, rozmiar, wyrównanie, odstępy i inne ustawienia tekstu; range ogranicza font i rozmiar do części liter.", Design, true, &["REQ-05-012", "REQ-05-013", "REQ-05-014", "REQ-05-015", "REQ-05-016", "REQ-05-017", "REQ-05-018", "REQ-05-019", "REQ-05-020", "REQ-05-022", "REQ-05-023", "REQ-05-024"], text_set);
    add::<LayoutParams, LayoutResult>(
        r,
        "text.layout",
        "Podgląd tekstu",
        "Układa tekst bez zmiany projektu: kontury i miejsca kursora.",
        Read,
        false,
        &["REQ-05-012"],
        text_layout,
    );
    add::<IdParams, InfoResult>(
        r,
        "text.info",
        "Opis tekstu",
        "Treść, style i brakujące fonty tekstu.",
        Read,
        false,
        &["REQ-02-012"],
        text_info,
    );
    add::<IdParams, IdsResult>(r, "text.lines", "Rozbij na wiersze", "Zamienia tekst na osobny tekst dla każdego wiersza, w tych samych miejscach. Wiersze wyjustowane wracają do zwykłych odstępów.", Design, true, &["REQ-05-021"], text_lines);
    add::<OnPathParams, TextResult>(
        r,
        "text.on_path",
        "Tekst na ścieżce",
        "Układa tekst wzdłuż ścieżki; tekst idzie za jej zmianami. path_id=null odłącza tekst.",
        Design,
        true,
        &["REQ-02-013", "REQ-04-079"],
        text_on_path,
    );
    add::<WarpParams, TextResult>(r, "text.warp", "Wypaczenie tekstu", "Wypełnia tekstem zamknięty kształt albo gotowy łuk, wybrzuszenie, falę, flagę lub stożek. Tekst zostaje edytowalny.", Design, true, &["REQ-04-049"], text_warp);
    add::<IdParams, SpellResult>(
        r,
        "text.spell",
        "Sprawdź pisownię",
        "Słowa spoza słowników wskazanych przez użytkownika, z podpowiedziami.",
        Read,
        false,
        &["REQ-05-025"],
        text_spell,
    );
    add::<DictParams, DictResult>(r, "text.dictionaries", "Słowniki", "Folder ze słownikami Hunspell, wybrane języki i własne słowa. Bez parametrów podaje bieżące ustawienia.", Config, false, &["REQ-05-025"], text_dictionaries);
    add::<ListParams, ListResult>(r, "font.list", "Fonty", "Lista fontów systemowych, z folderów użytkownika, osadzonych i wbudowanych, z wyszukiwaniem, ulubionymi, kategoriami i ostatnio użytymi.", Read, false, &["REQ-05-002", "REQ-05-007", "REQ-05-008", "REQ-05-009", "REQ-05-010", "REQ-05-011"], font_list);
    add::<SampleParams, SampleResult>(
        r,
        "font.sample",
        "Próbki fontów",
        "Kontury próbek tekstu w podanych krojach i ich cechy OpenType.",
        Read,
        false,
        &["REQ-05-006"],
        font_sample,
    );
    add::<MarkParams, MarkResult>(
        r,
        "font.mark",
        "Oznacz font",
        "Dodaje rodzinę do ulubionych, ukrywa ją albo ustawia jej kategorie.",
        Config,
        false,
        &["REQ-05-008", "REQ-05-009", "REQ-05-010"],
        font_mark,
    );
    add::<FolderParams, FolderResult>(
        r,
        "font.folders",
        "Foldery fontów",
        "Dodaje albo usuwa foldery z fontami TTF, OTF, SHX i SVG. Bez parametrów podaje listę.",
        Config,
        false,
        &["REQ-05-002", "REQ-05-004", "REQ-05-005"],
        font_folders,
    );
    add::<EmbedParams, EmbedResult>(r, "font.embed", "Osadź fonty", "Zapisuje fonty tekstów w pliku projektu, żeby dało się je edytować na innym komputerze. Pomija fonty, których licencja na to nie pozwala.", Design, true, &["REQ-02-049"], font_embed);
}
