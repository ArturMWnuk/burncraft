//! Import plików produkcyjnych Gerber RS-274X / X2 (ADR 0015, REQ-02-082).
//!
//! Napisane od zera na podstawie publicznej specyfikacji formatu (Ucamco, „The Gerber
//! Layer Format Specification”). Obraz powstaje przez składanie w kolejności pliku:
//! kształty ciemne dodają miedź, jasne ją usuwają. Polecenie, którego nie da się
//! wykonać, jest błędem z numerem wiersza — obraz miedzi z brakami oznaczałby
//! zniszczoną płytkę.

use std::collections::BTreeMap;
use std::path::Path;
use std::rc::Rc;

use bc_doc::Kind;
use bc_geom::ops::{boolean, BoolOp};
use bc_geom::{bbox, polyline_path, Affine, BezPath, Point, Rect, Vec2};

use crate::{ImportOptions, Imported, IoError, Item, LayerKey, RAW_LIMIT};

/// Strona płytki.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Top,
    Bottom,
}

/// Odczytany plik Gerber: złożony obraz w mm (oś Y w górę).
#[derive(Debug, Clone, Default)]
pub struct Gerber {
    /// Spójne obszary obrazu: kształty zamknięte z otworami.
    pub image: Vec<BezPath>,
    /// Błyski (D03): środek i najmniejszy wymiar apertury — położenia otworów
    /// w plikach wierceń zapisanych jako Gerber.
    pub flashes: Vec<(Point, f64)>,
    /// Atrybut X2 `.FileFunction`, np. `Copper,L1,Top`.
    pub function: Option<String>,
    pub warnings: Vec<String>,
}

/// Odchyłka wielokąta od łuku, mm.
const ARC_TOL: f64 = 0.0005;
/// Limit punktów geometrii (powtórzenia SR i bloki mnożą ją ponad pamięć).
const MAX_POINTS: usize = 4_000_000;
/// Szerokość pisaka, którym odczytywany jest obrys płytki, mm: domyka drobne
/// szczeliny między końcami linii.
const OUTLINE_PEN: f64 = 0.05;
const MAX_NESTING: usize = 32;

/// Czy dane wyglądają na plik Gerber RS-274X.
pub fn sniff(data: &[u8]) -> bool {
    let head = String::from_utf8_lossy(&data[..data.len().min(8192)]);
    ["%FS", "%MO", "%ADD", "%TF.", "%AM"]
        .iter()
        .any(|k| head.contains(k))
}

/// Odczytuje plik. Błąd opisuje polecenie, którego nie da się wykonać: obraz
/// miedzi z brakami jest gorszy niż brak importu.
pub fn read(data: &[u8]) -> Result<Gerber, IoError> {
    let p = Parser::run(data, None)?;
    let frame = p.frames.into_iter().next().unwrap_or_default();
    Ok(Gerber {
        image: compose(&frame.ops)?,
        flashes: frame.flashes,
        function: p.function,
        warnings: p.warnings,
    })
}

/// Obrys płytki z pliku profilu: wnętrze zamkniętych konturów narysowanych liniami
/// (szerokość linii się nie liczy) i regiony.
pub fn board_outline(data: &[u8]) -> Result<Vec<BezPath>, IoError> {
    let p = Parser::run(data, Some(OUTLINE_PEN))?;
    let frame = p.frames.into_iter().next().unwrap_or_default();
    let (regions, strokes): (Vec<Op>, Vec<Op>) = frame.ops.into_iter().partition(|o| o.region);
    let mut board = compose(&regions)?;
    if !strokes.is_empty() {
        let shapes: Vec<BezPath> = strokes.iter().map(Op::path).collect();
        match bc_geom::pcb::board_from_strokes(&shapes, OUTLINE_PEN) {
            Ok(b) => board.extend(b),
            Err(e) if board.is_empty() => return Err(geom(e)),
            Err(_) => {}
        }
    }
    if board.is_empty() {
        return Err(IoError::Parse(
            "plik obrysu płytki nie zawiera zamkniętego konturu".into(),
        ));
    }
    boolean(&board, &[], BoolOp::Union).map_err(geom)
}

/// Strona płytki z atrybutu X2 albo z nazwy pliku.
pub fn side(function: Option<&str>, path: &Path) -> Option<Side> {
    if let Some(f) = function {
        for part in f.split(',') {
            match part.trim().to_ascii_lowercase().as_str() {
                "top" => return Some(Side::Top),
                "bot" => return Some(Side::Bottom),
                "inr" => return None,
                _ => {}
            }
        }
    }
    let lower = |s: Option<&std::ffi::OsStr>| {
        s.and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase()
    };
    match lower(path.extension()).as_str() {
        "gtl" | "cmp" | "top" => return Some(Side::Top),
        "gbl" | "sol" | "bot" => return Some(Side::Bottom),
        _ => {}
    }
    let stem = lower(path.file_stem());
    let words: Vec<&str> = stem
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    for (i, w) in words.iter().enumerate() {
        let cu = words.get(i + 1) == Some(&"cu");
        match *w {
            "top" | "front" | "toplayer" | "topcopper" => return Some(Side::Top),
            "bottom" | "bot" | "back" | "bottomlayer" | "bottomcopper" => {
                return Some(Side::Bottom)
            }
            "f" if cu => return Some(Side::Top),
            "b" if cu => return Some(Side::Bottom),
            _ => {}
        }
    }
    None
}

/// Neutralna nazwa warstwy dokumentu z atrybutu X2.
fn layer_name(function: Option<&str>) -> String {
    let Some(f) = function else {
        return "Gerber".into();
    };
    let kind = f.split(',').next().unwrap_or_default().trim();
    match side(function, Path::new("")) {
        _ if kind.is_empty() => "Gerber".into(),
        Some(Side::Top) => format!("{kind} Top"),
        Some(Side::Bottom) => format!("{kind} Bottom"),
        None => kind.into(),
    }
}

