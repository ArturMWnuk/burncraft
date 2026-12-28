//! Import i eksport PDF oraz import plików .ai zapisanych jako zgodne z PDF (ADR 0021 §1, §2).

mod color;
mod export;
mod font;
mod image;

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

use bc_doc::text::{FontRef, Run, TextSpec};
use bc_doc::{ImageMask, ImageSettings, Kind};
use bc_geom::ops::{self, BoolOp};
use bc_geom::{Affine, BezPath, PathEl, Point, Rect, Shape};
use lopdf::content::Content;
use lopdf::{Dictionary, Document, LoadOptions, Object, ObjectId, Stream};

use color::Space;
pub use export::export;
use font::{Font, Glyph};

use crate::{hex, ImportOptions, Imported, IoError, Item, LayerKey};

const MM: f64 = 25.4 / 72.0;
/// Limit rozpakowanych danych jednego strumienia.
const MAX_STREAM: usize = 256 << 20;
/// Najwięcej poleceń strony razem z zagnieżdżonymi rysunkami.
const MAX_OPS: usize = 5_000_000;
/// Najwięcej odcinków wszystkich ścieżek.
const MAX_ELEMENTS: usize = 10_000_000;
/// Najwięcej danych obrazów (PNG) z jednej strony.
const MAX_IMAGES: usize = 512 << 20;
const MAX_ITEMS: usize = 200_000;
const MAX_DEPTH: u8 = 12;
const MAX_STATES: usize = 512;
/// Ścieżka o większej liczbie odcinków nie jest przycinana dokładnie.
const MAX_CLIP: usize = 20_000;

/// Czy zawartość to PDF (nagłówek w pierwszym kilobajcie).
pub fn sniff(data: &[u8]) -> bool {
    data[..data.len().min(1024)]
        .windows(5)
        .any(|w| w == b"%PDF-")
}

#[derive(Clone)]
struct Paint {
    space: Rc<Space>,
    rgb: [u8; 3],
    alpha: f64,
}

impl Paint {
    fn set(&mut self, space: Space, c: &[f64]) {
        self.rgb = space.rgb(c);
        self.space = Rc::new(space);
    }
}

#[derive(Clone)]
struct State<'a> {
    ctm: Affine,
    fill: Paint,
    stroke: Paint,
    clip: Option<Rc<Clip>>,
    font: Option<Rc<RefCell<Font<'a>>>>,
    size: f64,
    char_space: f64,
    word_space: f64,
    scale: f64,
    leading: f64,
    rise: f64,
    render: i64,
}

struct Clip {
    path: BezPath,
    bounds: Rect,
    /// Prostokąt o bokach równoległych do osi.
    rect: bool,
}

/// Wypełnienie i przycinanie zamykają każdą część ścieżki; same punkty `m` znikają.
fn closed(p: &BezPath) -> BezPath {
    let mut out = BezPath::new();
    let mut start = None;
    let mut open = false;
    for e in p.elements() {
        match e {
            PathEl::MoveTo(m) => {
                if open {
                    out.close_path();
                }
                (start, open) = (Some(*m), false);
            }
            PathEl::ClosePath => {
                if open {
                    out.close_path();
                }
                open = false;
            }
            e => {
                if !open {
                    // po `h` rysowanie idzie dalej od początku części
                    out.extend(start.map(PathEl::MoveTo));
                    open = true;
                }
                out.push(*e);
            }
        }
    }
    if open {
        out.close_path();
    }
    out
}

impl Clip {
    fn new(path: BezPath) -> Clip {
        let path = closed(&path);
        let bounds = bc_geom::bbox(&path).unwrap_or(Rect::ZERO);
        let rect = path.elements().len() <= 6
            && path.elements().iter().all(|e| match e {
                PathEl::MoveTo(p) | PathEl::LineTo(p) => {
                    let on = |v: f64, a: f64, b: f64| (v - a).abs() < 1e-6 || (v - b).abs() < 1e-6;
                    on(p.x, bounds.x0, bounds.x1) && on(p.y, bounds.y0, bounds.y1)
                }
                PathEl::ClosePath => true,
                _ => false,
            })
            && (path.area().abs() - bounds.area()).abs() <= 1e-6 * bounds.area().max(1.0);
        Clip { path, bounds, rect }
    }
}

enum Fit {
    Inside,
    Outside,
    Partly,
}

fn covers(a: Rect, b: Rect) -> bool {
    const E: f64 = 1e-4;
    a.x0 <= b.x0 + E && a.y0 <= b.y0 + E && a.x1 >= b.x1 - E && a.y1 >= b.y1 - E
}

fn apart(a: Rect, b: Rect) -> bool {
    a.x1 < b.x0 || b.x1 < a.x0 || a.y1 < b.y0 || b.y1 < a.y0
}

