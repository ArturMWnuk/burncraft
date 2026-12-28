//! Układ tekstu: kształtowanie, wiersze, ramka, ścieżka, wypaczenie i spawanie (ADR 0019).

use std::collections::HashMap;
use std::sync::Arc;

use bc_doc::text::{Align, Flow, FontRef, Run, TextSpec};
use bc_geom::{Affine, BezPath, ParamCurve, PathEl, Point, Rect, Vec2};
use rustybuzz::{Direction, UnicodeBuffer};

use crate::library::{Entry, Face, Library};
use crate::TextError;

/// Ułożony wiersz.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub text: String,
    /// Początek linii bazowej.
    pub x: f64,
    pub y: f64,
    /// Suma odstępów liter bez spacji na końcu.
    pub width: f64,
    /// Zakres znaków w całym tekście.
    pub start: usize,
    pub end: usize,
}

/// Miejsce kursora przed znakiem `index` (ostatnie: za tekstem).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Caret {
    pub index: usize,
    pub x: f64,
    pub y: f64,
    pub height: f64,
    /// Kierunek pisania, radiany.
    pub angle: f64,
}

#[derive(Debug, Clone, Default)]
pub struct Laid {
    pub path: BezPath,
    pub lines: Vec<Line>,
    pub carets: Vec<Caret>,
    /// Znaki, których font nie ma; nic nie jest za nie rysowane.
    pub missing: Vec<char>,
    /// Tekst nie mieści się w ramce albo na ścieżce.
    pub overflow: bool,
}

/// Wysokości fontu w mm dla danego fragmentu.
#[derive(Debug, Clone, Copy)]
struct Metrics {
    cap: f64,
    line: f64,
}

/// Najmniejsza część tekstu, której nie wolno dzielić (litera, ligatura).
#[derive(Debug, Clone)]
struct Cluster {
    start: usize,
    chars: usize,
    advance: f64,
    path: BezPath,
    /// Kontur zamknięty, który można spawać.
    outline: bool,
    space: bool,
    rtl: bool,
    /// Po tym znaku wolno złamać wiersz.
    breaks: bool,
    m: Metrics,
}

struct Pen(BezPath);

impl ttf_parser::OutlineBuilder for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to((f64::from(x), f64::from(y)));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to((f64::from(x), f64::from(y)));
    }
    fn quad_to(&mut self, a: f32, b: f32, x: f32, y: f32) {
        self.0
            .quad_to((f64::from(a), f64::from(b)), (f64::from(x), f64::from(y)));
    }
    fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
        self.0.curve_to(
            (f64::from(a), f64::from(b)),
            (f64::from(c), f64::from(d)),
            (f64::from(x), f64::from(y)),
        );
    }
    fn close(&mut self) {
        self.0.close_path();
    }
}

fn rtl_char(c: char) -> bool {
    matches!(u32::from(c), 0x590..=0x8FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFC)
}

struct Shaper<'a> {
    lib: &'a Library,
    fonts: HashMap<FontRef, Arc<Entry>>,
    missing: Vec<char>,
}

