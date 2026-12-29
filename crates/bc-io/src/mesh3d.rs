//! Modele 3D (STL, OBJ) jako mapa głębi (REQ-02-105, ADR 0024 §6): widok z góry na oś Z.
//!
//! Najwyższe miejsce modelu jest białe (powierzchnia materiału), najniższe czarne (najgłębiej),
//! tak jak we wszystkich mapach głębi programu.

use std::collections::BTreeMap;

use bc_doc::{Depth, ImageMode, ImageSettings, Kind};
use bc_geom::Affine;

use crate::{image_file, ImportOptions, Imported, IoError, Item, Unit};

/// Największy plik, bajty.
pub const MAX_FILE: usize = 256 << 20;
/// Najwięcej trójkątów.
pub const MAX_TRIANGLES: usize = 5_000_000;
/// Rozmiar piksela mapy, mm, i granice dłuższego boku w pikselach.
const PIXEL: f64 = 0.05;
const SIDE: [f64; 2] = [256.0, 4096.0];
/// Największy bok modelu, mm.
const MAX_SIZE: f64 = 10_000.0;
/// Najwięcej pikseli sprawdzanych łącznie przez trójkąty; powyżej mapa ma mniej pikseli.
const MAX_WORK: f64 = 6e8;

type Vertex = [f64; 3];
type Triangle = [Vertex; 3];

fn bad(m: impl Into<String>) -> IoError {
    IoError::Parse(m.into())
}

fn vertex(v: Vertex) -> Result<Vertex, IoError> {
    if v.iter().all(|c| c.is_finite() && c.abs() <= 1e9) {
        Ok(v)
    } else {
        Err(bad("model 3D: niepoprawne współrzędne"))
    }
}

fn limit(n: usize) -> Result<(), IoError> {
    if n > MAX_TRIANGLES {
        return Err(bad(format!(
            "model 3D ma za dużo trójkątów (najwyżej {MAX_TRIANGLES}) — uprość siatkę"
        )));
    }
    Ok(())
}

/// Trójkąty z pliku STL (binarnego albo tekstowego).
pub fn read_stl(data: &[u8]) -> Result<Vec<Triangle>, IoError> {
    let count = data
        .get(80..84)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    // nagłówek binarny też bywa zaczęty od „solid” — rozstrzyga długość pliku
    if let Some(n) = count.filter(|n| *n > 0 && data.len() >= 84 + n.saturating_mul(50)) {
        limit(n)?;
        return data[84..]
            .as_chunks::<50>()
            .0
            .iter()
            .take(n)
            .map(|t| {
                let f = |i: usize| {
                    let at = 12 + i * 4;
                    f64::from(f32::from_le_bytes([t[at], t[at + 1], t[at + 2], t[at + 3]]))
                };
                Ok([
                    vertex([f(0), f(1), f(2)])?,
                    vertex([f(3), f(4), f(5)])?,
                    vertex([f(6), f(7), f(8)])?,
                ])
            })
            .collect();
    }
    let text = String::from_utf8_lossy(data);
    if !text.trim_start().to_ascii_lowercase().starts_with("solid") {
        return Err(bad("STL: plik jest ucięty albo to nie STL"));
    }
    let mut out = Vec::new();
    let mut corners: Vec<Vertex> = Vec::with_capacity(3);
    for l in text.lines() {
        let mut w = l.split_ascii_whitespace();
        match w.next().map(str::to_ascii_lowercase).as_deref() {
            Some("vertex") => corners.push(three(&mut w, "STL")?),
            Some("endloop") => {
                let t = <[Vertex; 3]>::try_from(std::mem::take(&mut corners))
                    .map_err(|_| bad("STL: ściana nie jest trójkątem"))?;
                out.push(t);
                limit(out.len())?;
            }
            _ => {}
        }
    }
    if out.is_empty() {
        return Err(bad("STL: brak trójkątów — plik jest pusty albo ucięty"));
    }
    Ok(out)
}