fn fit(clip: &Clip, b: Rect) -> Fit {
    if clip.bounds.area() == 0.0 || apart(clip.bounds, b) {
        return Fit::Outside;
    }
    if clip.rect {
        return if covers(clip.bounds, b) {
            Fit::Inside
        } else {
            Fit::Partly
        };
    }
    if clip.path.elements().len() > MAX_CLIP || !covers(clip.bounds, b) {
        return Fit::Partly;
    }
    // przycięcie dowolnym kształtem: czy poza nim zostaje coś z ramki
    let frame = [b.to_path(0.01)];
    match ops::boolean(&frame, std::slice::from_ref(&clip.path), BoolOp::Difference) {
        Ok(rest) if ops::area(&rest).abs() < 1e-3 => Fit::Inside,
        _ => Fit::Partly,
    }
}

/// Warstwa bieżącej treści oznaczonej: nazwa i czy jest ukryta.
#[derive(Clone, Default)]
struct Mark {
    layer: Option<String>,
    hidden: bool,
}

struct Interp<'a> {
    doc: &'a Document,
    out: Imported,
    /// Ukryte warstwy pliku.
    hidden: HashSet<ObjectId>,
    marks: Vec<Mark>,
    fonts: HashMap<ObjectId, Rc<RefCell<Font<'a>>>>,
    ops: usize,
    elements: usize,
    image_bytes: usize,
    full: bool,
    ignore_text: bool,
    warn: BTreeMap<Notice, usize>,
    names: std::collections::BTreeSet<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Notice {
    Clipped,
    Pattern,
    Shading,
    Filter,
    BrokenImage,
    SoftMask,
    Text,
    NoText,
    Layers,
}

fn op_num(o: &Object) -> Option<f64> {
    o.as_float_f64()
        .ok()
        .filter(|v| v.is_finite() && v.abs() <= crate::RAW_LIMIT)
}

fn matrix(doc: &Document, d: &Dictionary) -> Affine {
    let m = d
        .get(b"Matrix")
        .map(|o| color::nums(doc, o))
        .unwrap_or_default();
    <[f64; 6]>::try_from(m).map_or(Affine::IDENTITY, Affine::new)
}

/// Pole strony, także odziedziczone po węzłach drzewa stron.
fn inherited<'a>(doc: &'a Document, page: &'a Dictionary, key: &[u8]) -> Option<&'a Object> {
    let mut d = page;
    for _ in 0..64 {
        if let Ok(o) = d.get_deref(key, doc) {
            return Some(o);
        }
        d = d.get_deref(b"Parent", doc).ok()?.as_dict().ok()?;
    }
    None
}

fn hidden_layers(doc: &Document) -> HashSet<ObjectId> {
    let refs = |d: &Dictionary, k: &[u8]| -> Vec<ObjectId> {
        match d.get_deref(k, doc) {
            Ok(Object::Array(a)) => a.iter().filter_map(|o| o.as_reference().ok()).collect(),
            _ => Vec::new(),
        }
    };
    let find = || {
        let p = doc.catalog().ok()?.get_deref(b"OCProperties", doc).ok()?;
        let p = p.as_dict().ok()?;
        let d = p.get_deref(b"D", doc).ok()?.as_dict().ok()?;
        let mut off: HashSet<ObjectId> = HashSet::new();
        if matches!(
            d.get_deref(b"BaseState", doc).and_then(Object::as_name),
            Ok(b"OFF")
        ) {
            off.extend(refs(p, b"OCGs"));
        }
        for r in refs(d, b"ON") {
            off.remove(&r);
        }
        off.extend(refs(d, b"OFF"));
        Some(off)
    };
    find().unwrap_or_default()
}

fn broken(e: impl std::fmt::Display) -> IoError {
    IoError::Parse(format!("PDF: {e}"))
}

/// Odczyt pliku; także zaszyfrowanego pustym hasłem.
fn open(data: &[u8]) -> Result<Document, IoError> {
    if !sniff(data) {
        if data.starts_with(b"%!PS") || data.starts_with(&[0xC5, 0xD0, 0xD3, 0xC6]) {
            return Err(IoError::Unsupported(
                "plik PostScript (stary format AI albo EPS) — zapisz go w programie graficznym jako PDF albo AI z włączoną zgodnością PDF".into(),
            ));
        }
        return Err(IoError::Parse("to nie jest plik PDF".into()));
    }
    let options = LoadOptions {
        max_decompressed_size: Some(MAX_STREAM),
        ..Default::default()
    };
    let locked = || IoError::Unsupported("PDF chroniony hasłem — zapisz kopię bez hasła".into());
    let mut doc = Document::load_mem_with_options(data, options).map_err(|e| {
        let m = e.to_string();
        if m.to_lowercase().contains("password") {
            locked()
        } else {
            broken(m)
        }
    })?;
    if doc.is_encrypted() && doc.decrypt("").is_err() {
        return Err(locked());
    }
    Ok(doc)
}