impl Shaper<'_> {
    fn entry(&mut self, f: &FontRef) -> Result<Arc<Entry>, TextError> {
        if let Some(e) = self.fonts.get(f) {
            return Ok(e.clone());
        }
        let e = self.lib.entry(f)?;
        self.fonts.insert(f.clone(), e.clone());
        Ok(e)
    }

    fn miss(&mut self, c: char) {
        if !c.is_whitespace() && !c.is_control() && !self.missing.contains(&c) {
            self.missing.push(c);
        }
    }

    fn metrics(&mut self, r: &Run) -> Result<Metrics, TextError> {
        let e = self.entry(&r.font)?;
        Ok(match &e.face {
            Face::Stroke(f, _) => Metrics {
                cap: r.size,
                line: f.line / f.cap * r.size,
            },
            Face::OpenType(d, i) => {
                let d = d
                    .get()
                    .ok_or_else(|| TextError::MissingFont(r.font.to_string()))?;
                let face = ttf_parser::Face::parse(&d, *i)
                    .map_err(|e| TextError::BadFont(format!("{}: {e}", r.font)))?;
                let line = f64::from(face.ascender()) - f64::from(face.descender())
                    + f64::from(face.line_gap());
                let line = if line > 0.0 {
                    line
                } else {
                    1.2 * f64::from(face.units_per_em())
                };
                Metrics {
                    cap: r.size,
                    line: line * r.size / cap_height(&face),
                }
            }
        })
    }

    /// Kształtuje fragment jednego wiersza w jednym stylu. Wynik w kolejności logicznej.
    fn shape(
        &mut self,
        r: &Run,
        text: &[char],
        start: usize,
        o: Options,
        out: &mut Vec<Cluster>,
    ) -> Result<(), TextError> {
        let e = self.entry(&r.font)?;
        let m = self.metrics(r)?;
        match &e.face {
            Face::Stroke(f, _) => {
                let k = r.size / f.cap;
                let gap = f.glyph(' ').map_or(f.cap * 0.5, |g| g.advance);
                for (i, c) in text.iter().enumerate() {
                    let g = f.glyph(*c);
                    if g.is_none() {
                        self.miss(*c);
                    }
                    let mut advance = g.map_or(gap, |g| g.advance);
                    if let (true, Some(n)) = (r.kerning && o.kerning, text.get(i + 1)) {
                        advance -= f.kern.get(&(*c, *n)).copied().unwrap_or(0.0);
                    }
                    let mut path = BezPath::new();
                    for s in g.iter().flat_map(|g| &g.strokes) {
                        path.extend(s.iter());
                    }
                    path.apply_affine(Affine::scale(k));
                    out.push(cluster(start + i, 1, advance * k, path, f.outline, *c, m));
                }
            }
            Face::OpenType(d, i) => {
                let d = d
                    .get()
                    .ok_or_else(|| TextError::MissingFont(r.font.to_string()))?;
                let face = rustybuzz::Face::from_slice(&d, *i)
                    .ok_or_else(|| TextError::BadFont(r.font.to_string()))?;
                let k = r.size / cap_height(&face);
                let mut features = Vec::new();
                for (on, tags) in [
                    (r.kerning && o.kerning, &["kern"][..]),
                    (r.ligatures && o.ligatures, &["liga", "clig", "calt"][..]),
                ] {
                    if !on {
                        for t in tags {
                            features.push(feature(&format!("-{t}"))?);
                        }
                    }
                }
                for f in &r.features {
                    features.push(feature(f)?);
                }
                let mut b = UnicodeBuffer::new();
                for (i, c) in text.iter().enumerate() {
                    b.add(*c, i as u32);
                }
                b.guess_segment_properties();
                let rtl = text.iter().copied().any(rtl_char);
                b.set_direction(if rtl {
                    Direction::RightToLeft
                } else {
                    Direction::LeftToRight
                });
                let g = rustybuzz::shape(&face, &features, b);
                // glify o tym samym numerze znaku tworzą jedną całość
                let mut parts: Vec<(usize, f64, BezPath)> = Vec::new();
                for (info, pos) in g.glyph_infos().iter().zip(g.glyph_positions()) {
                    let at = info.cluster as usize;
                    if parts.last().is_none_or(|p| p.0 != at) {
                        parts.push((at, 0.0, BezPath::new()));
                    }
                    let Some(p) = parts.last_mut() else { continue };
                    if info.glyph_id == 0 {
                        self.miss(text[at]);
                    } else {
                        let mut pen = Pen(BezPath::new());
                        face.outline_glyph(ttf_parser::GlyphId(info.glyph_id as u16), &mut pen);
                        let shift =
                            Vec2::new(p.1 + f64::from(pos.x_offset), f64::from(pos.y_offset));
                        pen.0.apply_affine(Affine::translate(shift));
                        p.2.extend(pen.0);
                    }
                    p.1 += f64::from(pos.x_advance);
                }
                parts.sort_by_key(|p| p.0);
                for i in 0..parts.len() {
                    let end = parts.get(i + 1).map_or(text.len(), |p| p.0);
                    let (at, adv, path) = &mut parts[i];
                    path.apply_affine(Affine::scale(k));
                    let path = std::mem::take(path);
                    out.push(cluster(
                        start + *at,
                        end - *at,
                        *adv * k,
                        path,
                        true,
                        text[*at],
                        m,
                    ));
                }
            }
        }
        Ok(())
    }
}

