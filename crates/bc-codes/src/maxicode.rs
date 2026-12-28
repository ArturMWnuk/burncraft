//! MaxiCode (ISO/IEC 16023), tryby 4 i 5. Wymiary w modułach = odstępach sześciokątów.

use crate::{data, rs::Field, CodeError, Matrix};

const COLUMNS: usize = 30;
const ROWS: usize = 33;
/// Odstęp wierszy: √3 / 2.
const PITCH: f64 = 0.866_025_403_784_438_6;
/// Promień sześciokąta: 1 / √3.
const RADIUS: f64 = 0.577_350_269_189_625_8;

/// Szerokość i wysokość symbolu.
pub const SIZE: [f64; 2] = [30.0, 32.0 * PITCH + 2.0 * RADIUS];
/// Środek celownika.
pub const CENTER: (f64, f64) = (14.5, 16.0 * PITCH + RADIUS);
/// Ciemne pierścienie: promień wewnętrzny i zewnętrzny (norma podaje mm dla modułu 0,88).
pub const RINGS: [[f64; 2]; 3] = [
    [0.51 / 0.88, 1.18 / 0.88],
    [1.86 / 0.88, 2.53 / 0.88],
    [3.20 / 0.88, 3.87 / 0.88],
];

/// Wierzchołki sześciokąta modułu, y w dół.
pub fn hexagon(x: usize, y: usize) -> [(f64, f64); 6] {
    let cx = x as f64 + 0.5 + if y % 2 == 1 { 0.5 } else { 0.0 };
    let cy = y as f64 * PITCH + RADIUS;
    let h = RADIUS / 2.0;
    [
        (cx, cy - RADIUS),
        (cx + 0.5, cy - h),
        (cx + 0.5, cy + h),
        (cx, cy + RADIUS),
        (cx - 0.5, cy + h),
        (cx - 0.5, cy - h),
    ]
}

const PAD: u16 = 33;
const NS: u16 = 31;
const LATCH: u16 = 63;
const TWO_SHIFT_A: u16 = 56;
const THREE_SHIFT_A: u16 = 57;

const A_TAIL: &str = "\"#$%&'()*+,-./0123456789:";
const B_TAIL: &str = ";<=>?[\\]^_ ,./:@!|";
const C_TAIL: &str = "ÛÜÝÞßª¬±²³µ¹º¼½¾\u{80}\u{81}\u{82}\u{83}\u{84}\u{85}\u{86}\u{87}\u{88}\u{89}";
const D_TAIL: &str =
    "ûüýþÿ¡¨«¯°´·¸»¿\u{8a}\u{8b}\u{8c}\u{8d}\u{8e}\u{8f}\u{90}\u{91}\u{92}\u{93}\u{94}";
const E_TAIL: &str =
    "\u{1f}\u{9f}\u{a0}¢£¤¥¦§©\u{ad}®¶\u{95}\u{96}\u{97}\u{98}\u{99}\u{9a}\u{9b}\u{9c}\u{9d}\u{9e}";

/// Numer znaku w zestawie (0 = A … 4 = E).
fn find(set: usize, c: char) -> Option<u16> {
    let from = |t: &str, first: u16| t.chars().position(|x| x == c).map(|i| first + i as u16);
    let u = c as u32;
    let between = |a: u32, b: u32, first: u32| (a..=b).contains(&u).then(|| (u - a + first) as u16);
    match set {
        0 => match c {
            '\r' => Some(0),
            ' ' => Some(32),
            _ => between(65, 90, 1)
                .or_else(|| between(28, 30, 28))
                .or_else(|| from(A_TAIL, 34)),
        },
        1 => match c {
            '`' => Some(0),
            '{' => Some(32),
            '}' => Some(34),
            '~' => Some(35),
            '\u{7f}' => Some(36),
            _ => between(97, 122, 1)
                .or_else(|| between(28, 30, 28))
                .or_else(|| from(B_TAIL, 37)),
        },
        2 => between(0xC0, 0xDA, 0).or_else(|| from(C_TAIL, 32)),
        3 => between(0xE0, 0xFA, 0).or_else(|| from(D_TAIL, 32)),
        _ => match u {
            0..=26 => Some(u as u16),
            27 => Some(30),
            _ => from(E_TAIL, 35),
        },
    }
}