/// Liczba stron, najwyżej 100 000.
pub fn page_count(data: &[u8]) -> Result<usize, IoError> {
    Ok(open(data)?.page_iter().take(100_000).count())
}

pub fn import(data: &[u8], opt: &ImportOptions) -> Result<Imported, IoError> {
    let doc = open(data)?;
    let mut pages = doc.page_iter();
    let want = opt.page.unwrap_or(1).max(1) as usize;
    let mut count = 0usize;
    let mut id = None;
    for p in pages.by_ref().take(100_000) {
        count += 1;
        if count == want {
            id = Some(p);
        }
    }
    drop(pages);
    let Some(id) = id else {
        return Err(IoError::Parse(if count == 0 {
            "PDF nie ma stron".into()
        } else {
            format!("PDF ma {count} stron — nie ma strony {want}")
        }));
    };
    let page = doc.get_dictionary(id).map_err(broken)?;
    let view = view(&doc, page);
    let res = inherited(&doc, page, b"Resources").and_then(|o| o.as_dict().ok());
    let content = doc
        .get_page_content_with_limit(id, MAX_STREAM)
        .map_err(broken)?;
    let black = Paint {
        space: Rc::new(Space::Gray),
        rgb: [0; 3],
        alpha: 1.0,
    };
    let state = State {
        ctm: view.0,
        fill: black.clone(),
        stroke: black,
        clip: Some(Rc::new(Clip::new(view.1.to_path(0.01)))),
        font: None,
        size: 0.0,
        char_space: 0.0,
        word_space: 0.0,
        scale: 1.0,
        leading: 0.0,
        rise: 0.0,
        render: 0,
    };
    let mut it = Interp {
        doc: &doc,
        out: Imported::default(),
        hidden: hidden_layers(&doc),
        marks: Vec::new(),
        fonts: HashMap::new(),
        ops: 0,
        elements: 0,
        image_bytes: 0,
        full: false,
        ignore_text: opt.ignore_text,
        warn: BTreeMap::new(),
        names: Default::default(),
    };
    it.run(&content, res, state, 0);
    let mut out = it.finish();
    crate::retain_in_range(&mut out);
    if opt.page.is_none() && count > 1 {
        out.warnings.insert(
            0,
            format!("PDF ma {count} stron — wczytano pierwszą, inną wybiera parametr page"),
        );
    }
    if out.items.is_empty() {
        out.warnings
            .push("strona PDF nie ma kształtów ani obrazów do wczytania".into());
    }
    Ok(out)
}

/// Przejście z układu strony do mm (lewy dolny róg widocznej strony = 0, 0) i ramka strony.
fn view(doc: &Document, page: &Dictionary) -> (Affine, Rect) {
    let rect = |k: &[u8]| {
        let v = color::nums(doc, inherited(doc, page, k)?);
        let v = <[f64; 4]>::try_from(v).ok()?;
        let r = Rect::new(v[0], v[1], v[2], v[3]).abs();
        (r.width() > 0.0 && r.height() > 0.0 && v.iter().all(|x| x.abs() <= crate::RAW_LIMIT))
            .then_some(r)
    };
    let media = rect(b"MediaBox").unwrap_or(Rect::new(0.0, 0.0, 612.0, 792.0));
    let r = rect(b"CropBox")
        .map(|c| c.intersect(media))
        .filter(|c| c.area() > 0.0)
        .unwrap_or(media);
    let turn = inherited(doc, page, b"Rotate")
        .and_then(|o| o.as_i64().ok())
        .unwrap_or(0)
        .rem_euclid(360);
    let (w, h) = (r.width(), r.height());
    let (m, w, h) = match turn {
        90 => (Affine::new([0.0, -1.0, 1.0, 0.0, 0.0, w]), h, w),
        180 => (Affine::new([-1.0, 0.0, 0.0, -1.0, w, h]), w, h),
        270 => (Affine::new([0.0, 1.0, -1.0, 0.0, h, 0.0]), h, w),
        _ => (Affine::IDENTITY, w, h),
    };
    let unit = page
        .get_deref(b"UserUnit", doc)
        .ok()
        .and_then(op_num)
        .filter(|u| *u > 0.0)
        .unwrap_or(1.0)
        * MM;
    (
        Affine::scale(unit) * m * Affine::translate((-r.x0, -r.y0)),
        Rect::new(0.0, 0.0, w * unit, h * unit),
    )
}

impl<'a> Interp<'a> {
    fn note(&mut self, n: Notice) {
        *self.warn.entry(n).or_default() += 1;
    }