pub fn import(data: &[u8], _opt: &ImportOptions) -> Result<Imported, IoError> {
    let g = read(data)?;
    let key = LayerKey::Name(layer_name(g.function.as_deref()));
    let mut out = Imported {
        items: g
            .image
            .iter()
            .map(|p| Item {
                kind: Kind::Path { d: p.to_svg() },
                transform: Affine::IDENTITY,
                color_key: None,
                name_key: Some(key.clone()),
                name: None,
            })
            .collect(),
        layers: Vec::new(),
        warnings: g.warnings,
        ..Default::default()
    };
    crate::retain_in_range(&mut out);
    Ok(out)
}

fn geom(e: bc_geom::ops::GeomError) -> IoError {
    IoError::Parse(e.to_string())
}

// ---------- geometria ----------

type Ring = Vec<Point>;

/// Kształt dodawany do obrazu (`dark`) albo z niego usuwany; pierścienie even-odd.
#[derive(Debug, Clone)]
struct Op {
    dark: bool,
    rings: Vec<Ring>,
    /// Region G36/G37 (w odczycie obrysu traktowany inaczej niż linie).
    region: bool,
}

impl Op {
    fn path(&self) -> BezPath {
        rings_path(&self.rings)
    }
    fn points(&self) -> usize {
        self.rings.iter().map(Vec::len).sum()
    }
}

fn rings_path(rings: &[Ring]) -> BezPath {
    let mut p = BezPath::new();
    for r in rings.iter().filter(|r| r.len() >= 3) {
        p.extend(polyline_path(r, true));
    }
    p
}

fn path_rings(p: &BezPath) -> Vec<Ring> {
    bc_geom::flatten(p, ARC_TOL)
        .into_iter()
        .map(|mut r| {
            if r.len() > 1 && (r[0] - r[r.len() - 1]).hypot() < 1e-9 {
                r.pop();
            }
            r
        })
        .collect()
}

fn overlap(a: Rect, b: Rect) -> bool {
    a.x0 <= b.x1 && b.x0 <= a.x1 && a.y0 <= b.y1 && b.y0 <= a.y1
}

/// Składa kształty w kolejności pliku. Kolejne kształty o tej samej polaryzacji idą
/// jedną operacją; zmieniane są tylko obszary, których dotyka dana grupa.
fn compose(ops: &[Op]) -> Result<Vec<BezPath>, IoError> {
    let mut acc: Vec<(Rect, BezPath)> = Vec::new();
    for run in ops.chunk_by(|a, b| a.dark == b.dark) {
        let shapes: Vec<BezPath> = run
            .iter()
            .map(Op::path)
            .filter(|p| !p.elements().is_empty())
            .collect();
        let Some(area) = shapes.iter().filter_map(bbox).reduce(|a, b| a.union(b)) else {
            continue;
        };
        let (hit, mut rest): (Vec<_>, Vec<_>) =
            acc.into_iter().partition(|(r, _)| overlap(*r, area));
        let hit: Vec<BezPath> = hit.into_iter().map(|(_, p)| p).collect();
        let res = if run[0].dark {
            boolean(&hit, &shapes, BoolOp::Union)
        } else if hit.is_empty() {
            Ok(Vec::new())
        } else {
            boolean(&hit, &shapes, BoolOp::Difference)
        }
        .map_err(geom)?;
        rest.extend(res.into_iter().filter_map(|p| Some((bbox(&p)?, p))));
        acc = rest;
    }
    Ok(acc.into_iter().map(|(_, p)| p).collect())
}

/// Liczba boków wielokąta przybliżającego okrąg (podzielna przez 4).
fn sides(r: f64) -> usize {
    if r <= ARC_TOL {
        return 8;
    }
    let n = std::f64::consts::PI / (1.0 - ARC_TOL / r).acos();
    ((n / 4.0).ceil() as usize * 4).clamp(8, 4000)
}

fn circle(c: Point, d: f64) -> Ring {
    let r = d / 2.0;
    if r <= 0.0 {
        return Vec::new();
    }
    let n = sides(r);
    (0..n)
        .map(|i| {
            let a = std::f64::consts::TAU * i as f64 / n as f64;
            c + Vec2::new(r * a.cos(), r * a.sin())
        })
        .collect()
}

fn rect(c: Point, w: f64, h: f64) -> Ring {
    if w <= 0.0 || h <= 0.0 {
        return Vec::new();
    }
    [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)]
        .iter()
        .map(|(x, y)| c + Vec2::new(x * w, y * h))
        .collect()
}

fn regular(c: Point, d: f64, n: usize, rot: f64) -> Ring {
    (0..n)
        .map(|i| {
            let a = rot.to_radians() + std::f64::consts::TAU * i as f64 / n as f64;
            c + Vec2::new(d / 2.0 * a.cos(), d / 2.0 * a.sin())
        })
        .collect()
}

/// Otoczka wypukła (ślad apertury wypukłej wzdłuż odcinka).
fn hull(mut pts: Vec<Point>) -> Ring {
    pts.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    pts.dedup_by(|a, b| (*a - *b).hypot() < 1e-9);
    if pts.len() < 3 {
        return Vec::new();
    }
    let half = |it: &mut dyn Iterator<Item = &Point>| {
        let mut out: Vec<Point> = Vec::new();
        for &p in it {
            while let [.., a, b] = out[..] {
                if (b - a).cross(p - a) > 0.0 {
                    break;
                }
                out.pop();
            }
            out.push(p);
        }
        out.pop();
        out
    };
    let mut lower = half(&mut pts.iter());
    lower.extend(half(&mut pts.iter().rev()));
    lower
}

// ---------- apertury ----------

#[derive(Debug, Clone)]
enum Aperture {
    Shape {
        rings: Vec<Ring>,
        /// Obrys wypukły do rysowania linii; `None` = tylko błyski (makra).
        outline: Option<Ring>,
        size: f64,
    },
    Block(Rc<Frame>),
}

