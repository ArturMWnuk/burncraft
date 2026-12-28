//! Fonty jednokreskowe Hershey (REQ-05-003, ADR 0016 §7).
//!
//! Znaki ASCII pochodzą z danych Hershey (`data/hershey-*.txt`, licencja w nagłówku
//! pliku). Polskie litery i symbole są złożone z tych znaków i własnych kresek.

use std::collections::BTreeMap;
use std::sync::OnceLock;

/// Kreska: łamana otwarta.
pub type Stroke = Vec<[f64; 2]>;

/// Wysokość wielkiej litery w jednostkach danych.
pub(crate) const CAP: f64 = 662.0;
/// Odstęp wierszy jako krotność wysokości wielkiej litery.
pub(crate) const LINE: f64 = 1.7;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Font {
    /// Prosty, jedna kreska.
    #[default]
    Sans,
    Serif,
    /// Pisanka.
    Script,
    Gothic,
}

#[derive(Debug, Clone, Default)]
struct Glyph {
    advance: f64,
    strokes: Vec<Stroke>,
}

/// Ułożony tekst: lewy brzeg w x = 0, linia bazowa pierwszego wiersza w y = 0.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Text {
    pub strokes: Vec<Stroke>,
    /// Szerokość narysowanego tekstu.
    pub width: f64,
    /// Znaki, których font nie ma (narysowane jako `?`).
    pub missing: Vec<char>,
}

fn data(f: Font) -> &'static BTreeMap<char, Glyph> {
    static D: [OnceLock<BTreeMap<char, Glyph>>; 4] = [const { OnceLock::new() }; 4];
    let (i, text) = match f {
        Font::Sans => (0, include_str!("../data/hershey-sans.txt")),
        Font::Serif => (1, include_str!("../data/hershey-serif.txt")),
        Font::Script => (2, include_str!("../data/hershey-script.txt")),
        Font::Gothic => (3, include_str!("../data/hershey-gothic.txt")),
    };
    D[i].get_or_init(|| parse(text))
}

fn parse(text: &str) -> BTreeMap<char, Glyph> {
    let num = |s: &str| s.parse::<f64>().expect("dane fontu: liczba");
    text.lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
        .map(|l| {
            let mut it = l.splitn(3, ' ');
            let code: u32 = it
                .next()
                .and_then(|s| s.parse().ok())
                .expect("dane fontu: kod");
            let advance = num(it.next().expect("dane fontu: szerokość"));
            let strokes = it
                .next()
                .unwrap_or("")
                .split('|')
                .filter(|s| !s.is_empty())
                .map(|s| {
                    s.split(' ')
                        .map(|p| {
                            let (x, y) = p.split_once(',').expect("dane fontu: punkt");
                            [num(x), num(y)]
                        })
                        .collect()
                })
                .collect();
            (
                char::from_u32(code).expect("dane fontu: znak"),
                Glyph { advance, strokes },
            )
        })
        .collect()
}

fn bounds(s: &[Stroke]) -> [f64; 4] {
    s.iter()
        .flatten()
        .fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, p| {
            [
                b[0].min(p[0]),
                b[1].min(p[1]),
                b[2].max(p[0]),
                b[3].max(p[1]),
            ]
        })
}