    fn finish(mut self) -> Imported {
        for (n, k) in &self.warn {
            let m = match n {
                Notice::Clipped => format!("{k} linii wychodzi poza ramkę przycinania — wczytano je w całości"),
                Notice::Pattern => format!("{k} kształtów ma wypełnienie wzorem albo gradientem — wczytano sam kontur"),
                Notice::Shading => format!("pominięto gradienty ({k})"),
                Notice::Filter => format!(
                    "pominięto obrazy ({k}) w nieobsługiwanej kompresji: {}",
                    self.names.iter().cloned().collect::<Vec<_>>().join(", ")
                ),
                Notice::BrokenImage => format!("pominięto uszkodzone albo za duże obrazy ({k})"),
                Notice::SoftMask => "maski przezroczystości grup są pominięte".into(),
                Notice::Text => format!("tekst bez osadzonego fontu ({k}) wczytano jako tekst do edycji — sprawdź jego położenie"),
                Notice::NoText => format!("pominięto tekst, którego nie da się odczytać ({k})"),
                Notice::Layers => "pominięto obiekty z ukrytych warstw pliku".into(),
            };
            self.out.warnings.push(m);
        }
        if self.full {
            self.out
                .warnings
                .push("strona jest za duża — wczytano tylko jej część".into());
        }
        self.out
    }

    fn hidden(&self) -> bool {
        self.marks.iter().any(|m| m.hidden)
    }

    fn layer(&self) -> Option<LayerKey> {
        self.marks
            .iter()
            .rev()
            .find_map(|m| m.layer.clone())
            .map(LayerKey::Name)
    }

    /// Warstwa (OCG) albo zestaw warstw (OCMD).
    fn mark(&self, o: &Object) -> Mark {
        let id = o.as_reference().ok();
        let Ok((_, Object::Dictionary(d))) = self.doc.dereference(o) else {
            return Mark::default();
        };
        if let Ok(g) = d.get(b"OCGs") {
            let list: Vec<&Object> = match self.doc.dereference(g) {
                Ok((_, Object::Array(a))) => a.iter().take(64).collect(),
                _ => vec![g],
            };
            let ids: Vec<ObjectId> = list.iter().filter_map(|o| o.as_reference().ok()).collect();
            // domyślna reguła: widać, gdy włączona jest którakolwiek warstwa
            return Mark {
                layer: ids.first().and_then(|i| self.ocg_name(*i)),
                hidden: !ids.is_empty() && ids.iter().all(|i| self.hidden.contains(i)),
            };
        }
        Mark {
            layer: id.and_then(|i| self.ocg_name(i)),
            hidden: id.is_some_and(|i| self.hidden.contains(&i)),
        }
    }

    fn ocg_name(&self, id: ObjectId) -> Option<String> {
        let o = self
            .doc
            .get_dictionary(id)
            .ok()?
            .get_deref(b"Name", self.doc)
            .ok()?;
        let s: String = lopdf::decode_text_string(o)
            .ok()?
            .chars()
            .filter(|c| !c.is_control())
            .take(100)
            .collect();
        (!s.trim().is_empty()).then(|| s.trim().to_string())
    }