/// Rysunek pliku, powtarzanej grupy (SR) albo bloku apertury (AB).
#[derive(Debug, Clone, Default)]
struct Frame {
    ops: Vec<Op>,
    flashes: Vec<(Point, f64)>,
    kind: FrameKind,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
enum FrameKind {
    #[default]
    File,
    Repeat {
        nx: usize,
        ny: usize,
        dx: f64,
        dy: f64,
    },
    Block(u32),
}

fn min_size(rings: &[Ring]) -> f64 {
    bbox(&rings_path(rings)).map_or(0.0, |b| b.width().min(b.height()))
}

// ---------- makra ----------

/// Wyrażenie makra: + − x / nawiasy, `$n`, liczby.
struct Expr<'a> {
    s: &'a [u8],
    i: usize,
    vars: &'a BTreeMap<u32, f64>,
    depth: usize,
}

impl Expr<'_> {
    fn eval(text: &str, vars: &BTreeMap<u32, f64>) -> Result<f64, String> {
        let mut e = Expr {
            s: text.as_bytes(),
            i: 0,
            vars,
            depth: 0,
        };
        let v = e.sum()?;
        if e.i != e.s.len() || !v.is_finite() {
            return Err(format!("niepoprawne wyrażenie makra „{text}”"));
        }
        Ok(v)
    }
    fn peek(&self) -> u8 {
        self.s.get(self.i).copied().unwrap_or(0)
    }
    fn sum(&mut self) -> Result<f64, String> {
        let mut v = self.product()?;
        loop {
            match self.peek() {
                b'+' => {
                    self.i += 1;
                    v += self.product()?;
                }
                b'-' => {
                    self.i += 1;
                    v -= self.product()?;
                }
                _ => return Ok(v),
            }
        }
    }
    fn product(&mut self) -> Result<f64, String> {
        let mut v = self.atom()?;
        loop {
            match self.peek() {
                b'x' | b'X' => {
                    self.i += 1;
                    v *= self.atom()?;
                }
                b'/' => {
                    self.i += 1;
                    v /= self.atom()?;
                }
                _ => return Ok(v),
            }
        }
    }
    fn atom(&mut self) -> Result<f64, String> {
        self.depth += 1;
        if self.depth > MAX_NESTING {
            return Err("zbyt złożone wyrażenie makra".into());
        }
        let r = match self.peek() {
            b'-' => {
                self.i += 1;
                Ok(-self.atom()?)
            }
            b'+' => {
                self.i += 1;
                self.atom()
            }
            b'(' => {
                self.i += 1;
                let v = self.sum()?;
                if self.peek() != b')' {
                    return Err("brak nawiasu w wyrażeniu makra".into());
                }
                self.i += 1;
                Ok(v)
            }
            b'$' => {
                self.i += 1;
                let n: u32 = self
                    .digits(false)
                    .parse()
                    .map_err(|_| "niepoprawna zmienna makra".to_string())?;
                // niezdefiniowana zmienna ma wartość 0 (specyfikacja)
                Ok(self.vars.get(&n).copied().unwrap_or(0.0))
            }
            _ => self
                .digits(true)
                .parse()
                .map_err(|_| "niepoprawna liczba w makrze".to_string()),
        };
        self.depth -= 1;
        r
    }
    fn digits(&mut self, dot: bool) -> &str {
        let a = self.i;
        while self.peek().is_ascii_digit() || (dot && self.peek() == b'.') {
            self.i += 1;
        }
        std::str::from_utf8(&self.s[a..self.i]).unwrap_or("")
    }
}

