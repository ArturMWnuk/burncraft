//! Składnia GS1: `(01)05901234123457(10)PARTIA`.

use crate::{data, oned::mod10, CodeError};

/// Pola w kolejności zapisu: identyfikator i wartość.
#[derive(Debug, Clone, PartialEq)]
pub struct Elements(Vec<(String, String)>);

/// Długość identyfikatora z wartością dla pól o stałej długości (bez separatora za nimi).
fn fixed(ai: &str) -> Option<usize> {
    let n: u32 = ai.get(..2)?.parse().ok()?;
    Some(match n {
        0 => 20,
        1..=3 => 16,
        4 => 18,
        11..=19 => 8,
        20 => 4,
        31..=36 => 10,
        41 => 16,
        _ => return None,
    })
}

/// Znaki dozwolone w wartościach (zestaw 82 znaków GS1).
fn allowed(c: char) -> bool {
    c.is_ascii_alphanumeric() || "!\"%&'()*+,-./_:;<=>?".contains(c)
}

fn is_ai(s: &str) -> bool {
    (2..=4).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())
}

pub fn parse(d: &str) -> Result<Elements, CodeError> {
    let mut rest = d.trim();
    let mut out = Vec::new();
    while !rest.is_empty() {
        let Some((ai, tail)) = rest.strip_prefix('(').and_then(|r| r.split_once(')')) else {
            return data("GS1: identyfikatory pisze się w nawiasach, np. (01)05901234123457(10)A1");
        };
        if !is_ai(ai) {
            return data(format!("GS1: ({ai}) — identyfikator ma od 2 do 4 cyfr"));
        }
        // nawias w wartości zaczyna nowe pole tylko wtedy, gdy stoi w nim identyfikator
        let end = tail
            .match_indices('(')
            .map(|(i, _)| i)
            .find(|i| tail[i + 1..].split_once(')').is_some_and(|(a, _)| is_ai(a)))
            .unwrap_or(tail.len());
        let v = &tail[..end];
        if v.is_empty() || !v.chars().all(allowed) {
            return data(format!(
                "GS1: ({ai}) — pusta wartość albo niedozwolony znak"
            ));
        }
        match fixed(ai) {
            Some(n) => {
                let want = n - ai.len();
                if v.len() != want || !v.bytes().all(|b| b.is_ascii_digit()) {
                    return data(format!(
                        "GS1: ({ai}) — potrzeba dokładnie {want} cyfr, jest {}",
                        v.len()
                    ));
                }
            }
            None if v.len() > 90 => {
                return data(format!("GS1: ({ai}) — wartość dłuższa niż 90 znaków"));
            }
            None => {}
        }
        if matches!(ai, "00" | "01" | "02" | "03") || ai.starts_with("41") {
            let n: Vec<u32> = v.bytes().map(|b| u32::from(b - b'0')).collect();
            let (last, body) = n.split_last().expect("niepusta");
            let want = mod10(body);
            if *last != want {
                return data(format!(
                    "GS1: ({ai}) — zła cyfra kontrolna {last} (powinna być {want})"
                ));
            }
        }
        out.push((ai.to_string(), v.to_string()));
        rest = &tail[end..];
    }
    if out.is_empty() {
        return data("treść kodu jest pusta");
    }
    Ok(Elements(out))
}

impl Elements {
    /// Znaki do zakodowania; `None` = FNC1 (na początku i po polach zmiennej długości).
    pub fn chars(&self) -> Vec<Option<u8>> {
        let mut out = vec![None];
        for (i, (ai, v)) in self.0.iter().enumerate() {
            out.extend(ai.bytes().chain(v.bytes()).map(Some));
            if fixed(ai).is_none() && i + 1 < self.0.len() {
                out.push(None);
            }
        }
        out
    }
}