fn glyph(f: Font, c: char) -> Option<Glyph> {
    let d = data(f);
    if let Some(g) = d.get(&c) {
        return Some(g.clone());
    }
    let base = |c: char| d.get(&c).cloned();
    let at = |g: &Glyph, s: &[[f64; 2]]| -> Stroke {
        // kreska względem środka i góry litery
        let b = bounds(&g.strokes);
        let cx = (b[0] + b[2]) / 2.0;
        s.iter().map(|p| [cx + p[0], b[3] + p[1]]).collect()
    };
    const ACUTE: &[[f64; 2]] = &[[-20.0, 60.0], [70.0, 170.0]];
    const DOT: &[[f64; 2]] = &[
        [0.0, 70.0],
        [32.0, 102.0],
        [0.0, 134.0],
        [-32.0, 102.0],
        [0.0, 70.0],
    ];
    let accent = |c: char, s: &[[f64; 2]]| {
        base(c).map(|mut g| {
            let a = at(&g, s);
            g.strokes.push(a);
            g
        })
    };
    let ogonek = |c: char| {
        base(c).map(|mut g| {
            // od końca litery na linii bazowej
            let x = g
                .strokes
                .iter()
                .flatten()
                .filter(|p| p[1] <= 60.0)
                .map(|p| p[0])
                .fold(f64::MIN, f64::max)
                - 20.0;
            g.strokes.push(vec![
                [x, 0.0],
                [x - 45.0, -50.0],
                [x - 55.0, -105.0],
                [x - 25.0, -140.0],
                [x + 35.0, -135.0],
            ]);
            g
        })
    };
    let slashed = |c: char, half: f64| {
        base(c).map(|mut g| {
            // przez pion litery: najdalej w lewo w połowie wysokości
            let mid: Vec<f64> = g
                .strokes
                .iter()
                .flat_map(|s| s.windows(2))
                .filter(|w| (w[0][1] - 330.0) * (w[1][1] - 330.0) <= 0.0 && w[0][1] != w[1][1])
                .map(|w| w[0][0] + (w[1][0] - w[0][0]) * (330.0 - w[0][1]) / (w[1][1] - w[0][1]))
                .collect();
            let x = mid.iter().sum::<f64>() / mid.len().max(1) as f64;
            g.strokes
                .push(vec![[x - half, 250.0], [x + half * 1.4, 420.0]]);
            g
        })
    };
    let own = |advance: f64, strokes: Vec<Stroke>| Some(Glyph { advance, strokes });
    match c {
        'ą' => ogonek('a'),
        'ę' => ogonek('e'),
        'Ą' => ogonek('A'),
        'Ę' => ogonek('E'),
        'ć' => accent('c', ACUTE),
        'ń' => accent('n', ACUTE),
        'ó' => accent('o', ACUTE),
        'ś' => accent('s', ACUTE),
        'ź' => accent('z', ACUTE),
        'Ć' => accent('C', ACUTE),
        'Ń' => accent('N', ACUTE),
        'Ó' => accent('O', ACUTE),
        'Ś' => accent('S', ACUTE),
        'Ź' => accent('Z', ACUTE),
        'ż' => accent('z', DOT),
        'Ż' => accent('Z', DOT),
        'ł' => slashed('l', 90.0),
        'Ł' => slashed('L', 100.0),
        '–' | '—' | '−' => base('-'),
        '„' => base('"').map(|mut g| {
            g.strokes.iter_mut().flatten().for_each(|p| p[1] -= 590.0);
            g
        }),
        '”' | '“' => base('"'),
        '’' => base('\''),
        '°' => own(
            380.0,
            vec![(0..=12)
                .map(|i| {
                    let a = f64::from(i) * std::f64::consts::TAU / 12.0;
                    [270.0 + 75.0 * a.cos(), 585.0 + 75.0 * a.sin()]
                })
                .collect()],
        ),
        '×' => own(
            560.0,
            vec![
                vec![[200.0, 110.0], [500.0, 410.0]],
                vec![[200.0, 410.0], [500.0, 110.0]],
            ],
        ),
        '±' => own(
            600.0,
            vec![
                vec![[200.0, 320.0], [540.0, 320.0]],
                vec![[370.0, 490.0], [370.0, 150.0]],
                vec![[200.0, 60.0], [540.0, 60.0]],
            ],
        ),
        'µ' | 'μ' => base('u').map(|mut g| {
            let x = bounds(&g.strokes)[0];
            g.strokes.push(vec![[x, 200.0], [x, -200.0]]);
            g
        }),
        _ => None,
    }
}