/// Kształt apertury z makra; `unit` = mm na jednostkę pliku.
fn macro_shape(body: &[String], args: &[f64], unit: f64) -> Result<Vec<Ring>, String> {
    let mut vars: BTreeMap<u32, f64> = (1u32..).zip(args.iter().copied()).collect();
    let mut ops: Vec<Op> = Vec::new();
    for st in body {
        if st.is_empty() || st.starts_with('0') {
            continue; // komentarz
        }
        if let Some(def) = st.strip_prefix('$') {
            let (n, e) = def
                .split_once('=')
                .ok_or_else(|| format!("niepoprawna definicja zmiennej makra „${def}”"))?;
            let n = n
                .parse()
                .map_err(|_| format!("niepoprawna zmienna makra „${n}”"))?;
            let v = Expr::eval(e, &vars)?;
            vars.insert(n, v);
            continue;
        }
        let v: Vec<f64> = st
            .split(',')
            .map(|e| Expr::eval(e, &vars))
            .collect::<Result<_, _>>()?;
        if v.iter().any(|x| x.abs() > RAW_LIMIT) {
            return Err("wartość w makrze poza zakresem".into());
        }
        let code = v[0] as i64;
        // ekspozycja: 1 = miedź, 0 = wycięcie (prymitywy 6 i 7 jej nie mają)
        let (dark, a) = if matches!(code, 6 | 7) {
            (true, &v[1..])
        } else {
            match v.get(1).copied() {
                Some(1.0) => (true, &v[2..]),
                Some(0.0) => (false, &v[2..]),
                _ => return Err(format!("prymityw makra {code}: ekspozycja inna niż 0 i 1")),
            }
        };
        let need = |n: usize| {
            if a.len() >= n {
                Ok(())
            } else {
                Err(format!("prymityw makra {code}: za mało parametrów"))
            }
        };
        let opt = |i: usize| a.get(i).copied().unwrap_or(0.0);
        let pt = |x: f64, y: f64| Point::new(x * unit, y * unit);
        let rot;
        let mut push = |dark: bool, rings: Vec<Ring>, rot: f64| {
            let (s, c) = rot.to_radians().sin_cos();
            let turn = |p: Point| Point::new(p.x * c - p.y * s, p.x * s + p.y * c);
            ops.push(Op {
                dark,
                rings: rings
                    .into_iter()
                    .map(|r| r.into_iter().map(turn).collect())
                    .collect(),
                region: false,
            });
        };
        let rings = match code {
            1 => {
                need(3)?;
                rot = opt(3);
                vec![circle(pt(a[1], a[2]), a[0] * unit)]
            }
            2 | 20 => {
                need(5)?;
                rot = opt(5);
                let (p, q) = (pt(a[1], a[2]), pt(a[3], a[4]));
                let d = q - p;
                let len = d.hypot();
                if len == 0.0 {
                    continue;
                }
                let n = Vec2::new(-d.y, d.x) * (a[0] * unit / 2.0 / len);
                vec![vec![p + n, p - n, q - n, q + n]]
            }
            21 => {
                need(4)?;
                rot = opt(4);
                vec![rect(pt(a[2], a[3]), a[0] * unit, a[1] * unit)]
            }
            22 => {
                need(4)?;
                rot = opt(4);
                vec![rect(
                    pt(a[2] + a[0] / 2.0, a[3] + a[1] / 2.0),
                    a[0] * unit,
                    a[1] * unit,
                )]
            }
            4 => {
                need(1)?;
                let n = a[0];
                if !(1.0..=10_000.0).contains(&n) {
                    return Err("kontur makra: niepoprawna liczba wierzchołków".into());
                }
                let n = n as usize + 1;
                need(1 + 2 * n)?;
                rot = opt(1 + 2 * n);
                vec![a[1..1 + 2 * n].chunks(2).map(|c| pt(c[0], c[1])).collect()]
            }
            5 => {
                need(4)?;
                if !(3.0..=12.0).contains(&a[0]) {
                    return Err("wielokąt makra: 3–12 wierzchołków".into());
                }
                rot = opt(4);
                vec![regular(pt(a[1], a[2]), a[3] * unit, a[0] as usize, 0.0)]
            }
            6 => {
                // mora: pierścienie i krzyż
                need(8)?;
                rot = opt(8);
                let c = pt(a[0], a[1]);
                let (mut d, th, gap) = (a[2], a[3], a[4]);
                for _ in 0..(a[5].clamp(0.0, 100.0) as usize) {
                    if d <= 0.0 {
                        break;
                    }
                    push(
                        true,
                        vec![circle(c, d * unit), circle(c, (d - 2.0 * th) * unit)],
                        rot,
                    );
                    d -= 2.0 * (th + gap);
                    if th + gap <= 0.0 {
                        break;
                    }
                }
                push(true, vec![rect(c, a[7] * unit, a[6] * unit)], rot);
                vec![rect(c, a[6] * unit, a[7] * unit)]
            }
            7 => {
                // termiczny: pierścień z czterema przerwami
                need(5)?;
                rot = opt(5);
                let c = pt(a[0], a[1]);
                let (outer, inner, gap) = (a[2] * unit, a[3] * unit, a[4] * unit);
                let ring = rings_path(&[circle(c, outer), circle(c, inner)]);
                let cross = [
                    rings_path(&[rect(c, outer * 1.1, gap)]),
                    rings_path(&[rect(c, gap, outer * 1.1)]),
                ];
                boolean(&[ring], &cross, BoolOp::Difference)
                    .map_err(|e| e.to_string())?
                    .iter()
                    .flat_map(path_rings)
                    .collect()
            }
            _ => return Err(format!("nieznany prymityw makra {code}")),
        };
        push(dark, rings, rot);
    }
    let img = compose(&ops).map_err(|e| e.to_string())?;
    Ok(img.iter().flat_map(path_rings).collect())
}

// ---------- interpreter ----------

#[derive(Clone, Copy, PartialEq)]
enum Interp {
    Line,
    Cw,
    Ccw,
}

#[derive(Clone, Copy)]
struct AxisFormat {
    int: usize,
    dec: usize,
}

struct Parser {
    frames: Vec<Frame>,
    function: Option<String>,
    warnings: Vec<String>,
    pen: Option<f64>,
    line: usize,
    points: usize,
    /// mm na jednostkę pliku.
    unit: Option<f64>,
    format: Option<(AxisFormat, AxisFormat)>,
    trailing: bool,
    absolute: bool,
    apertures: BTreeMap<u32, Aperture>,
    macros: BTreeMap<String, Vec<String>>,
    current: Option<u32>,
    pos: Point,
    interp: Interp,
    /// G75 (`true`), G74 (`false`) albo jeszcze nie podano.
    multi: Option<bool>,
    op: Option<u32>,
    dark: bool,
    mirror: (bool, bool),
    rotation: f64,
    scale: f64,
    region: Option<Vec<Ring>>,
    done: bool,
}

type Res<T = ()> = Result<T, String>;

impl Parser {
    fn run(data: &[u8], pen: Option<f64>) -> Result<Parser, IoError> {
        let mut p = Parser {
            frames: vec![Frame::default()],
            function: None,
            warnings: Vec::new(),
            pen,
            line: 1,
            points: 0,
            unit: None,
            format: None,
            trailing: false,
            absolute: true,
            apertures: BTreeMap::new(),
            macros: BTreeMap::new(),
            current: None,
            pos: Point::ORIGIN,
            interp: Interp::Line,
            multi: None,
            op: None,
            dark: true,
            mirror: (false, false),
            rotation: 0.0,
            scale: 1.0,
            region: None,
            done: false,
        };
        let text = String::from_utf8_lossy(data);
        p.parse(&text)
            .map_err(|m| IoError::Parse(format!("Gerber, wiersz {}: {m}", p.line)))?;
        Ok(p)
    }

    fn warn(&mut self, m: impl Into<String>) {
        let m = m.into();
        if !self.warnings.contains(&m) {
            self.warnings.push(m);
        }
    }

    fn parse(&mut self, text: &str) -> Res {
        let mut rest = text.trim_start_matches('\u{feff}');
        while !self.done {
            let t = rest.trim_start();
            self.line += newlines(&rest[..rest.len() - t.len()]);
            rest = t;
            if rest.is_empty() {
                break;
            }
            let used = if let Some(body) = rest.strip_prefix('%') {
                let end = body
                    .find('%')
                    .ok_or("plik ucięty: brak znaku % kończącego polecenie")?;
                self.extended(&body[..end])?;
                end + 2
            } else {
                let end = rest
                    .find('*')
                    .ok_or("plik ucięty: brak znaku * na końcu polecenia")?;
                let word = &rest[..end];
                if word.contains('%') && !word.starts_with("G04") {
                    return Err(format!("brak znaku * po „{}”", short(word)));
                }
                self.word(word)?;
                end + 1
            };
            self.line += newlines(&rest[..used]);
            rest = &rest[used..];
        }
        if self.format.is_none() {
            return Err("to nie jest plik Gerber RS-274X (brak polecenia FS)".into());
        }
        if self.region.is_some() {
            return Err("plik ucięty: region G36 bez G37".into());
        }
        while self.frames.len() > 1 {
            if matches!(self.top().kind, FrameKind::Block(_)) {
                return Err("plik ucięty: niezamknięty blok apertury AB".into());
            }
            self.close_repeat()?;
        }
        if !self.done {
            self.warn("brak polecenia M02 na końcu — plik może być ucięty");
        }
        Ok(())
    }

