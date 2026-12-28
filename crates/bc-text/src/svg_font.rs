//! Fonty zapisane w SVG (element `<font>`, REQ-05-005). Zwykle są jednokreskowe.

use std::collections::HashMap;

use crate::stroke::{Glyph, StrokeFont};
use crate::TextError;

fn bad(m: impl std::fmt::Display) -> TextError {
    TextError::BadFont(format!("SVG-font: {m}"))
}

pub fn parse(data: &[u8]) -> Result<StrokeFont, TextError> {
    let text = std::str::from_utf8(data).map_err(|_| bad("plik nie jest w UTF-8"))?;
    let opt = roxmltree::ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    let xml = roxmltree::Document::parse_with_options(text, opt).map_err(bad)?;
    let font = xml
        .descendants()
        .find(|n| n.has_tag_name("font") || n.tag_name().name() == "font")
        .ok_or_else(|| bad("brak elementu <font>"))?;
    let num = |n: roxmltree::Node, a: &str| {
        n.attribute(a)
            .and_then(|v| v.trim().parse::<f64>().ok())
            .filter(|v| v.is_finite())
    };
    let face = font.children().find(|n| n.tag_name().name() == "font-face");
    let attr = |a: &str| face.and_then(|f| num(f, a));
    let em = attr("units-per-em").filter(|v| *v > 0.0).unwrap_or(1000.0);
    let family = face
        .and_then(|f| f.attribute("font-family"))
        .or(font.attribute("id"))
        .unwrap_or("SVG")
        .trim()
        .to_string();
    let default = num(font, "horiz-adv-x").unwrap_or(em / 2.0);

    let mut glyphs: HashMap<char, Glyph> = HashMap::new();
    let mut names: HashMap<&str, char> = HashMap::new();
    let (mut open, mut closed) = (0usize, 0usize);
    for n in font.children().filter(|n| n.tag_name().name() == "glyph") {
        // ligatury (kilka znaków w unicode) nie mają odpowiednika w kreskach
        let mut chars = n.attribute("unicode").unwrap_or("").chars();
        let (Some(c), None) = (chars.next(), chars.next()) else {
            continue;
        };
        if let Some(g) = n.attribute("glyph-name") {
            names.insert(g, c);
        }
        let strokes = match n.attribute("d").map(str::trim) {
            None | Some("") => Vec::new(),
            Some(d) => bc_geom::subpaths(&bc_geom::parse_svg_path(d).map_err(bad)?),
        };
        if strokes.iter().any(|p| !bc_geom::within_limits(p)) {
            return Err(bad(format!("znak {c}: współrzędne poza zakresem")));
        }
        for p in &strokes {
            if bc_geom::is_closed(p) {
                closed += 1;
            } else {
                open += 1;
            }
        }
        glyphs.entry(c).or_insert(Glyph {
            advance: num(n, "horiz-adv-x").unwrap_or(default),
            strokes,
        });
    }
    if glyphs.is_empty() {
        return Err(bad("brak znaków"));
    }
    let mut kern = HashMap::new();
    for n in font.children().filter(|n| n.tag_name().name() == "hkern") {
        let side = |u: &str, g: &str| -> Vec<char> {
            let list = |a: &str| n.attribute(a).unwrap_or("").split(',').map(str::trim);
            let mut v: Vec<char> = list(u)
                .filter_map(|s| {
                    let mut it = s.chars();
                    it.next().filter(|_| it.next().is_none())
                })
                .collect();
            v.extend(list(g).filter_map(|s| names.get(s)));
            v
        };
        let k = num(n, "k").unwrap_or(0.0);
        for a in side("u1", "g1") {
            for b in side("u2", "g2") {
                kern.insert((a, b), k);
            }
        }
    }
    let top = |c: char| {
        glyphs
            .get(&c)
            .and_then(|g| {
                g.strokes
                    .iter()
                    .filter_map(bc_geom::bbox)
                    .reduce(|a, b| a.union(b))
            })
            .map(|b| b.y1)
            .filter(|v| *v > 0.0)
    };
    let cap = attr("cap-height")
        .filter(|v| *v > 0.0)
        .or_else(|| top('H'))
        .or_else(|| top('I'))
        .unwrap_or(em * 0.7);
    let line = match (attr("ascent"), attr("descent")) {
        (Some(a), Some(d)) if a - d.min(-d) > 0.0 => a + d.abs(),
        _ => em * 1.2,
    };
    Ok(StrokeFont {
        family,
        cap,
        line,
        glyphs,
        kern,
        outline: closed > open,
    })
}
