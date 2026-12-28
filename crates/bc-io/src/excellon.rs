//! Import plików wierceń Excellon (ADR 0015, REQ-02-083): otwory, szczeliny G85
//! i proste frezowanie (G00/M15/G01/M16). Napisane od zera na podstawie publicznych
//! opisów formatu (Excellon Format 2, XNC).

use std::collections::BTreeMap;

use bc_doc::Kind;
use bc_geom::{Affine, BezPath, PathEl, Point, Vec2};

use crate::{ImportOptions, Imported, IoError, Item, LayerKey, RAW_LIMIT};

const MAX_HOLES: usize = 200_000;

/// Otwór (`from` = `to`) albo frezowana szczelina; mm.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hole {
    pub from: Point,
    pub to: Point,
    pub diameter: f64,
}

#[derive(Debug, Clone, Default)]
pub struct Drill {
    pub holes: Vec<Hole>,
    pub warnings: Vec<String>,
}

/// Czy dane wyglądają na plik Excellon.
pub fn sniff(data: &[u8]) -> bool {
    let head = String::from_utf8_lossy(&data[..data.len().min(8192)]);
    head.lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with(';'))
        .is_some_and(|l| l == "M48")
}

pub fn read(data: &[u8]) -> Result<Drill, IoError> {
    let text = String::from_utf8_lossy(data);
    let mut p = Parser {
        // liczby z kropką w pliku: także „20” znaczy 20, a nie 0,020 (XNC)
        decimal: text
            .lines()
            .any(|l| l.trim_start().starts_with(['X', 'Y']) && l.contains('.')),
        ..Parser::default()
    };
    for (n, raw) in text.lines().enumerate() {
        p.line(raw.trim())
            .map_err(|m| IoError::Parse(format!("Excellon, wiersz {}: {m}", n + 1)))?;
        if p.done {
            break;
        }
    }
    if !p.seen_header && p.out.holes.is_empty() {
        return Err(IoError::Parse("to nie jest plik wierceń Excellon".into()));
    }
    if !p.done {
        p.warn("brak polecenia M30 na końcu — plik może być ucięty");
    }
    Ok(p.out)
}

pub fn import(data: &[u8], _opt: &ImportOptions) -> Result<Imported, IoError> {
    let d = read(data)?;
    let mut out = Imported {
        items: d
            .holes
            .iter()
            .map(|h| Item {
                kind: hole_kind(h),
                transform: Affine::IDENTITY,
                color_key: None,
                name_key: Some(LayerKey::Name("Drill".into())),
                name: None,
            })
            .collect(),
        layers: Vec::new(),
        warnings: d.warnings,
        ..Default::default()
    };
    crate::retain_in_range(&mut out);
    Ok(out)
}

/// Otwór jako okrąg, szczelina jako kontur z półkolami na końcach.
fn hole_kind(h: &Hole) -> Kind {
    let r = h.diameter / 2.0;
    let d = h.to - h.from;
    if d.hypot() < 1e-9 {
        return Kind::Ellipse {
            cx: h.from.x,
            cy: h.from.y,
            rx: r,
            ry: r,
        };
    }
    let deg = d.atan2().to_degrees();
    let mut p = BezPath::new();
    for (c, start) in [(h.from, deg + 90.0), (h.to, deg - 90.0)] {
        let Ok(arc) = bc_geom::ops::arc(c.x, c.y, r, start, 180.0) else {
            continue;
        };
        for el in arc.elements() {
            match el {
                PathEl::MoveTo(q) if !p.elements().is_empty() => p.line_to(*q),
                el => p.push(*el),
            }
        }
    }
    p.close_path();
    Kind::Path { d: p.to_svg() }
}

#[derive(Clone, Copy, PartialEq)]
enum Zeros {
    /// LZ: zera wiodące zapisane, brakuje cyfr z prawej.
    Leading,
    /// TZ: zera końcowe zapisane, brakuje cyfr z lewej.
    Trailing,
}

#[derive(Default)]
struct Parser {
    out: Drill,
    seen_header: bool,
    header: bool,
    done: bool,
    /// mm na jednostkę pliku.
    unit: Option<f64>,
    zeros: Option<Zeros>,
    digits: Option<(usize, usize)>,
    /// Średnice narzędzi w jednostkach pliku.
    tools: BTreeMap<u32, f64>,
    tool: Option<u32>,
    pos: Point,
    incremental: bool,
    decimal: bool,
    /// Tryb frezowania (G00/G01) i opuszczone narzędzie (M15).
    route: bool,
    down: bool,
}

impl Parser {
    fn warn(&mut self, m: impl Into<String>) {
        let m = m.into();
        if !self.out.warnings.contains(&m) {
            self.out.warnings.push(m);
        }
    }