/// Co wolno kształtowaniu w tym układzie.
#[derive(Clone, Copy)]
struct Options {
    kerning: bool,
    ligatures: bool,
}

fn cluster(
    start: usize,
    chars: usize,
    advance: f64,
    path: BezPath,
    outline: bool,
    c: char,
    m: Metrics,
) -> Cluster {
    let space = c.is_whitespace();
    Cluster {
        start,
        chars,
        advance,
        path,
        outline,
        space,
        rtl: rtl_char(c),
        // twarda spacja nie łamie wiersza
        breaks: (space && c != '\u{a0}' && c != '\u{202f}') || matches!(c, '-' | '–' | '\u{ad}'),
        m,
    }
}

fn feature(s: &str) -> Result<rustybuzz::Feature, TextError> {
    let bad = || TextError::Invalid(format!("features: niepoprawna cecha OpenType „{s}”"));
    let tag = s
        .trim_start_matches(['-', '+'])
        .split('=')
        .next()
        .unwrap_or("");
    if tag.len() != 4 || !tag.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err(bad());
    }
    s.parse().map_err(|_| bad())
}

/// Wysokość wielkiej litery w jednostkach fontu.
fn cap_height(face: &ttf_parser::Face) -> f64 {
    face.capital_height()
        .filter(|v| *v > 0)
        .map(f64::from)
        .or_else(|| {
            let g = face.glyph_index('H')?;
            Some(f64::from(face.glyph_bounding_box(g)?.y_max)).filter(|v| *v > 0.0)
        })
        .unwrap_or(0.7 * f64::from(face.units_per_em()))
}

/// Wiersz przed ustawieniem: części tekstu i to, czy kończy akapit.
struct Row {
    items: Vec<Cluster>,
    start: usize,
    last: bool,
    m: Metrics,
}

impl Row {
    /// Części bez spacji na końcu.
    fn inked(&self) -> usize {
        self.items
            .iter()
            .rposition(|c| !c.space)
            .map_or(0, |i| i + 1)
    }
}

fn wrap(
    items: Vec<Cluster>,
    max: f64,
    len: impl Fn(&Cluster) -> f64,
    gap: f64,
) -> Vec<Vec<Cluster>> {
    let mut rows = Vec::new();
    let mut row: Vec<Cluster> = Vec::new();
    let mut x = 0.0;
    for c in items {
        let w = len(&c);
        if !c.space && !row.is_empty() && x + w > max + 1e-9 {
            // od ostatniego miejsca, gdzie wolno złamać; inaczej w środku słowa
            let at = row
                .iter()
                .rposition(|c| c.breaks)
                .map_or(row.len(), |i| i + 1);
            let rest = row.split_off(at);
            rows.push(std::mem::replace(&mut row, rest));
            x = row.iter().map(|c| len(c) + gap).sum();
        }
        x += w + gap;
        row.push(c);
    }
    rows.push(row);
    rows
}

fn rows_of(
    items: Vec<Cluster>,
    start: usize,
    empty: Metrics,
    limit: Option<f64>,
    vertical: bool,
    gap: f64,
) -> Vec<Row> {
    let parts = match limit {
        Some(max) if vertical => wrap(items, max, |c| c.m.line, gap),
        Some(max) => wrap(items, max, |c| c.advance, gap),
        None => vec![items],
    };
    let n = parts.len();
    parts
        .into_iter()
        .enumerate()
        .map(|(i, items)| Row {
            start: items.first().map_or(start, |c| c.start),
            last: i + 1 == n,
            m: items
                .iter()
                .map(|c| c.m)
                .reduce(|a, b| Metrics {
                    cap: a.cap.max(b.cap),
                    line: a.line.max(b.line),
                })
                .unwrap_or(empty),
            items,
        })
        .collect()
}