    fn top(&mut self) -> &mut Frame {
        self.frames.last_mut().expect("ramka pliku")
    }

    // ---------- polecenia %…% ----------

    fn extended(&mut self, body: &str) -> Res {
        let sts: Vec<String> = body
            .split('*')
            .map(|s| s.chars().filter(|c| !c.is_whitespace()).collect())
            .collect();
        if sts[0].starts_with("AM") {
            let name = sts[0][2..].to_string();
            self.macros.insert(name, sts[1..].to_vec());
            return Ok(());
        }
        if !body.trim_end().ends_with('*') && !body.trim().is_empty() {
            return Err(format!("brak znaku * w poleceniu „{}”", short(body)));
        }
        for s in sts.iter().filter(|s| !s.is_empty()) {
            self.command(s)?;
        }
        Ok(())
    }

    fn command(&mut self, s: &str) -> Res {
        let (code, a) = s.split_at_checked(2).unwrap_or((s, ""));
        // polecenia dotyczące całego obrazu: dozwolone tylko wartości obojętne
        let neutral = |ok: &[&str]| {
            if ok.contains(&a) {
                Ok(())
            } else {
                Err(format!("nieobsługiwane polecenie {s}"))
            }
        };
        match code {
            "FS" => self.format_spec(a),
            "MO" => {
                self.unit = Some(match a {
                    "MM" => 1.0,
                    "IN" => 25.4,
                    _ => return Err(format!("nieznana jednostka {s}")),
                });
                Ok(())
            }
            "AD" => self.define(a),
            "AB" => self.block(a),
            "LP" => {
                self.dark = match a {
                    "D" => true,
                    "C" => false,
                    _ => return Err(format!("niepoprawna polaryzacja {s}")),
                };
                Ok(())
            }
            "LM" => {
                self.mirror = match a {
                    "N" => (false, false),
                    "X" => (true, false),
                    "Y" => (false, true),
                    "XY" => (true, true),
                    _ => return Err(format!("niepoprawne odbicie {s}")),
                };
                Ok(())
            }
            "LR" => {
                self.rotation = number(a)?;
                Ok(())
            }
            "LS" => {
                let v = number(a)?;
                if v <= 0.0 {
                    return Err(format!("niepoprawna skala {s}"));
                }
                self.scale = v;
                Ok(())
            }
            "SR" => self.repeat(a),
            "TF" => {
                self.file_attribute(a);
                Ok(())
            }
            "TA" | "TO" | "TD" | "IN" | "LN" => Ok(()),
            "IP" => neutral(&["POS"]),
            "OF" => neutral(&["", "A0B0", "A0.0B0.0", "A0", "B0"]),
            "SF" => neutral(&["", "A1B1", "A1.0B1.0", "A1", "B1"]),
            "MI" => neutral(&["", "A0B0"]),
            "AS" => neutral(&["AXBY"]),
            "IR" => neutral(&["0"]),
            _ => Err(format!("nieobsługiwane polecenie {}", short(s))),
        }
    }

    fn file_attribute(&mut self, a: &str) {
        if let Some(f) = a.strip_prefix(".FileFunction,") {
            self.function = Some(f.to_string());
        } else if a == ".FilePolarity,Negative" {
            self.warn("plik opisuje obraz odwrócony (FilePolarity Negative): kształty oznaczają brak materiału");
        }
    }

    fn format_spec(&mut self, a: &str) -> Res {
        let bad = || format!("niepoprawny format współrzędnych FS{a}");
        let (head, digits) = a.split_once('X').ok_or_else(bad)?;
        for c in head.chars() {
            match c {
                'L' | 'D' => self.trailing = false,
                'T' => self.trailing = true,
                'A' => self.absolute = true,
                'I' => self.absolute = false,
                _ => return Err(bad()),
            }
        }
        let (x, y) = digits.split_once('Y').ok_or_else(bad)?;
        let axis = |s: &str| {
            let v: Vec<usize> = s
                .chars()
                .take(2)
                .filter_map(|c| c.to_digit(10).map(|d| d as usize))
                .collect();
            match v[..] {
                [int, dec] if int + dec > 0 => Ok(AxisFormat { int, dec }),
                _ => Err(bad()),
            }
        };
        self.format = Some((axis(x)?, axis(y)?));
        Ok(())
    }

    fn need_unit(&self) -> Res<f64> {
        self.unit
            .ok_or_else(|| "plik nie podaje jednostki (brak polecenia MO)".to_string())
    }