/// Układa tekst o wysokości wielkiej litery `height`. `\n` zaczyna nowy wiersz.
/// Litery i symbole składane z kresek danych Hershey.
const COMPOSED: &str = "ąęĄĘćńóśźĆŃÓŚŹżŻłŁ–—−„”“’°×±µμ";

/// Wszystkie znaki fontu: znak, odstęp, kreski.
pub(crate) fn chars(font: Font) -> Vec<(char, f64, Vec<Stroke>)> {
    data(font)
        .keys()
        .copied()
        .chain(COMPOSED.chars())
        .filter_map(|c| glyph(font, c).map(|g| (c, g.advance, g.strokes)))
        .collect()
}

pub fn layout(font: Font, text: &str, height: f64) -> Text {
    let k = height / CAP;
    let mut out = Text::default();
    for (row, line) in text.lines().enumerate() {
        let (mut x, y) = (0.0, -(row as f64) * LINE * CAP);
        let mut strokes: Vec<Stroke> = Vec::new();
        for c in line.chars() {
            let g = glyph(font, c).unwrap_or_else(|| {
                if !c.is_whitespace() && !out.missing.contains(&c) {
                    out.missing.push(c);
                }
                let sub = if c.is_whitespace() { ' ' } else { '?' };
                data(font)[&sub].clone()
            });
            strokes.extend(
                g.strokes
                    .iter()
                    .map(|s| s.iter().map(|p| [p[0] + x, p[1] + y]).collect()),
            );
            x += g.advance;
        }
        if strokes.is_empty() {
            continue;
        }
        let left = bounds(&strokes)[0];
        for s in &mut strokes {
            for p in s.iter_mut() {
                *p = [(p[0] - left) * k, p[1] * k];
            }
        }
        out.width = out.width.max(bounds(&strokes)[2]);
        out.strokes.extend(strokes);
    }
    out
}

impl Text {
    /// Obrys narysowanego tekstu [x0, y0, x1, y1]; `None`, gdy nie ma kresek.
    pub fn bounds(&self) -> Option<[f64; 4]> {
        (!self.strokes.is_empty()).then(|| bounds(&self.strokes))
    }

    /// Dane ścieżki SVG po przesunięciu o `at` (i obrocie o 90° w lewo, gdy `vertical`).
    pub fn svg_path(&self, at: [f64; 2], vertical: bool) -> String {
        use std::fmt::Write;
        let mut d = String::new();
        let r = |v: f64| (v * 1e4).round() / 1e4;
        for s in &self.strokes {
            for (i, p) in s.iter().enumerate() {
                let q = if vertical { [-p[1], p[0]] } else { *p };
                let _ = write!(
                    d,
                    "{}{}{} {}",
                    if d.is_empty() { "" } else { " " },
                    if i == 0 { "M" } else { "L" },
                    r(at[0] + q[0]),
                    r(at[1] + q[1])
                );
            }
        }
        d
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn req_05_003_all_fonts_have_ascii_and_polish_letters() {
        let set: String =
            (32u8..127).map(char::from).collect::<String>() + "ąćęłńóśźżĄĆĘŁŃÓŚŹŻ°×±µ–„”";
        for f in [Font::Sans, Font::Serif, Font::Script, Font::Gothic] {
            for c in set.chars() {
                let t = layout(f, &c.to_string(), 5.0);
                assert!(t.missing.is_empty(), "{f:?} {c}");
                assert_eq!(t.strokes.is_empty(), c == ' ', "{f:?} {c}");
                assert!(t.strokes.iter().all(|s| s.len() >= 2), "{f:?} {c}");
            }
        }
    }

    #[test]
    fn req_05_003_height_and_position() {
        let t = layout(Font::Sans, "H", 8.0);
        let b = t.bounds().unwrap();
        assert!((b[0]).abs() < 1e-9 && b[1].abs() < 1e-9 && (b[3] - 8.0).abs() < 1e-9);
        assert_eq!(t.width, b[2]);
        assert!(layout(Font::Sans, "   ", 8.0).bounds().is_none());
    }
}