/// Treść → słowa 6-bitowe.
fn words(d: &str) -> Result<Vec<u16>, CodeError> {
    let c: Vec<char> = d.chars().collect();
    let mut out = Vec::new();
    // zestaw bieżący: A albo B; pozostałe tylko przez przesunięcie
    let mut set = 0;
    let mut i = 0;
    while i < c.len() {
        let nine = c
            .get(i..i + 9)
            .filter(|p| p.iter().all(char::is_ascii_digit));
        if let Some(p) = nine {
            let n: u32 = p.iter().collect::<String>().parse().expect("9 cyfr");
            out.push(NS);
            out.extend((0..5).rev().map(|k| (n >> (6 * k) & 63) as u16));
            i += 9;
            continue;
        }
        if let Some(v) = find(set, c[i]) {
            out.push(v);
            i += 1;
            continue;
        }
        let other = 1 - set;
        if let Some(v) = find(other, c[i]) {
            // ile kolejnych znaków jest tylko w drugim zestawie
            let n = c[i..]
                .iter()
                .take_while(|c| find(other, **c).is_some() && find(set, **c).is_none())
                .count();
            if set == 1 && (2..=3).contains(&n) {
                out.push(if n == 2 { TWO_SHIFT_A } else { THREE_SHIFT_A });
                out.extend(c[i..i + n].iter().filter_map(|c| find(0, *c)));
                i += n;
            } else if n > 1 {
                out.push(LATCH);
                set = other;
            } else {
                out.extend([59, v]);
                i += 1;
            }
            continue;
        }
        let Some((s, v)) = (2..5).find_map(|s| find(s, c[i]).map(|v| (s, v))) else {
            return data(format!(
                "MaxiCode: znak {:?} spoza Latin-1 (polskie litery oprócz ó i Ó nie są dostępne)",
                c[i]
            ));
        };
        out.extend([58 + s as u16, v]);
        i += 1;
    }
    Ok(out)
}

fn grid() -> impl Iterator<Item = i32> {
    include_str!("../data/maxicode.txt")
        .lines()
        .filter(|l| !l.starts_with('#'))
        .flat_map(|l| l.split(' '))
        .map(|v| v.parse().expect("numer bitu"))
}

pub fn encode(d: &str, mode: &str) -> Result<Matrix, CodeError> {
    let (mode, main) = if mode == "5" { (5u16, 68) } else { (4, 84) };
    let mut w = words(d)?;
    let cap = 9 + main;
    if w.len() > cap {
        return data(format!(
            "MaxiCode: treść się nie mieści ({} z {cap} znaków; najwyżej 93 w trybie 4 i 77 w trybie 5)",
            w.len()
        ));
    }
    w.resize(cap, PAD);
    w.insert(0, mode);
    let field = Field::new(64, 0x43);
    let mut all = w[..10].to_vec();
    all.extend(field.remainder(&w[..10], 10, 1));
    let rest = &w[10..];
    all.extend(rest);
    // część dodatkowa: słowa parzyste i nieparzyste mają osobną korekcję
    let n = (124 - main) / 2;
    let check = [0, 1].map(|k| {
        let part: Vec<u16> = rest.iter().skip(k).step_by(2).copied().collect();
        field.remainder(&part, n, 1)
    });
    all.extend(check[0].iter().zip(&check[1]).flat_map(|(a, b)| [*a, *b]));
    let mut m = Matrix::new(COLUMNS, ROWS);
    for (i, bit) in grid().enumerate() {
        let dark = match bit {
            -2 => true,
            b if b >= 0 => all[b as usize / 6] >> (5 - b % 6) & 1 == 1,
            _ => false,
        };
        m.set(i % COLUMNS, i / COLUMNS, dark);
    }
    Ok(m)
}