fn three<'a>(w: &mut impl Iterator<Item = &'a str>, what: &str) -> Result<Vertex, IoError> {
    let mut v = [0.0; 3];
    for c in &mut v {
        *c = w
            .next()
            .and_then(|t| t.parse().ok())
            .ok_or_else(|| bad(format!("{what}: niepoprawny wierzchołek")))?;
    }
    vertex(v)
}

/// Trójkąty z pliku OBJ (wiersze `v` i `f`; wielokąty dzielone wachlarzem).
pub fn read_obj(data: &[u8]) -> Result<Vec<Triangle>, IoError> {
    let text = String::from_utf8_lossy(data);
    let mut points: Vec<Vertex> = Vec::new();
    let mut out = Vec::new();
    for l in text.lines() {
        let mut w = l.split_ascii_whitespace();
        match w.next() {
            Some("v") => points.push(three(&mut w, "OBJ")?),
            Some("f") => {
                let mut face = Vec::new();
                for t in w.take_while(|t| !t.starts_with('#')) {
                    let i: i64 = t
                        .split('/')
                        .next()
                        .and_then(|i| i.parse().ok())
                        .ok_or_else(|| bad("OBJ: niepoprawna ściana"))?;
                    // numery od 1; ujemne liczą od końca
                    let k = if i < 0 {
                        points.len() as i64 + i
                    } else {
                        i - 1
                    };
                    let p = usize::try_from(k).ok().and_then(|k| points.get(k));
                    face.push(*p.ok_or_else(|| bad("OBJ: ściana z nieistniejącym punktem"))?);
                }
                for k in 2..face.len() {
                    out.push([face[0], face[k - 1], face[k]]);
                    limit(out.len())?;
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

/// Mapa wysokości widziana z góry.
#[derive(Debug, Clone)]
pub struct Relief {
    pub width: u32,
    pub height: u32,
    /// 0 = najniżej, 65535 = najwyżej; wierszami od góry obrazu.
    pub levels: Vec<u16>,
    /// Rozmiar modelu w X, Y i Z, mm.
    pub size: [f64; 3],
    /// Część mapy, nad którą nie ma modelu (0–1).
    pub empty: f64,
}

/// Rzut modelu na płaszczyznę XY: w każdym pikselu najwyższy punkt.
pub fn relief(tris: &[Triangle], scale: f64) -> Result<Relief, IoError> {
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for v in tris.iter().flatten() {
        for i in 0..3 {
            lo[i] = lo[i].min(v[i]);
            hi[i] = hi[i].max(v[i]);
        }
    }
    if tris.is_empty() {
        return Err(bad("model 3D jest pusty"));
    }
    let size = [0, 1, 2].map(|i| (hi[i] - lo[i]) * scale);
    if !(size[0] > 1e-3 && size[1] > 1e-3 && size[2] > 1e-6) {
        return Err(bad(
            "model 3D jest płaski — mapa głębi potrzebuje wysokości w osi Z",
        ));
    }
    if size[0].max(size[1]) > MAX_SIZE {
        return Err(bad(format!(
            "model 3D ma ponad {MAX_SIZE:.0} mm — sprawdź jednostki pliku"
        )));
    }
    let long = size[0].max(size[1]);
    let mut px = long / (long / PIXEL).clamp(SIDE[0], SIDE[1]);
    // duże trójkąty × gęsta mapa: mniej pikseli zamiast minut liczenia
    let work: f64 = tris
        .iter()
        .map(|t| {
            let span = |i: usize| {
                let c = t.map(|v| v[i]);
                (c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2])) * scale / px + 1.0
            };
            span(0) * span(1)
        })
        .sum();
    if work > MAX_WORK {
        px *= (work / MAX_WORK).sqrt();
        if long / px < 64.0 {
            return Err(bad("model 3D jest zbyt złożony — uprość siatkę"));
        }
    }
    let w = ((size[0] / px).round() as usize).max(1);
    let h = ((size[1] / px).round() as usize).max(1);
    let (sx, sy) = (w as f64 / size[0] * scale, h as f64 / size[1] * scale);
    let mut top = vec![f64::MIN; w * h];
    for t in tris {
        // układ pikseli: środek piksela (i, j) ma współrzędne całkowite, wiersz 0 u góry
        let p = t.map(|v| {
            [
                (v[0] - lo[0]) * sx - 0.5,
                (hi[1] - v[1]) * sy - 0.5,
                v[2] - lo[2],
            ]
        });
        let area =
            (p[1][0] - p[0][0]) * (p[2][1] - p[0][1]) - (p[2][0] - p[0][0]) * (p[1][1] - p[0][1]);
        if area.abs() < 1e-12 {
            continue;
        }
        let range = |i: usize, n: usize| {
            let c = p.map(|v| v[i]);
            let a = (c[0].min(c[1]).min(c[2]) - 1e-6).ceil().max(0.0) as usize;
            let b = (c[0].max(c[1]).max(c[2]) + 1e-6).floor();
            (a, if b < 0.0 { 0 } else { (b as usize + 1).min(n) })
        };
        let ((x0, x1), (y0, y1)) = (range(0, w), range(1, h));
        for y in y0..y1 {
            for x in x0..x1 {
                let (fx, fy) = (x as f64, y as f64);
                let edge = |a: [f64; 3], b: [f64; 3]| {
                    ((b[0] - a[0]) * (fy - a[1]) - (fx - a[0]) * (b[1] - a[1])) / area
                };
                let (a, b, c) = (edge(p[1], p[2]), edge(p[2], p[0]), edge(p[0], p[1]));
                if a >= -1e-9 && b >= -1e-9 && c >= -1e-9 {
                    let z = a * p[0][2] + b * p[1][2] + c * p[2][2];
                    let q = &mut top[y * w + x];
                    *q = q.max(z);
                }
            }
        }
    }
    let span = hi[2] - lo[2];
    let empty = top.iter().filter(|z| **z == f64::MIN).count() as f64 / top.len() as f64;
    Ok(Relief {
        width: w as u32,
        height: h as u32,
        levels: top
            .iter()
            .map(|z| (z / span * 65535.0).round().clamp(0.0, 65535.0) as u16)
            .collect(),
        size,
        empty,
    })
}

/// Model jako obraz z mapą głębi 16 bitów; `obj` = plik OBJ, inaczej STL.
pub fn import(
    data: &[u8],
    name: &str,
    obj: bool,
    opt: &ImportOptions,
) -> Result<Imported, IoError> {
    if data.len() > MAX_FILE {
        return Err(bad(format!(
            "model 3D: najwyżej {} MB",
            MAX_FILE / (1 << 20)
        )));
    }
    let tris = if obj {
        read_obj(data)?
    } else {
        read_stl(data)?
    };
    let r = relief(&tris, opt.units.unwrap_or(Unit::Mm).mm())?;
    let mut out = Imported {
        images: BTreeMap::new(),
        fit_images: true,
        ..Default::default()
    };
    let depth = r.size[2].clamp(0.01, 100.0);
    if depth != r.size[2] {
        out.warnings.push(format!(
            "model ma {:.3} mm wysokości, a głębokość mapy może mieć 0,01–100 mm — ustawiono {depth} mm",
            r.size[2]
        ));
    }
    if r.empty > 0.01 {
        out.warnings.push(format!(
            "{:.0} % mapy leży poza modelem i zostanie wypalone na pełną głębokość — jeśli tego nie chcesz, nałóż maskę",
            r.empty * 100.0
        ));
    }
    let png = bc_image::png_gray16(&r.levels, r.width, r.height).map_err(image_file::image_err)?;
    let kind = Kind::Image {
        source: image_file::add_data(&mut out, png.into())?,
        w: r.size[0],
        h: r.size[1],
        settings: Box::new(ImageSettings {
            mode: ImageMode::Depth16,
            depth: Depth {
                relief: depth,
                ..Depth::default()
            },
            ..ImageSettings::default()
        }),
    };
    out.items.push(Item {
        kind,
        transform: Affine::IDENTITY,
        color_key: None,
        name_key: None,
        name: Some(name.to_string()),
    });
    Ok(out)
}