    fn line(&mut self, l: &str) -> Result<(), String> {
        if let Some(c) = l.strip_prefix(';') {
            // format zapisany przez program EDA w komentarzu
            if let Some(f) = c.trim().strip_prefix("FILE_FORMAT=") {
                let mut it = f.split(':').map(|v| v.trim().parse::<usize>());
                if let (Some(Ok(a)), Some(Ok(b))) = (it.next(), it.next()) {
                    if a <= 6 && b <= 6 && a + b > 0 {
                        self.digits = Some((a, b));
                    }
                }
            }
            return Ok(());
        }
        let l: String = l.chars().filter(|c| !c.is_whitespace()).collect();
        let l = l.as_str();
        match l {
            "" => return Ok(()),
            "M48" => {
                self.seen_header = true;
                self.header = true;
                return Ok(());
            }
            "%" | "M95" => {
                self.header = false;
                return Ok(());
            }
            "M30" | "M00" | "M02" => {
                self.done = true;
                return Ok(());
            }
            "M71" => return self.set_unit(1.0),
            "M72" => return self.set_unit(25.4),
            "G90" | "ICI,OFF" | "ICI" => {
                self.incremental = false;
                return Ok(());
            }
            "G91" | "ICI,ON" => {
                self.incremental = true;
                return Ok(());
            }
            "G05" | "G81" => {
                self.route = false;
                self.down = false;
                return Ok(());
            }
            "M15" => {
                self.down = true;
                return Ok(());
            }
            "M16" | "M17" => {
                self.down = false;
                return Ok(());
            }
            "G40" | "M06" | "M08" | "M09" | "G93X0Y0" => return Ok(()),
            _ => {}
        }
        if l.starts_with("METRIC") || l.starts_with("INCH") {
            return self.units(l);
        }
        if let Some(t) = l.strip_prefix('T') {
            if t.starts_with(|c: char| c.is_ascii_digit()) {
                return self.tool(t, l);
            }
        }
        if self.header || l.starts_with("FMAT") || l.starts_with("VER") || l.starts_with("M47") {
            return Ok(()); // ustawienia maszyny bez wpływu na geometrię
        }
        if let Some(r) = l.strip_prefix('R') {
            return self.repeat(r, l);
        }
        let (mode, rest) = match l.get(..3) {
            Some(g @ ("G00" | "G01")) => (Some(g == "G00"), &l[3..]),
            _ => (None, l),
        };
        if mode.is_some() {
            self.route = true;
            if rest.is_empty() {
                return Ok(());
            }
        }
        if !rest.starts_with(['X', 'Y']) {
            return Err(format!("nieobsługiwane polecenie „{}”", short(l)));
        }
        if let Some((a, b)) = rest.split_once("G85") {
            let from = self.target(a)?;
            self.pos = from;
            let to = self.target(b)?;
            self.pos = to;
            return self.add(from, to);
        }
        let to = self.target(rest)?;
        let from = std::mem::replace(&mut self.pos, to);
        match (self.route, mode) {
            (false, _) => self.add(to, to),
            (true, Some(true)) => {
                self.down = false;
                Ok(())
            }
            (true, _) if self.down => self.add(from, to),
            (true, _) => Ok(()),
        }
    }

    fn set_unit(&mut self, mm: f64) -> Result<(), String> {
        self.unit = Some(mm);
        Ok(())
    }

    fn units(&mut self, l: &str) -> Result<(), String> {
        let mut it = l.split(',');
        self.unit = Some(if it.next() == Some("INCH") { 25.4 } else { 1.0 });
        for f in it {
            match f {
                "LZ" => self.zeros = Some(Zeros::Leading),
                "TZ" => self.zeros = Some(Zeros::Trailing),
                _ => match f.split_once('.') {
                    Some((a, b))
                        if a.len() <= 6
                            && b.len() <= 6
                            && f.bytes().all(|c| c == b'0' || c == b'.') =>
                    {
                        self.digits = Some((a.len(), b.len()))
                    }
                    _ => return Err(format!("nieznany format jednostek „{}”", short(l))),
                },
            }
        }
        Ok(())
    }

    /// `T1C0.8` definiuje narzędzie, samo `T1` je wybiera.
    fn tool(&mut self, t: &str, l: &str) -> Result<(), String> {
        let bad = || format!("niepoprawne narzędzie „{}”", short(l));
        let n = t.bytes().take_while(u8::is_ascii_digit).count();
        let id: u32 = t[..n].parse().map_err(|_| bad())?;
        let rest = &t[n..];
        if let Some((_, c)) = rest.split_once('C') {
            let k = c
                .bytes()
                .take_while(|b| b.is_ascii_digit() || *b == b'.')
                .count();
            let d: f64 = c[..k].parse().map_err(|_| bad())?;
            if d <= 0.0 || d > 1000.0 {
                return Err(bad());
            }
            self.tools.insert(id, d);
            if !self.header {
                self.tool = Some(id);
            }
        } else if !self.header {
            self.tool = (id != 0).then_some(id);
            if id != 0 && !self.tools.contains_key(&id) {
                return Err(format!("narzędzie T{id} nie ma podanej średnicy"));
            }
        }
        Ok(())
    }