/// Ustawione kontury przed spawaniem i wypaczeniem.
#[derive(Default)]
struct Placed {
    outlines: Vec<BezPath>,
    strokes: Vec<BezPath>,
}

impl Placed {
    fn put(&mut self, c: &Cluster, a: Affine) {
        if c.path.elements().is_empty() {
            return;
        }
        let p = a * c.path.clone();
        if c.outline {
            self.outlines.push(p);
        } else {
            self.strokes.push(p);
        }
    }
}

/// Układa tekst. `path` to ścieżka dla [`Flow::Path`], w układzie tekstu.
pub fn layout(lib: &Library, spec: &TextSpec, path: Option<&BezPath>) -> Result<Laid, TextError> {
    spec.validate().map_err(TextError::Invalid)?;
    let on_path = matches!(spec.flow, Flow::Path { .. });
    let vertical = spec.vertical && !on_path;
    let gap = spec.letter_spacing;
    let limit = match spec.flow {
        Flow::Frame { h, .. } if vertical => Some(h),
        Flow::Frame { w, .. } => Some(w),
        _ => None,
    };
    let mut s = Shaper {
        lib,
        fonts: HashMap::new(),
        missing: Vec::new(),
    };
    let o = Options {
        kerning: !vertical,
        ligatures: !vertical && gap == 0.0,
    };

    // ---------- wiersze ----------
    let mut rows: Vec<Row> = Vec::new();
    let mut items: Vec<Cluster> = Vec::new();
    let (mut pos, mut start) = (0, 0);
    for (n, r) in spec.runs.iter().enumerate() {
        let m = s.metrics(r)?;
        let chars: Vec<char> = r.text.chars().collect();
        let mut from = 0;
        for (i, c) in chars.iter().enumerate() {
            if *c == '\n' {
                s.shape(r, &chars[from..i], pos + from, o, &mut items)?;
                let done = std::mem::take(&mut items);
                rows.extend(rows_of(done, start, m, limit, vertical, gap));
                from = i + 1;
                start = pos + from;
            }
        }
        s.shape(r, &chars[from..], pos + from, o, &mut items)?;
        pos += chars.len();
        if n + 1 == spec.runs.len() {
            let done = std::mem::take(&mut items);
            rows.extend(rows_of(done, start, m, limit, vertical, gap));
        }
    }

    // ---------- ustawienie ----------
    let mut out = Laid {
        missing: s.missing,
        ..Laid::default()
    };
    let mut placed = Placed::default();
    if vertical {
        columns(spec, &rows, &mut out, &mut placed);
    } else {
        let track = match spec.flow {
            Flow::Path { offset, flip, .. } => {
                let p = path.ok_or_else(|| TextError::Invalid("brak ścieżki tekstu".into()))?;
                Some(Track::new(p, offset, flip)?)
            }
            _ => None,
        };
        lines(spec, &rows, track.as_ref(), &mut out, &mut placed);
    }
    let text: Vec<char> = spec.plain().chars().collect();
    for l in &mut out.lines {
        l.text = text[l.start..l.end].iter().collect();
    }

    // ---------- kontury ----------
    if spec.weld && !placed.outlines.is_empty() {
        placed.outlines = bc_geom::ops::boolean(&placed.outlines, &[], bc_geom::ops::BoolOp::Union)
            .map_err(|e| TextError::Invalid(e.to_string()))?;
    }
    for p in placed.outlines.into_iter().chain(placed.strokes) {
        out.path.extend(p);
    }
    if let Some(w) = &spec.warp {
        out.path = fill_shape(&out.path, &w.shape)?;
    }
    Ok(out)
}