    fn run(&mut self, data: &[u8], res: Option<&'a Dictionary>, first: State<'a>, depth: u8) {
        let mut st = first;
        let mut stack: Vec<State<'a>> = Vec::new();
        let mut path = BezPath::new();
        let mut at = Point::ZERO;
        let mut start = Point::ZERO;
        let mut clip_next = false;
        let (mut tm, mut line) = (Affine::IDENTITY, Affine::IDENTITY);
        let base = self.marks.len();
        for op in Content::decode_iter(data) {
            let Ok(op) = op else { break };
            self.ops += 1;
            if self.ops > MAX_OPS
                || self.elements > MAX_ELEMENTS
                || self.out.items.len() > MAX_ITEMS
            {
                self.full = true;
                break;
            }
            let a = &op.operands;
            let n: Vec<f64> = a.iter().filter_map(op_num).collect();
            let name = || a.last().and_then(|o| o.as_name().ok());
            let entry = |kind: &[u8], key: &[u8]| -> Option<&'a Object> {
                res?.get_deref(kind, self.doc)
                    .ok()?
                    .as_dict()
                    .ok()?
                    .get(key)
                    .ok()
            };
            match (op.operator.as_str(), n.as_slice()) {
                ("q", _) if stack.len() < MAX_STATES => stack.push(st.clone()),
                ("Q", _) => {
                    if let Some(s) = stack.pop() {
                        st = s;
                    }
                }
                ("cm", &[a, b, c, d, e, f]) => st.ctm *= Affine::new([a, b, c, d, e, f]),
                ("gs", _) => {
                    let d = name().and_then(|n| entry(b"ExtGState", n));
                    if let Some(Ok((_, Object::Dictionary(d)))) = d.map(|o| self.doc.dereference(o))
                    {
                        self.ext_state(d, &mut st);
                    }
                }
                // ---- ścieżki
                ("m", &[x, y]) => {
                    (at, start) = (Point::new(x, y), Point::new(x, y));
                    path.move_to(st.ctm * at);
                }
                ("l", &[x, y]) if !path.elements().is_empty() => {
                    at = Point::new(x, y);
                    path.line_to(st.ctm * at);
                }
                ("c", &[a, b, c, d, x, y]) if !path.elements().is_empty() => {
                    at = Point::new(x, y);
                    path.curve_to(
                        st.ctm * Point::new(a, b),
                        st.ctm * Point::new(c, d),
                        st.ctm * at,
                    );
                }
                ("v", &[c, d, x, y]) if !path.elements().is_empty() => {
                    let p = at;
                    at = Point::new(x, y);
                    path.curve_to(st.ctm * p, st.ctm * Point::new(c, d), st.ctm * at);
                }
                ("y", &[a, b, x, y]) if !path.elements().is_empty() => {
                    at = Point::new(x, y);
                    path.curve_to(st.ctm * Point::new(a, b), st.ctm * at, st.ctm * at);
                }
                ("h", _) if !path.elements().is_empty() => {
                    path.close_path();
                    at = start;
                }
                ("re", &[x, y, w, h]) => {
                    (at, start) = (Point::new(x, y), Point::new(x, y));
                    path.move_to(st.ctm * at);
                    for (x, y) in [(x + w, y), (x + w, y + h), (x, y + h)] {
                        path.line_to(st.ctm * Point::new(x, y));
                    }
                    path.close_path();
                }
                ("W" | "W*", _) => clip_next = true,
                (o @ ("S" | "s" | "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" | "n"), _) => {
                    if matches!(o, "s" | "b" | "b*") && !path.elements().is_empty() {
                        path.close_path();
                    }
                    let p = std::mem::take(&mut path);
                    self.elements += p.elements().len();
                    let stroke = matches!(o, "S" | "s" | "B" | "B*" | "b" | "b*");
                    let fill = !stroke && o != "n" || matches!(o, "B" | "B*" | "b" | "b*");
                    if clip_next {
                        if fill || stroke {
                            self.path(p.clone(), &st, fill, stroke);
                        }
                        self.clip(p, &mut st);
                    } else if fill || stroke {
                        self.path(p, &st, fill, stroke);
                    }
                    clip_next = false;
                }
                // ---- kolory
                ("g", &[v]) => st.fill.set(Space::Gray, &[v]),
                ("G", &[v]) => st.stroke.set(Space::Gray, &[v]),
                ("rg", c @ &[_, _, _]) => st.fill.set(Space::Rgb, c),
                ("RG", c @ &[_, _, _]) => st.stroke.set(Space::Rgb, c),
                ("k", c @ &[_, _, _, _]) => st.fill.set(Space::Cmyk, c),
                ("K", c @ &[_, _, _, _]) => st.stroke.set(Space::Cmyk, c),
                (o @ ("cs" | "CS"), _) => {
                    let s = a.last().and_then(|o| Space::read(self.doc, res, o));
                    let s = s.unwrap_or(Space::Gray);
                    let p = if o == "cs" {
                        &mut st.fill
                    } else {
                        &mut st.stroke
                    };
                    p.rgb = s.initial();
                    p.space = Rc::new(s);
                }
                (o @ ("sc" | "scn" | "SC" | "SCN"), c) => {
                    let p = if o.starts_with('s') {
                        &mut st.fill
                    } else {
                        &mut st.stroke
                    };
                    if !matches!(*p.space, Space::Pattern) {
                        p.rgb = p.space.rgb(c);
                    }
                }
                ("sh", _) if !self.hidden() => self.note(Notice::Shading),
                // ---- treść oznaczona i warstwy
                ("BMC", _) => self.marks.push(Mark::default()),
                ("BDC", _) => {
                    let oc = a.first().and_then(|o| o.as_name().ok()) == Some(b"OC");
                    let m = match (oc, a.get(1)) {
                        (true, Some(Object::Name(n))) => {
                            entry(b"Properties", n).map(|o| self.mark(o))
                        }
                        _ => None,
                    };
                    self.marks.push(m.unwrap_or_default());
                }
                ("EMC", _) if self.marks.len() > base => {
                    self.marks.pop();
                }
                // ---- obrazy i zagnieżdżone rysunki
                ("BI", _) => {
                    if let Some(Object::Stream(s)) = a.first() {
                        self.image(s, res, &st);
                    }
                }
                ("Do", _) => {
                    let o = name().and_then(|n| entry(b"XObject", n));
                    if let Some(Ok((_, Object::Stream(s)))) = o.map(|o| self.doc.dereference(o)) {
                        self.xobject(s, res, &st, depth);
                    }
                }
                // ---- tekst
                ("BT", _) => (tm, line) = (Affine::IDENTITY, Affine::IDENTITY),
                ("Tc", &[v]) => st.char_space = v,
                ("Tw", &[v]) => st.word_space = v,
                ("Tz", &[v]) => st.scale = v / 100.0,
                ("TL", &[v]) => st.leading = v,
                ("Ts", &[v]) => st.rise = v,
                ("Tr", &[v]) => st.render = v as i64,
                ("Tf", &[size]) => {
                    let key = a.first().and_then(|o| o.as_name().ok());
                    st.font = key
                        .and_then(|k| entry(b"Font", k))
                        .and_then(|o| self.font(o));
                    st.size = size;
                }
                ("Td", &[x, y]) => {
                    line *= Affine::translate((x, y));
                    tm = line;
                }
                ("TD", &[x, y]) => {
                    st.leading = -y;
                    line *= Affine::translate((x, y));
                    tm = line;
                }
                ("Tm", &[a, b, c, d, e, f]) => {
                    line = Affine::new([a, b, c, d, e, f]);
                    tm = line;
                }
                ("T*", _) => {
                    line *= Affine::translate((0.0, -st.leading));
                    tm = line;
                }
                ("Tj", _) => self.show(a, &st, &mut tm, depth),
                ("TJ", _) => {
                    if let Some(Object::Array(v)) = a.first() {
                        self.show(v, &st, &mut tm, depth);
                    }
                }
                (o @ ("'" | "\""), _) => {
                    if let (true, &[w, c, ..]) = (o == "\"", n.as_slice()) {
                        (st.word_space, st.char_space) = (w, c);
                    }
                    line *= Affine::translate((0.0, -st.leading));
                    tm = line;
                    self.show(&a[a.len().saturating_sub(1)..], &st, &mut tm, depth);
                }
                _ => {}
            }
        }
        self.marks.truncate(base);
    }

    fn ext_state(&mut self, d: &'a Dictionary, st: &mut State<'a>) {
        let num = |k: &[u8]| d.get_deref(k, self.doc).ok().and_then(op_num);
        if let Some(v) = num(b"ca") {
            st.fill.alpha = v.clamp(0.0, 1.0);
        }
        if let Some(v) = num(b"CA") {
            st.stroke.alpha = v.clamp(0.0, 1.0);
        }
        if matches!(d.get_deref(b"SMask", self.doc), Ok(Object::Dictionary(_))) {
            self.note(Notice::SoftMask);
        }
        if let Ok(Object::Array(f)) = d.get_deref(b"Font", self.doc) {
            if let [f, s] = f.as_slice() {
                st.font = self.font(f);
                st.size = op_num(s).unwrap_or(0.0);
            }
        }
    }

    fn font(&mut self, o: &'a Object) -> Option<Rc<RefCell<Font<'a>>>> {
        let id = o.as_reference().ok();
        if let Some(f) = id.and_then(|i| self.fonts.get(&i)) {
            return Some(f.clone());
        }
        let d = self.doc.dereference(o).ok()?.1.as_dict().ok()?;
        let f = Rc::new(RefCell::new(Font::read(self.doc, d)));
        if let Some(id) = id {
            self.fonts.insert(id, f.clone());
        }
        Some(f)
    }

    fn push(&mut self, kind: Kind, transform: Affine, rgb: Option<[u8; 3]>) {
        self.out.items.push(Item {
            kind,
            transform,
            color_key: rgb.map(|[r, g, b]| LayerKey::Color(hex(r, g, b))),
            name_key: self.layer(),
            name: None,
        });
    }

    fn path(&mut self, p: BezPath, st: &State, fill: bool, stroke: bool) {
        if self.hidden() {
            return self.note(Notice::Layers);
        }
        let paint = if stroke && st.stroke.alpha > 0.0 {
            &st.stroke
        } else if fill {
            &st.fill
        } else {
            return;
        };
        let only_fill = std::ptr::eq(paint, &st.fill);
        if paint.alpha <= 0.0 || p.elements().len() < 2 || !bc_geom::within_limits(&p) {
            return;
        }
        let p = if only_fill { closed(&p) } else { p };
        let Some(b) = bc_geom::bbox(&p) else { return };
        let mut list = vec![p];
        if let Some(c) = &st.clip {
            match fit(c, b) {
                Fit::Inside => {}
                Fit::Outside => return,
                Fit::Partly
                    if only_fill
                        && list[0].elements().len() + c.path.elements().len() <= MAX_CLIP =>
                {
                    let clip = std::slice::from_ref(&c.path);
                    match ops::boolean(&list, clip, BoolOp::Intersection) {
                        Ok(v) => list = v,
                        Err(_) => self.note(Notice::Clipped),
                    }
                }
                Fit::Partly => self.note(Notice::Clipped),
            }
        }
        if matches!(*paint.space, Space::Pattern) {
            self.note(Notice::Pattern);
        }
        let mut one = BezPath::new();
        for p in list {
            one.extend(p.elements().iter().copied());
        }
        if one.elements().len() > 1 {
            self.push(
                Kind::Path { d: one.to_svg() },
                Affine::IDENTITY,
                Some(paint.rgb),
            );
        }
    }

    fn clip(&mut self, p: BezPath, st: &mut State) {
        let new = Clip::new(if bc_geom::within_limits(&p) {
            p
        } else {
            return;
        });
        let Some(old) = &st.clip else {
            st.clip = Some(Rc::new(new));
            return;
        };
        if old.rect && covers(old.bounds, new.bounds) {
            st.clip = Some(Rc::new(new));
            return;
        }
        if new.rect && covers(new.bounds, old.bounds) {
            return;
        }
        let both = if old.path.elements().len() + new.path.elements().len() <= MAX_CLIP {
            ops::boolean(
                std::slice::from_ref(&old.path),
                std::slice::from_ref(&new.path),
                BoolOp::Intersection,
            )
            .ok()
        } else {
            None
        };
        let path = match both {
            Some(v) => {
                let mut one = BezPath::new();
                for p in v {
                    one.extend(p.elements().iter().copied());
                }
                one
            }
            None => old.bounds.intersect(new.bounds).to_path(0.01),
        };
        st.clip = Some(Rc::new(Clip::new(path)));
    }

    fn xobject(&mut self, s: &'a Stream, res: Option<&'a Dictionary>, st: &State<'a>, depth: u8) {
        let mark = s.dict.get(b"OC").map(|o| self.mark(o)).unwrap_or_default();
        self.marks.push(mark);
        match s
            .dict
            .get_deref(b"Subtype", self.doc)
            .and_then(Object::as_name)
        {
            Ok(b"Image") => self.image(s, res, st),
            Ok(b"Form") if depth < MAX_DEPTH => {
                let own = s
                    .dict
                    .get_deref(b"Resources", self.doc)
                    .and_then(Object::as_dict);
                let mut st = st.clone();
                st.ctm *= matrix(self.doc, &s.dict);
                let b = s.dict.get(b"BBox").map(|o| color::nums(self.doc, o));
                if let Some(Ok([x0, y0, x1, y1])) = b.ok().map(<[f64; 4]>::try_from) {
                    let mut p = Rect::new(x0, y0, x1, y1).abs().to_path(0.01);
                    p.apply_affine(st.ctm);
                    self.clip(p, &mut st);
                }
                if let Ok(c) = s.decompressed_content_with_limit(MAX_STREAM) {
                    self.run(&c, own.ok().or(res), st, depth + 1);
                }
            }
            _ => {}
        }
        self.marks.pop();
    }

    fn image(&mut self, s: &Stream, res: Option<&Dictionary>, st: &State) {
        if self.hidden() {
            return self.note(Notice::Layers);
        }
        if st.fill.alpha <= 0.0 {
            return;
        }
        let [a, b, c, d, _, _] = st.ctm.as_coeffs();
        let (w, h) = (a.hypot(b), c.hypot(d));
        let area = st.ctm.determinant().abs();
        if !(w.is_finite() && h.is_finite() && area > 1e-9 && w > 1e-3 && h > 1e-3) {
            return;
        }
        let mut frame = Rect::new(0.0, 0.0, 1.0, 1.0).to_path(0.01);
        frame.apply_affine(st.ctm);
        if !bc_geom::within_limits(&frame) {
            return;
        }
        let place = st.ctm * Affine::scale_non_uniform(1.0 / w, 1.0 / h);
        let mut settings = ImageSettings::default();
        if let (Some(c), Some(b)) = (&st.clip, bc_geom::bbox(&frame)) {
            match fit(c, b) {
                Fit::Inside => {}
                Fit::Outside => return,
                Fit::Partly => {
                    let clip = std::slice::from_ref(&c.path);
                    match ops::boolean(&[frame], clip, BoolOp::Intersection) {
                        Ok(v) if v.is_empty() => return,
                        Ok(v) => {
                            let mut m = BezPath::new();
                            for p in v {
                                m.extend(p.elements().iter().copied());
                            }
                            m.apply_affine(place.inverse());
                            settings.mask = Some(ImageMask {
                                d: m.to_svg(),
                                invert: false,
                            });
                        }
                        Err(_) => self.note(Notice::Clipped),
                    }
                }
            }
        }
        if self.image_bytes > MAX_IMAGES {
            self.full = true;
            return;
        }
        let png = match image::png(self.doc, res, s, st.fill.rgb, st.fill.alpha) {
            Ok(p) => p,
            Err(image::Failure::Filter(f)) => {
                self.names.insert(f);
                return self.note(Notice::Filter);
            }
            Err(image::Failure::Broken) => return self.note(Notice::BrokenImage),
        };
        self.image_bytes += png.len();
        let Ok(source) = crate::image_file::add_data(&mut self.out, png.into()) else {
            return self.note(Notice::BrokenImage);
        };
        self.push(
            Kind::Image {
                source,
                w,
                h,
                settings: Box::new(settings),
            },
            place,
            None,
        );
    }

    fn show(&mut self, parts: &[Object], st: &State<'a>, tm: &mut Affine, depth: u8) {
        let Some(font) = st.font.clone() else { return };
        let start = *tm;
        let mut outline = BezPath::new();
        let mut text = String::new();
        let drawable = font.borrow().drawable();
        // 3 = tekst niewidoczny (np. warstwa OCR), 7 = tylko przycinanie
        let visible = !self.ignore_text && !matches!(st.render, 3 | 7);
        for part in parts {
            let s = match part {
                Object::String(s, _) => s,
                o => {
                    let Some(k) = op_num(o) else { continue };
                    *tm *= Affine::translate((-k / 1000.0 * st.size * st.scale, 0.0));
                    if k < -200.0 && !text.is_empty() && !text.ends_with(' ') {
                        text.push(' ');
                    }
                    continue;
                }
            };
            if !drawable {
                text.push_str(&font.borrow().string(s));
            }
            let codes = font.borrow().codes(s);
            for code in codes {
                self.ops += 1;
                if self.ops > MAX_OPS || self.elements > MAX_ELEMENTS {
                    self.full = true;
                    return;
                }
                if visible && drawable {
                    let m = st.ctm
                        * *tm
                        * Affine::new([st.size * st.scale, 0.0, 0.0, st.size, 0.0, st.rise]);
                    let g = font.borrow_mut().glyph(code);
                    match g {
                        Glyph::Outline(p) => {
                            self.elements += p.elements().len();
                            outline.extend(p.elements().iter().map(|e| m * *e));
                        }
                        Glyph::Stream(id, fm) if depth < MAX_DEPTH => {
                            let res = font.borrow().resources;
                            if let Ok(c) = self
                                .doc
                                .get_object(id)
                                .and_then(Object::as_stream)
                                .and_then(|s| s.decompressed_content_with_limit(MAX_STREAM))
                            {
                                let mut inner = st.clone();
                                inner.ctm = m * fm;
                                self.run(&c, res, inner, depth + 1);
                            }
                        }
                        _ => {}
                    }
                }
                let f = font.borrow();
                let space = if f.is_space(code) { st.word_space } else { 0.0 };
                let dx = (f.width(code) * st.size + st.char_space + space) * st.scale;
                *tm *= Affine::translate((dx, 0.0));
            }
        }
        if !visible {
            return;
        }
        if drawable {
            let stroke = matches!(st.render, 1 | 2 | 5 | 6);
            if !outline.elements().is_empty() {
                self.path(outline, st, !stroke || st.render % 4 == 2, stroke);
            }
            return;
        }
        if text.trim().is_empty() {
            if parts
                .iter()
                .any(|p| matches!(p, Object::String(s, _) if s.iter().any(|b| *b > 32)))
            {
                self.note(Notice::NoText);
            }
            return;
        }
        if self.hidden() {
            return self.note(Notice::Layers);
        }
        let m = st.ctm * start * Affine::new([st.scale, 0.0, 0.0, 1.0, 0.0, st.rise]);
        let k = m.determinant().abs().sqrt();
        if !(k.is_finite() && k > 1e-9) {
            return;
        }
        let f = font.borrow();
        let at = m * Point::ZERO;
        let end = st.ctm * *tm * Point::ZERO;
        if let Some(c) = &st.clip {
            if apart(c.bounds, Rect::from_points(at, end)) {
                return;
            }
        }
        let spec = TextSpec {
            runs: vec![Run {
                text,
                font: FontRef::new(&f.family.0, &f.family.1),
                // rozmiar tekstu w projekcie to wysokość wielkiej litery
                size: st.size.abs() * f.cap * k,
                ..Run::default()
            }],
            ..TextSpec::default()
        };
        drop(f);
        let place = m * Affine::scale(st.size.signum() / k);
        if spec.validate().is_err() || !place.as_coeffs().iter().all(|v| v.is_finite()) {
            return self.note(Notice::NoText);
        }
        self.note(Notice::Text);
        self.push(
            Kind::Text {
                spec: Box::new(spec),
                d: String::new(),
            },
            place,
            Some(st.fill.rgb),
        );
    }
}