    fn define(&mut self, a: &str) -> Res {
        let bad = || format!("niepoprawna definicja apertury AD{}", short(a));
        let b = a.strip_prefix('D').ok_or_else(bad)?;
        let n = b.bytes().take_while(u8::is_ascii_digit).count();
        let id: u32 = b[..n].parse().map_err(|_| bad())?;
        if id < 10 {
            return Err(bad());
        }
        let (name, args) = b[n..].split_once(',').unwrap_or((&b[n..], ""));
        let v: Vec<f64> = args
            .split(['X', 'x'])
            .filter(|s| !s.is_empty())
            .map(number)
            .collect::<Res<_>>()?;
        let unit = self.need_unit()?;
        if v.iter().any(|x| x.abs() * unit > bc_geom::MAX_COORD) {
            return Err(format!("apertura D{id}: wymiar poza zakresem"));
        }
        let mm = |i: usize| v.get(i).copied().unwrap_or(0.0) * unit;
        let o = Point::ORIGIN;
        let need = |k: usize| {
            if v.len() >= k && v[..k.min(2)].iter().all(|x| *x >= 0.0) {
                Ok(())
            } else {
                Err(bad())
            }
        };
        let (outer, hole) = match name {
            "C" => {
                need(1)?;
                (circle(o, mm(0)), 1)
            }
            "R" => {
                need(2)?;
                (rect(o, mm(0), mm(1)), 2)
            }
            "O" => {
                need(2)?;
                let (w, h) = (mm(0), mm(1));
                let d = w.min(h);
                let e = Vec2::new((w - d) / 2.0, (h - d) / 2.0);
                let mut pts = circle(o + e, d);
                pts.extend(circle(o - e, d));
                (hull(pts), 2)
            }
            "P" => {
                need(2)?;
                if !(3.0..=12.0).contains(&v[1]) {
                    return Err(format!("apertura D{id}: wielokąt ma 3–12 boków"));
                }
                (
                    regular(o, mm(0), v[1] as usize, v.get(2).copied().unwrap_or(0.0)),
                    3,
                )
            }
            _ => {
                let body = self
                    .macros
                    .get(name)
                    .ok_or_else(|| format!("nieznane makro apertury „{name}”"))?;
                let rings =
                    macro_shape(body, &v, unit).map_err(|m| format!("makro „{name}”: {m}"))?;
                let size = min_size(&rings);
                self.apertures.insert(
                    id,
                    Aperture::Shape {
                        rings,
                        outline: None,
                        size,
                    },
                );
                return Ok(());
            }
        };
        // otwór w aperturze: okrągły albo (stary zapis) prostokątny
        let cut = match (v.get(hole).is_some(), v.get(hole + 1).is_some()) {
            (false, _) => Vec::new(),
            (true, false) => circle(o, mm(hole)),
            (true, true) => rect(o, mm(hole), mm(hole + 1)),
        };
        let mut rings = vec![outer.clone()];
        if !cut.is_empty() {
            rings = boolean(
                &[rings_path(&rings)],
                &[rings_path(&[cut])],
                BoolOp::Difference,
            )
            .map_err(|e| e.to_string())?
            .iter()
            .flat_map(path_rings)
            .collect();
        }
        let size = min_size(std::slice::from_ref(&outer));
        self.apertures.insert(
            id,
            Aperture::Shape {
                rings,
                outline: Some(outer),
                size,
            },
        );
        Ok(())
    }

    fn block(&mut self, a: &str) -> Res {
        if a.is_empty() {
            let f = self.frames.pop().unwrap_or_default();
            let FrameKind::Block(id) = f.kind else {
                return Err("AB zamyka blok, którego nie otwarto".into());
            };
            self.apertures.insert(id, Aperture::Block(Rc::new(f)));
            return Ok(());
        }
        let id = a
            .strip_prefix('D')
            .and_then(|n| n.parse().ok())
            .filter(|n| *n >= 10)
            .ok_or_else(|| format!("niepoprawny blok apertury AB{a}"))?;
        self.open(FrameKind::Block(id))
    }

    fn open(&mut self, kind: FrameKind) -> Res {
        if self.frames.len() >= MAX_NESTING {
            return Err("zbyt głęboko zagnieżdżone bloki".into());
        }
        self.frames.push(Frame {
            kind,
            ..Frame::default()
        });
        Ok(())
    }

    fn repeat(&mut self, a: &str) -> Res {
        if matches!(self.top().kind, FrameKind::Repeat { .. }) {
            self.close_repeat()?;
        }
        if a.is_empty() {
            return Ok(());
        }
        let v = letters(a)?;
        let get = |c: char, d: f64| {
            v.iter()
                .find(|(k, _)| *k == c)
                .map_or(Ok(d), |(_, s)| number(s))
        };
        let (nx, ny) = (get('X', 1.0)?, get('Y', 1.0)?);
        let (dx, dy) = (get('I', 0.0)?, get('J', 0.0)?);
        if !(1.0..=1e6).contains(&nx) || !(1.0..=1e6).contains(&ny) {
            return Err(format!("niepoprawne powtórzenie SR{a}"));
        }
        if nx == 1.0 && ny == 1.0 {
            return Ok(());
        }
        let u = self.need_unit()?;
        self.open(FrameKind::Repeat {
            nx: nx as usize,
            ny: ny as usize,
            dx: dx * u,
            dy: dy * u,
        })
    }

    fn close_repeat(&mut self) -> Res {
        let f = self.frames.pop().unwrap_or_default();
        let FrameKind::Repeat { nx, ny, dx, dy } = f.kind else {
            return Err("niespodziewany koniec powtórzenia SR".into());
        };
        let pts: usize = f.ops.iter().map(Op::points).sum();
        self.count(pts.saturating_mul(nx * ny))?;
        for i in 0..nx {
            for j in 0..ny {
                let d = Vec2::new(i as f64 * dx, j as f64 * dy);
                self.append(&f, Affine::translate(d), true)?;
            }
        }
        Ok(())
    }

    /// Dokłada kopię rysunku bloku albo powtórzenia do bieżącej ramki.
    fn append(&mut self, f: &Frame, t: Affine, dark: bool) -> Res {
        for o in &f.ops {
            let rings = map_rings(&o.rings, t);
            check_range(&rings)?;
            let op = Op {
                dark: o.dark == dark,
                rings,
                region: o.region,
            };
            self.top().ops.push(op);
        }
        let fl: Vec<_> = f.flashes.iter().map(|(p, d)| (t * *p, *d)).collect();
        self.top().flashes.extend(fl);
        Ok(())
    }

    fn count(&mut self, n: usize) -> Res {
        self.points = self.points.saturating_add(n);
        if self.points > MAX_POINTS {
            return Err("rysunek jest zbyt duży (powtórzenia SR albo bloki)".into());
        }
        Ok(())
    }

    // ---------- polecenia G, D, M ----------