    fn repeat(&mut self, r: &str, l: &str) -> Result<(), String> {
        let bad = || format!("niepoprawne powtórzenie „{}”", short(l));
        let n = r.bytes().take_while(u8::is_ascii_digit).count();
        let count: usize = r[..n].parse().map_err(|_| bad())?;
        if count > MAX_HOLES || self.out.holes.is_empty() {
            return Err(bad());
        }
        let (dx, dy) = self.xy(&r[n..])?;
        let d = Vec2::new(dx.unwrap_or(0.0), dy.unwrap_or(0.0));
        for _ in 0..count {
            self.pos += d;
            self.add(self.pos, self.pos)?;
        }
        Ok(())
    }

    fn target(&mut self, s: &str) -> Result<Point, String> {
        let (x, y) = self.xy(s)?;
        let p = if self.incremental {
            self.pos + Vec2::new(x.unwrap_or(0.0), y.unwrap_or(0.0))
        } else {
            Point::new(x.unwrap_or(self.pos.x), y.unwrap_or(self.pos.y))
        };
        if p.x.abs() > bc_geom::MAX_COORD || p.y.abs() > bc_geom::MAX_COORD {
            return Err("współrzędna poza zakresem".into());
        }
        Ok(p)
    }

    fn xy(&mut self, s: &str) -> Result<(Option<f64>, Option<f64>), String> {
        let bad = || format!("niepoprawne współrzędne „{}”", short(s));
        let (mut x, mut y) = (None, None);
        let mut rest = s;
        while let Some(c) = rest.chars().next() {
            let v = rest.get(1..).ok_or_else(bad)?;
            let n = v
                .bytes()
                .take_while(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'+'))
                .count();
            let val = self.number(&v[..n])?;
            match c {
                'X' if x.is_none() => x = Some(val),
                'Y' if y.is_none() => y = Some(val),
                _ => return Err(format!("nieobsługiwane polecenie „{}”", short(s))),
            }
            rest = &v[n..];
        }
        if x.is_none() && y.is_none() {
            return Err(bad());
        }
        Ok((x, y))
    }

    /// Liczba z pliku → mm.
    fn number(&mut self, s: &str) -> Result<f64, String> {
        let bad = || format!("niepoprawna liczba „{}”", short(s));
        let unit = self
            .unit
            .ok_or("plik nie podaje jednostki (METRIC albo INCH)")?;
        let plain = self.decimal && self.zeros.is_none() && self.digits.is_none();
        if s.contains('.') || plain {
            let v: f64 = s.parse().map_err(|_| bad())?;
            return if v.abs() <= RAW_LIMIT {
                Ok(v * unit)
            } else {
                Err(bad())
            };
        }
        let digits = s.trim_start_matches(['+', '-']);
        if digits.is_empty() || digits.len() > 12 || s.len() > digits.len() + 1 {
            return Err(bad());
        }
        let (int, dec) = self
            .digits
            .unwrap_or(if unit == 1.0 { (3, 3) } else { (2, 4) });
        if self.zeros.is_none() {
            self.warn(format!(
                "plik nie podaje formatu liczb — przyjęto {int}.{dec} z zerami końcowymi; sprawdź położenie otworów"
            ));
        }
        let mut v: f64 = digits.parse().map_err(|_| bad())?;
        if self.zeros == Some(Zeros::Leading) {
            v *= 10f64.powi((int + dec) as i32 - digits.len() as i32);
        }
        let sign = if s.starts_with('-') { -1.0 } else { 1.0 };
        Ok(sign * v / 10f64.powi(dec as i32) * unit)
    }

    fn add(&mut self, from: Point, to: Point) -> Result<(), String> {
        let t = self.tool.ok_or("otwór bez wybranego narzędzia")?;
        let d = *self
            .tools
            .get(&t)
            .ok_or_else(|| format!("narzędzie T{t} nie ma podanej średnicy"))?;
        if self.out.holes.len() >= MAX_HOLES {
            return Err("za dużo otworów".into());
        }
        self.out.holes.push(Hole {
            from,
            to,
            diameter: d * self.unit.unwrap_or(1.0),
        });
        Ok(())
    }
}

fn short(s: &str) -> String {
    s.chars().take(24).collect()
}