fn lines(
    spec: &TextSpec,
    rows: &[Row],
    track: Option<&Track>,
    out: &mut Laid,
    placed: &mut Placed,
) {
    let gap = spec.letter_spacing;
    let frame = match spec.flow {
        Flow::Frame { w, h } => Some((w, h)),
        _ => None,
    };
    // szerokość do wyrównania: ramka albo długość ścieżki
    let room = frame.map(|f| f.0).or(track.map(|t| t.len));
    let mut y = 0.0;
    for (i, r) in rows.iter().enumerate() {
        if i > 0 {
            y -= r.m.line * spec.line_spacing;
        } else if frame.is_some() {
            y = -r.m.cap;
        }
        let n = r.inked();
        let ink = &r.items[..n];
        let mut width =
            ink.iter().map(|c| c.advance).sum::<f64>() + gap * n.saturating_sub(1) as f64;
        let spaces = ink.iter().filter(|c| c.space).count();
        let mut stretch = 0.0;
        if let (Align::Justify, Some((w, _)), false, true) = (spec.align, frame, r.last, spaces > 0)
        {
            stretch = (w - width).max(0.0) / spaces as f64;
            width += stretch * spaces as f64;
        }
        // na ścieżce zamkniętej nadmiar zachodzi na początek tekstu
        out.overflow |= track.is_some_and(|t| t.closed && width > t.len + 1e-9);
        let x0 = match (spec.align, room) {
            (Align::Left | Align::Justify, _) => 0.0,
            (Align::Center, None) => -width / 2.0,
            (Align::Right, None) => -width,
            (Align::Center, Some(w)) => (w - width) / 2.0,
            (Align::Right, Some(w)) => w - width,
        };
        let caret = |out: &mut Laid, index: usize, x: f64| {
            let at = match track {
                Some(t) => t.at(x),
                None => Some((Point::new(x, 0.0), 0.0)),
            };
            if let Some((p, angle)) = at {
                let q = p + Vec2::new(-angle.sin(), angle.cos()) * y;
                out.carets.push(Caret {
                    index,
                    x: q.x,
                    y: q.y,
                    height: r.m.cap,
                    angle,
                });
            }
        };
        // pismo od prawej do lewej: części ustawiane od końca
        let rtl = r.items.iter().any(|c| c.rtl);
        let order: Vec<usize> = if rtl {
            (0..n).rev().chain(n..r.items.len()).collect()
        } else {
            (0..r.items.len()).collect()
        };
        let mut x = x0;
        for i in order {
            let c = &r.items[i];
            let adv = c.advance + if c.space && i < n { stretch } else { 0.0 };
            for k in 0..c.chars {
                // ligatura dzieli swoją szerokość między litery
                let part = adv * k as f64 / c.chars as f64;
                caret(
                    out,
                    c.start + k,
                    if rtl { x + adv - part } else { x + part },
                );
            }
            match track {
                None => placed.put(c, Affine::translate((x, y))),
                Some(t) => match t.at(x + c.advance / 2.0) {
                    Some((p, angle)) => placed.put(
                        c,
                        Affine::translate(p.to_vec2())
                            * Affine::rotate(angle)
                            * Affine::translate((-c.advance / 2.0, y)),
                    ),
                    None => out.overflow |= !c.space,
                },
            }
            x += adv + gap;
        }
        if r.last {
            let index = r.items.last().map_or(r.start, |c| c.start + c.chars);
            let x = if rtl {
                x0
            } else if r.items.is_empty() {
                x
            } else {
                x - gap
            };
            caret(out, index, x);
        }
        out.lines.push(Line {
            text: String::new(),
            x: x0,
            y,
            width,
            start: r.start,
            end: ink.last().map_or(r.start, |c| c.start + c.chars),
        });
    }
    if let Some((w, h)) = frame {
        out.overflow |= -y > h + 1e-9 || out.lines.iter().any(|l| l.width > w + 1e-9);
    }
    out.carets.sort_by_key(|c| c.index);
}