    fn word(&mut self, raw: &str) -> Res {
        if let Some(c) = raw.strip_prefix("G04").or_else(|| raw.strip_prefix("G4 ")) {
            // atrybuty X2 w komentarzach plików X1
            if let Some(a) = c.trim().strip_prefix("#@!") {
                let a: String = a.chars().filter(|c| !c.is_whitespace()).collect();
                if let Some(a) = a.strip_prefix("TF") {
                    self.file_attribute(a);
                }
            }
            return Ok(());
        }
        let s: String = raw.chars().filter(|c| !c.is_whitespace()).collect();
        if s.is_empty() {
            return Ok(());
        }
        let words = letters(&s)?;
        let int = |t: &str| {
            t.parse::<u32>()
                .map_err(|_| format!("niepoprawne polecenie „{}”", short(&s)))
        };
        let (mut x, mut y, mut i, mut j) = (None, None, None, None);
        let mut op = None;
        for (c, v) in &words {
            match c {
                'G' => self.g_code(int(v)?)?,
                'X' => x = Some(self.coord(v, false)?),
                'Y' => y = Some(self.coord(v, true)?),
                'I' => i = Some(self.coord(v, false)?),
                'J' => j = Some(self.coord(v, true)?),
                'D' => match int(v)? {
                    n @ 1..=3 => op = Some(n),
                    n if n >= 10 => self.current = Some(n),
                    n => return Err(format!("nieznane polecenie D{n:02}")),
                },
                'M' => match int(v)? {
                    0 | 2 => self.done = true,
                    1 => {}
                    n => return Err(format!("nieznane polecenie M{n:02}")),
                },
                'N' => {}
                _ => return Err(format!("nieznane polecenie „{}”", short(&s))),
            }
        }
        let has = x.is_some() || y.is_some();
        if op.is_none() && !has {
            return Ok(());
        }
        // stary zapis bez kodu D: obowiązuje ostatnia operacja
        let op = op
            .or(self.op)
            .ok_or("współrzędne bez polecenia D01, D02 albo D03")?;
        self.op = Some(op);
        let to = if self.absolute {
            Point::new(x.unwrap_or(self.pos.x), y.unwrap_or(self.pos.y))
        } else {
            self.pos + Vec2::new(x.unwrap_or(0.0), y.unwrap_or(0.0))
        };
        if to.x.abs() > bc_geom::MAX_COORD || to.y.abs() > bc_geom::MAX_COORD {
            return Err("współrzędna poza zakresem".into());
        }
        let from = std::mem::replace(&mut self.pos, to);
        match op {
            1 => {
                let off = Vec2::new(i.unwrap_or(0.0), j.unwrap_or(0.0));
                self.draw(from, to, off, has)
            }
            2 => {
                if let Some(r) = &mut self.region {
                    r.push(vec![to]);
                }
                Ok(())
            }
            _ => self.flash(to),
        }
    }

    fn g_code(&mut self, n: u32) -> Res {
        match n {
            0 | 1 => self.interp = Interp::Line,
            2 => self.interp = Interp::Cw,
            3 => self.interp = Interp::Ccw,
            36 => {
                if self.region.is_some() {
                    return Err("G36 wewnątrz regionu".into());
                }
                self.region = Some(Vec::new());
            }
            37 => {
                let r = self.region.take().ok_or("G37 bez G36")?;
                for ring in r.into_iter().filter(|r| r.len() >= 3) {
                    self.push(vec![ring], true)?;
                }
            }
            54 | 55 => {}
            70 => self.unit = Some(25.4),
            71 => self.unit = Some(1.0),
            74 => self.multi = Some(false),
            75 => self.multi = Some(true),
            90 => self.absolute = true,
            91 => self.absolute = false,
            _ => return Err(format!("nieobsługiwane polecenie G{n:02}")),
        }
        Ok(())
    }

