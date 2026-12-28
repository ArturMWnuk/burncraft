//! Znaczniki AprilTag i ArUco: numer → wzór z tablicy.

use std::sync::OnceLock;

use crate::{data, param, CodeError, Matrix};

const TABLE: &str = include_str!("../data/markers.txt");

struct Family {
    name: String,
    bits: usize,
    codes: Vec<u64>,
}

fn table() -> &'static [Family] {
    static T: OnceLock<Vec<Family>> = OnceLock::new();
    T.get_or_init(|| {
        let mut lines = TABLE.lines().filter(|l| !l.starts_with('#'));
        let mut out = Vec::new();
        while let (Some(head), Some(codes)) = (lines.next(), lines.next()) {
            let mut h = head.split(' ');
            out.push(Family {
                name: h.next().unwrap_or_default().to_string(),
                bits: h.next().and_then(|b| b.parse().ok()).expect("bity"),
                codes: codes
                    .split(' ')
                    .map(|c| u64::from_str_radix(c, 16).expect("wzór"))
                    .collect(),
            });
        }
        out
    })
}

/// Bity na bok i wzory rodziny (wierszami od lewego górnego rogu, 1 = jasny).
pub fn family(name: &str) -> Option<(usize, &'static [u64])> {
    table()
        .iter()
        .find(|f| f.name == name)
        .map(|f| (f.bits, f.codes.as_slice()))
}

pub fn encode(name: &str, d: &str) -> Result<Matrix, CodeError> {
    let Some((bits, codes)) = family(name) else {
        return param(format!("nieznana rodzina znaczników {name}"));
    };
    let last = codes.len() - 1;
    let Ok(id) = d.trim().parse::<usize>() else {
        return data(format!("znacznik {name}: podaj numer 0–{last}"));
    };
    let Some(code) = codes.get(id) else {
        return data(format!(
            "znacznik {name}: numer {id} poza zakresem 0–{last}"
        ));
    };
    let n = bits + 2;
    let mut m = Matrix::new(n, n);
    for y in 0..n {
        for x in 0..n {
            let edge = x == 0 || y == 0 || x == n - 1 || y == n - 1;
            let light = !edge && code >> (bits * bits - 1 - ((y - 1) * bits + x - 1)) & 1 == 1;
            m.set(x, y, !light);
        }
    }
    Ok(m)
}