fn columns(spec: &TextSpec, rows: &[Row], out: &mut Laid, placed: &mut Placed) {
    let gap = spec.letter_spacing;
    let frame = match spec.flow {
        Flow::Frame { w, h } => Some((w, h)),
        _ => None,
    };
    let widest = |r: &Row| r.items.iter().map(|c| c.advance).fold(0.0, f64::max);
    // oś pierwszej kolumny: litery są środkowane względem niej
    let first = rows.first().map_or(0.0, |r| widest(r) / 2.0);
    let mut axis = frame.map_or(first, |f| f.0 - first);
    for (i, r) in rows.iter().enumerate() {
        if i > 0 {
            axis -= r.m.line * spec.line_spacing;
        }
        let n = r.inked();
        let height =
            r.items[..n].iter().map(|c| c.m.line).sum::<f64>() + gap * n.saturating_sub(1) as f64;
        let top = match (spec.align, frame) {
            (Align::Left | Align::Justify, _) => 0.0,
            (Align::Center, None) => height / 2.0,
            (Align::Right, None) => height,
            (Align::Center, Some((_, h))) => (height - h) / 2.0,
            (Align::Right, Some((_, h))) => height - h,
        };
        let y0 = top - if frame.is_some() { r.m.cap } else { 0.0 };
        let left = axis - widest(r) / 2.0;
        let mut y = y0;
        let caret = |index: usize, x: f64, y: f64, height: f64| Caret {
            index,
            x,
            y,
            height,
            angle: 0.0,
        };
        for c in &r.items {
            let x = axis - c.advance / 2.0;
            placed.put(c, Affine::translate((x, y)));
            for k in 0..c.chars {
                let dx = c.advance * k as f64 / c.chars as f64;
                out.carets.push(caret(c.start + k, x + dx, y, c.m.cap));
            }
            y -= c.m.line + gap;
        }
        if r.last {
            let index = r.items.last().map_or(r.start, |c| c.start + c.chars);
            out.carets.push(caret(index, left, y, r.m.cap));
        }
        out.lines.push(Line {
            text: String::new(),
            x: left,
            y: y0,
            width: height,
            start: r.start,
            end: r.items[..n].last().map_or(r.start, |c| c.start + c.chars),
        });
    }
    if let Some((_, h)) = frame {
        let left = rows.last().map_or(0.0, |r| axis - widest(r) / 2.0);
        out.overflow = left < -1e-9 || out.lines.iter().any(|l| l.width > h + 1e-9);
    }
}

/// Ścieżka z szybkim odczytem punktu w danej odległości.
struct Track {
    segs: Vec<(f64, BezPath)>,
    len: f64,
    offset: f64,
    closed: bool,
}

impl Track {
    fn new(p: &BezPath, offset: f64, flip: bool) -> Result<Track, TextError> {
        // tekst biegnie po pierwszym konturze
        let sub = bc_geom::subpaths(p)
            .into_iter()
            .next()
            .ok_or_else(|| TextError::Invalid("ścieżka tekstu jest pusta".into()))?;
        let closed = bc_geom::is_closed(&sub);
        let sub = if flip {
            bc_geom::ops::reverse(&sub)
        } else {
            sub
        };
        let mut segs = Vec::new();
        let mut len = 0.0;
        for s in sub.segments() {
            let mut b = BezPath::new();
            b.move_to(s.start());
            b.push(s.as_path_el());
            let l = bc_geom::shaping::length(&b);
            if l > 1e-9 {
                segs.push((len, b));
                len += l;
            }
        }
        if segs.is_empty() {
            return Err(TextError::Invalid("ścieżka tekstu nie ma długości".into()));
        }
        Ok(Track {
            segs,
            len,
            offset,
            closed,
        })
    }

    fn at(&self, s: f64) -> Option<(Point, f64)> {
        let mut s = s + self.offset;
        if self.closed {
            s = s.rem_euclid(self.len);
        } else if s < -1e-9 || s > self.len + 1e-9 {
            return None;
        }
        let i = self.segs.partition_point(|g| g.0 <= s).max(1) - 1;
        bc_geom::shaping::point_at_length(&self.segs[i].1, s - self.segs[i].0)
    }
}

/// Dolna i górna krawędź kształtu w danym x.
struct Envelope {
    edges: Vec<(Point, Point)>,
    b: Rect,
}