    /// Liczba z pliku → mm wg formatu FS.
    fn coord(&self, s: &str, is_y: bool) -> Res<f64> {
        let bad = || format!("niepoprawna współrzędna „{}”", short(s));
        let (fx, fy) = self
            .format
            .ok_or("współrzędne przed formatem (brak polecenia FS)")?;
        let unit = self.need_unit()?;
        if s.contains('.') {
            return Ok(number(s)? * unit);
        }
        let f = if is_y { fy } else { fx };
        let (sign, digits) = match s.as_bytes().first() {
            Some(b'-') => (-1.0, &s[1..]),
            Some(b'+') => (1.0, &s[1..]),
            _ => (1.0, s),
        };
        if digits.is_empty() || digits.len() > 15 || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return Err(bad());
        }
        let mut v: f64 = digits.parse().map_err(|_| bad())?;
        if self.trailing {
            v *= 10f64.powi((f.int + f.dec) as i32 - digits.len() as i32);
        }
        Ok(sign * v / 10f64.powi(f.dec as i32) * unit)
    }

    /// Macierz apertury: odbicie, obrót, skala (LM, LR, LS), potem położenie.
    fn placement(&self, at: Point) -> Affine {
        let m = |b: bool| if b { -1.0 } else { 1.0 };
        Affine::translate(at.to_vec2())
            * Affine::scale(self.scale)
            * Affine::rotate(self.rotation.to_radians())
            * Affine::scale_non_uniform(m(self.mirror.0), m(self.mirror.1))
    }

    fn aperture(&self) -> Res<(u32, &Aperture)> {
        let n = self
            .current
            .ok_or("nie wybrano apertury (brak polecenia Dnn)")?;
        let a = self
            .apertures
            .get(&n)
            .ok_or_else(|| format!("apertura D{n} nie jest zdefiniowana"))?;
        Ok((n, a))
    }

    fn push(&mut self, rings: Vec<Ring>, region: bool) -> Res {
        check_range(&rings)?;
        self.count(rings.iter().map(Vec::len).sum())?;
        let dark = self.dark;
        self.top().ops.push(Op {
            dark,
            rings,
            region,
        });
        Ok(())
    }

    fn flash(&mut self, at: Point) -> Res {
        if self.region.is_some() {
            return Err("D03 wewnątrz regionu".into());
        }
        if self.pen.is_some() {
            return Ok(()); // obrys tworzą tylko linie i regiony
        }
        let t = self.placement(at);
        match self.aperture()?.1.clone() {
            Aperture::Shape { rings, size, .. } => {
                if self.dark {
                    let d = size * self.scale;
                    self.top().flashes.push((at, d));
                }
                self.push(map_rings(&rings, t), false)
            }
            Aperture::Block(f) => {
                self.count(f.ops.iter().map(Op::points).sum())?;
                let dark = self.dark;
                self.append(&f, t, dark)
            }
        }
    }

    fn draw(&mut self, from: Point, to: Point, off: Vec2, has: bool) -> Res {
        let pts = match self.interp {
            Interp::Line => vec![from, to],
            i => self.arc(from, to, off, i == Interp::Ccw)?,
        };
        if let Some(r) = &mut self.region {
            if !has {
                return Ok(());
            }
            if r.is_empty() {
                r.push(vec![from]);
            }
            let n = pts.len();
            r.last_mut().expect("kontur").extend(&pts[1..]);
            return self.count(n);
        }
        let outline = match self.pen {
            Some(d) => circle(Point::ORIGIN, d),
            None => {
                let t = self.placement(Point::ORIGIN);
                match self.aperture()? {
                    (
                        _,
                        Aperture::Shape {
                            outline: Some(o), ..
                        },
                    ) => o.iter().map(|p| t * *p).collect(),
                    (n, _) => {
                        return Err(format!(
                            "linia rysowana aperturą D{n} (makro albo blok) nie jest obsługiwana"
                        ))
                    }
                }
            }
        };
        for w in pts.windows(2) {
            let mut all: Vec<Point> = Vec::with_capacity(outline.len() * 2);
            all.extend(outline.iter().map(|p| *p + w[0].to_vec2()));
            all.extend(outline.iter().map(|p| *p + w[1].to_vec2()));
            let h = hull(all);
            if !h.is_empty() {
                self.push(vec![h], false)?;
            }
        }
        Ok(())
    }

    /// Łuk jako łamana (z punktem początkowym i końcowym).
    fn arc(&mut self, from: Point, to: Point, off: Vec2, ccw: bool) -> Res<Vec<Point>> {
        use std::f64::consts::{FRAC_PI_2, TAU};
        let sweep_of = |c: Point| {
            let a0 = (from - c).atan2();
            let mut s = (to - c).atan2() - a0;
            if ccw {
                while s < 0.0 {
                    s += TAU;
                }
            } else {
                while s > 0.0 {
                    s -= TAU;
                }
            }
            (a0, s)
        };
        let miss = |c: Point| ((from - c).hypot() - (to - c).hypot()).abs();
        let multi = match self.multi {
            Some(m) => m,
            None => {
                self.warn("łuk bez polecenia G74 albo G75 — przyjęto G75");
                true
            }
        };
        let same = (to - from).hypot() < 1e-9;
        let (c, a0, sweep) = if multi {
            let c = from + off;
            let (a0, mut s) = sweep_of(c);
            if same {
                s = if ccw { TAU } else { -TAU };
            }
            (c, a0, s)
        } else {
            if same {
                return Ok(vec![from, to]);
            }
            // G74: I, J bez znaku; łuk nie większy od ćwiartki
            let (i, j) = (off.x.abs(), off.y.abs());
            [(i, j), (-i, j), (i, -j), (-i, -j)]
                .iter()
                .map(|(x, y)| from + Vec2::new(*x, *y))
                .map(|c| (c, sweep_of(c)))
                .filter(|(_, (_, s))| s.abs() <= FRAC_PI_2 + 0.01)
                .min_by(|a, b| miss(a.0).total_cmp(&miss(b.0)))
                .map(|(c, (a0, s))| (c, a0, s))
                .ok_or("łuk G74 bez pasującego środka")?
        };
        let (r0, r1) = ((from - c).hypot(), (to - c).hypot());
        if r0 < 1e-9 || r1 < 1e-9 {
            return Ok(vec![from, to]);
        }
        if (r0 - r1).abs() > 0.05 + 0.02 * r0 {
            return Err("łuk: początek i koniec leżą w różnej odległości od środka".into());
        }
        let step = TAU / sides(r0.max(r1)) as f64;
        let n = (sweep.abs() / step).ceil().max(1.0) as usize;
        let mut out = vec![from];
        for k in 1..n {
            let f = k as f64 / n as f64;
            let (r, a) = (r0 + (r1 - r0) * f, a0 + sweep * f);
            out.push(c + Vec2::new(r * a.cos(), r * a.sin()));
        }
        out.push(to);
        Ok(out)
    }
}

fn map_rings(rings: &[Ring], t: Affine) -> Vec<Ring> {
    rings
        .iter()
        .map(|r| r.iter().map(|p| t * *p).collect())
        .collect()
}

fn check_range(rings: &[Ring]) -> Res {
    let ok = |v: f64| v.is_finite() && v.abs() <= bc_geom::MAX_COORD;
    if rings.iter().flatten().all(|p| ok(p.x) && ok(p.y)) {
        Ok(())
    } else {
        Err("geometria poza zakresem".into())
    }
}

fn newlines(s: &str) -> usize {
    s.bytes().filter(|b| *b == b'\n').count()
}

fn short(s: &str) -> String {
    s.trim().chars().take(24).collect()
}

fn number(s: &str) -> Res<f64> {
    s.parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && v.abs() <= RAW_LIMIT)
        .ok_or_else(|| format!("niepoprawna liczba „{}”", short(s)))
}

/// Dzieli „X100Y-20D01” na pary (litera, wartość).
fn letters(s: &str) -> Res<Vec<(char, &str)>> {
    let mut out = Vec::new();
    let mut it = s.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        if !c.is_ascii_alphabetic() {
            return Err(format!("nieznane polecenie „{}”", short(s)));
        }
        let a = i + 1;
        let mut b = a;
        while let Some((k, d)) = it.peek() {
            if !(d.is_ascii_digit() || matches!(d, '+' | '-' | '.')) {
                break;
            }
            b = k + 1;
            it.next();
        }
        out.push((c.to_ascii_uppercase(), &s[a..b]));
    }
    Ok(out)
}