impl Envelope {
    fn new(shape: &str) -> Result<Envelope, TextError> {
        let bad =
            || TextError::Invalid("wypaczenie: kształt musi być zamknięty i mieć pole".into());
        let p = bc_geom::parse_svg_path(shape).map_err(|e| TextError::Invalid(e.to_string()))?;
        let subs = bc_geom::subpaths(&p);
        if subs.is_empty() || !subs.iter().all(bc_geom::is_closed) {
            return Err(bad());
        }
        let b = bc_geom::bbox(&p).ok_or_else(bad)?;
        if b.width() < 1e-6 || b.height() < 1e-6 {
            return Err(bad());
        }
        let tol = (b.width().max(b.height()) * 1e-4).max(1e-4);
        let order = |a: Point, b: Point| if a.x <= b.x { (a, b) } else { (b, a) };
        let mut edges = Vec::new();
        for l in bc_geom::flatten(&p, tol) {
            edges.extend(l.windows(2).map(|w| order(w[0], w[1])));
            if let (Some(a), Some(z)) = (l.first(), l.last()) {
                edges.push(order(*a, *z));
            }
        }
        Ok(Envelope { edges, b })
    }

    fn at(&self, x: f64) -> (f64, f64) {
        let mut r = (f64::MAX, f64::MIN);
        let mut add = |y: f64| r = (r.0.min(y), r.1.max(y));
        for (a, b) in &self.edges {
            if x < a.x || x > b.x {
                continue;
            }
            let w = b.x - a.x;
            if w < 1e-12 {
                add(a.y);
                add(b.y);
            } else {
                add(a.y + (b.y - a.y) * (x - a.x) / w);
            }
        }
        if r.0 > r.1 {
            let c = self.b.center().y;
            return (c, c);
        }
        r
    }
}

/// Rozciąga kontury na cały kształt: szerokość na szerokość, wysokość między brzegami.
fn fill_shape(p: &BezPath, shape: &str) -> Result<BezPath, TextError> {
    let e = Envelope::new(shape)?;
    let Some(from) = bc_geom::bbox(p) else {
        return Ok(BezPath::new());
    };
    let (w, h) = (from.width().max(1e-9), from.height().max(1e-9));
    let map = |q: Point| {
        let x = e.b.x0 + (q.x - from.x0) / w * e.b.width();
        let (lo, hi) = e.at(x.clamp(e.b.x0, e.b.x1));
        Point::new(x, lo + (q.y - from.y0) / h * (hi - lo))
    };
    let step = w.max(h) / 64.0;
    let mut out = BezPath::new();
    for sub in bc_geom::subpaths(p) {
        let mut first = true;
        for s in sub.segments() {
            if first {
                out.move_to(map(s.start()));
                first = false;
            }
            let c = s.to_cubic();
            let len = (c.p1 - c.p0).hypot() + (c.p2 - c.p1).hypot() + (c.p3 - c.p2).hypot();
            if len < 1e-12 {
                continue;
            }
            let n = (len / step).ceil().clamp(1.0, 256.0) as usize;
            for i in 0..n {
                let (a, b) = (i as f64 / n as f64, (i + 1) as f64 / n as f64);
                // krzywa przez cztery przeniesione punkty
                let q = [0.0, 1.0 / 3.0, 2.0 / 3.0, 1.0]
                    .map(|t| map(c.eval(a + (b - a) * t)).to_vec2());
                let c1 = (q[0] * -5.0 + q[1] * 18.0 - q[2] * 9.0 + q[3] * 2.0) / 6.0;
                let c2 = (q[0] * 2.0 - q[1] * 9.0 + q[2] * 18.0 - q[3] * 5.0) / 6.0;
                out.push(PathEl::CurveTo(
                    c1.to_point(),
                    c2.to_point(),
                    q[3].to_point(),
                ));
            }
        }
        if !first && bc_geom::is_closed(&sub) {
            out.close_path();
        }
    }
    Ok(out)
}
