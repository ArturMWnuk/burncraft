//! Dane zmienne (ADR 0020 §3): numery seryjne, daty i tabele wstawiane w teksty i kody
//! w nawiasach klamrowych. Rekordy liczymy od 1.

use std::collections::BTreeMap;
use std::sync::Arc;

use chrono::format::{Item, StrftimeItems};
use chrono::{Days, Months, NaiveDateTime};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::text::Run;
use crate::{Document, Kind, Object};

/// Najwięcej wierszy jednej tabeli.
pub const MAX_ROWS: usize = 100_000;
/// Najwięcej komórek jednej tabeli.
pub const MAX_CELLS: usize = 1_000_000;
/// Najdłuższa treść jednej komórki, znaki.
pub const MAX_CELL: usize = 10_000;
/// Największy numer rekordu.
pub const MAX_RECORD: u64 = 1_000_000_000;

/// Pole liczone przez program.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Field {
    /// Numer seryjny: rekord 1 = start, każdy następny o `step` dalej.
    Serial {
        #[serde(default = "one")]
        start: i64,
        #[serde(default = "one")]
        step: i64,
        /// Ostatni numer; brak = bez końca.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        end: Option<i64>,
        /// Najmniejsza liczba cyfr; krótsze numery dostają zera z przodu.
        #[serde(default)]
        digits: u32,
        /// Podstawa zapisu: 10, 16 albo 36.
        #[serde(default = "ten")]
        radix: u32,
        /// Po ostatnim numerze zacznij od początku.
        #[serde(default)]
        wrap: bool,
    },
    /// Data i godzina z chwili startu zadania.
    Date {
        /// Zapis strftime, np. %Y-%m-%d, %d.%m.%Y %H:%M, %V (numer tygodnia).
        #[serde(default = "iso_date")]
        format: String,
        /// Przesunięcie w dniach.
        #[serde(default)]
        days: i32,
        /// Przesunięcie w miesiącach.
        #[serde(default)]
        months: i32,
    },
}

fn one() -> i64 {
    1
}

fn ten() -> u32 {
    10
}

fn iso_date() -> String {
    "%Y-%m-%d".into()
}

impl Field {
    /// Liczba różnych wartości; `None` = bez końca.
    pub fn len(&self) -> Option<u64> {
        match *self {
            Field::Serial {
                start,
                step,
                end: Some(end),
                wrap: false,
                ..
            } => Some(steps(start, step, end)),
            _ => None,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == Some(0)
    }

    /// Wartość dla numeru `i` (od 0); `None` = za końcem.
    pub fn value(&self, i: u64, now: NaiveDateTime) -> Result<Option<String>, String> {
        match self {
            Field::Serial {
                start,
                step,
                end,
                digits,
                radix,
                wrap,
            } => {
                let i = match end {
                    Some(e) => {
                        let n = steps(*start, *step, *e);
                        match (i < n, wrap) {
                            (true, _) => i,
                            (false, true) => i % n,
                            (false, false) => return Ok(None),
                        }
                    }
                    None => i,
                };
                let v = i128::from(*start) + i128::from(*step) * i128::from(i);
                Ok(Some(number(v, *radix, *digits)))
            }
            Field::Date {
                format,
                days,
                months,
            } => {
                let step = Months::new(months.unsigned_abs());
                let t = if *months < 0 {
                    now.checked_sub_months(step)
                } else {
                    now.checked_add_months(step)
                };
                let step = Days::new(u64::from(days.unsigned_abs()));
                t.and_then(|t| {
                    if *days < 0 {
                        t.checked_sub_days(step)
                    } else {
                        t.checked_add_days(step)
                    }
                })
                .map(|t| Some(t.format(format).to_string()))
                .ok_or_else(|| "data poza zakresem kalendarza".into())
            }
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        match self {
            Field::Serial {
                start,
                step,
                end,
                digits,
                radix,
                ..
            } => {
                if *step == 0 {
                    return Err("krok numeracji musi być różny od 0".into());
                }
                if end.is_some_and(|e| (e < *start) == (*step > 0) && e != *start) {
                    return Err("koniec numeracji leży przed początkiem".into());
                }
                if !matches!(radix, 10 | 16 | 36) {
                    return Err("podstawa numeracji: 10, 16 albo 36".into());
                }
                if *digits > 30 {
                    return Err("najwyżej 30 cyfr".into());
                }
            }
            Field::Date { format, .. } => {
                if format.is_empty() || format.chars().count() > 100 {
                    return Err("format daty: od 1 do 100 znaków".into());
                }
                // strefy czasowej nie ma w czasie miejscowym, a zapis z nią przerywałby program
                let now = NaiveDateTime::default();
                let known = StrftimeItems::new(format).all(|i| !matches!(i, Item::Error)) && {
                    use std::fmt::Write;
                    write!(String::new(), "{}", now.format(format)).is_ok()
                };
                if !known {
                    return Err(format!("format daty „{format}” ma nieznane oznaczenie"));
                }
            }
        }
        Ok(())
    }
}

fn steps(start: i64, step: i64, end: i64) -> u64 {
    let n = (i128::from(end) - i128::from(start)) / i128::from(step) + 1;
    u64::try_from(n.max(1)).unwrap_or(u64::MAX)
}

fn number(v: i128, radix: u32, digits: u32) -> String {
    let mut n = v.unsigned_abs();
    let mut s = Vec::new();
    while n > 0 || s.is_empty() {
        let d = char::from_digit((n % u128::from(radix)) as u32, radix).unwrap_or('0');
        s.push(d.to_ascii_uppercase());
        n /= u128::from(radix);
    }
    while s.len() < digits as usize {
        s.push('0');
    }
    if v < 0 {
        s.push('-');
    }
    s.iter().rev().collect()
}

/// Tabela z pliku CSV albo XLSX. Wiersze są zapisane w projekcie.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Table {
    /// Plik, z którego pochodzi (do ponownego wczytania i ścieżek obrazów).
    pub path: String,
    /// Arkusz pliku XLSX.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sheet: Option<String>,
    /// Pierwszy wiersz pliku to nazwy kolumn.
    pub header: bool,
    /// Separator wymuszony przez użytkownika.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delimiter: Option<char>,
    pub columns: Vec<String>,
    /// `Arc`: historia cofania nie kopiuje danych.
    #[serde(with = "shared")]
    pub rows: Arc<Vec<Vec<String>>>,
}

mod shared {
    use super::Arc;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    type Rows = Vec<Vec<String>>;

    pub fn serialize<S: Serializer>(v: &Arc<Rows>, s: S) -> Result<S::Ok, S::Error> {
        v.as_ref().serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Arc<Rows>, D::Error> {
        Rows::deserialize(d).map(Arc::new)
    }
}

/// Dane zmienne dokumentu.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VariableData {
    /// Bieżący rekord, od 1.
    #[serde(default = "first")]
    pub record: u64,
    /// Po zakończonym zadaniu przejdź dalej.
    #[serde(default = "yes")]
    pub auto_advance: bool,
    /// O ile rekordów; brak = tyle, ile jest na arkuszu.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub advance: Option<u32>,
    #[serde(default)]
    pub fields: BTreeMap<String, Field>,
    #[serde(default)]
    pub sources: BTreeMap<String, Table>,
}

fn first() -> u64 {
    1
}

fn yes() -> bool {
    true
}

impl Default for VariableData {
    fn default() -> Self {
        VariableData {
            record: 1,
            auto_advance: true,
            advance: None,
            fields: BTreeMap::new(),
            sources: BTreeMap::new(),
        }
    }
}

/// Powiązanie obiektu z danymi.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Binding {
    /// Ile rekordów za bieżącym.
    #[serde(default)]
    pub offset: u32,
    /// Usuń wiersze tekstu, które po wstawieniu danych są puste.
    #[serde(default)]
    pub skip_empty_lines: bool,
    /// Tylko grupa: zawartość z pliku wskazanego w danych.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<ImageBinding>,
}

/// Obraz albo SVG, którego ścieżka stoi w danych; wpisany w ramkę od (0, 0) do (w, h).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImageBinding {
    pub template: String,
    pub w: f64,
    pub h: f64,
    /// Plik, z którego pochodzi bieżąca zawartość.
    #[serde(default)]
    pub shown: String,
    /// Dlaczego zawartości nie ma.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Kawałek szablonu.
#[derive(Debug, PartialEq)]
enum Part {
    Text(char),
    Field(String),
}

/// Rozkłada szablon na znaki i pola; przy każdym kawałku numer pierwszego znaku.
fn split(t: &[char]) -> Result<Vec<(usize, Part)>, String> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < t.len() {
        match (t[i], t.get(i + 1)) {
            ('{', Some('{')) | ('}', Some('}')) => {
                out.push((i, Part::Text(t[i])));
                i += 2;
            }
            ('{', _) => {
                let n = t[i + 1..]
                    .iter()
                    .position(|c| matches!(c, '{' | '}' | '\n'))
                    .filter(|n| t[i + 1 + n] == '}')
                    .ok_or("brak nawiasu } (zwykły nawias zapisuje się podwójnie: {{)")?;
                let name: String = t[i + 1..i + 1 + n].iter().collect();
                out.push((i, Part::Field(name.trim().to_string())));
                i += n + 2;
            }
            ('}', _) => {
                return Err("nawias } bez { (zwykły nawias zapisuje się podwójnie: }})".into())
            }
            (c, _) => {
                out.push((i, Part::Text(c)));
                i += 1;
            }
        }
    }
    Ok(out)
}

/// Nazwy pól w szablonie.
pub fn placeholders(template: &str) -> Result<Vec<String>, String> {
    let t: Vec<char> = template.chars().collect();
    Ok(split(&t)?
        .into_iter()
        .filter_map(|(_, p)| match p {
            Part::Field(n) => Some(n),
            Part::Text(_) => None,
        })
        .collect())
}

/// Nazwa pola albo źródła, której da się użyć w nawiasach.
pub fn check_name(n: &str) -> Result<(), String> {
    if n.is_empty() || n.trim() != n || n.chars().count() > 60 {
        return Err("nazwa: od 1 do 60 znaków, bez spacji na brzegach".into());
    }
    if n.chars()
        .any(|c| matches!(c, '{' | '}' | '.') || c.is_control())
    {
        return Err("nazwa nie może mieć nawiasów klamrowych ani kropki".into());
    }
    Ok(())
}

impl VariableData {
    pub fn is_default(&self) -> bool {
        *self == VariableData::default()
    }

    /// Tabela i numer kolumny dla nazwy z nawiasów.
    pub fn column(&self, key: &str) -> Result<(&str, &Table, usize), String> {
        let at = |t: &Table, c: &str| t.columns.iter().position(|x| x == c);
        let found: Vec<_> = self
            .sources
            .iter()
            .filter_map(|(n, t)| at(t, key).map(|i| (n.as_str(), t, i)))
            .collect();
        match found[..] {
            [one] => return Ok(one),
            [(a, ..), (b, ..), ..] => {
                return Err(format!(
                "kolumna {{{key}}} jest w kilku źródłach — napisz {{{a}.{key}}} albo {{{b}.{key}}}"
            ))
            }
            [] => {}
        }
        key.split_once('.')
            .and_then(|(s, c)| {
                let (n, t) = self.sources.get_key_value(s.trim())?;
                Some((n.as_str(), t, at(t, c.trim())?))
            })
            .ok_or_else(|| format!("nieznane pole {{{key}}}"))
    }

    /// Wartość pola dla obiektu przesuniętego o `offset` rekordów; `None` = koniec danych.
    pub fn value(
        &self,
        key: &str,
        offset: u32,
        now: NaiveDateTime,
    ) -> Result<Option<String>, String> {
        let i = self.record - 1 + u64::from(offset);
        if let Some(f) = self.fields.get(key) {
            return f.value(i, now);
        }
        let (_, t, c) = self.column(key)?;
        Ok(usize::try_from(i)
            .ok()
            .and_then(|i| t.rows.get(i))
            .map(|r| r[c].clone()))
    }

    /// Fragmenty tekstu z wstawionymi danymi; wartość ma styl nawiasu otwierającego.
    /// `None` = co najmniej jedno pole jest za końcem danych.
    pub fn fill_runs(
        &self,
        runs: &[Run],
        offset: u32,
        skip_empty_lines: bool,
        now: NaiveDateTime,
    ) -> Result<Option<Vec<Run>>, String> {
        let chars: Vec<(char, usize)> = runs
            .iter()
            .enumerate()
            .flat_map(|(i, r)| r.text.chars().map(move |c| (c, i)))
            .collect();
        let plain: Vec<char> = chars.iter().map(|c| c.0).collect();
        // wiersz: kawałki z numerem stylu i to, czy było w nim pole
        let mut lines: Vec<(Vec<(String, usize)>, bool)> = vec![Default::default()];
        for (at, p) in split(&plain)? {
            let style = chars[at].1;
            match p {
                Part::Text('\n') => {
                    let line = lines.last_mut().expect("jest wiersz");
                    line.0.push(("\n".into(), style));
                    lines.push(Default::default());
                }
                Part::Text(c) => {
                    let line = &mut lines.last_mut().expect("jest wiersz").0;
                    match line.last_mut() {
                        Some((s, i)) if *i == style => s.push(c),
                        _ => line.push((c.into(), style)),
                    }
                }
                Part::Field(n) => {
                    let Some(v) = self.value(&n, offset, now)? else {
                        return Ok(None);
                    };
                    let line = lines.last_mut().expect("jest wiersz");
                    line.0
                        .push((v.replace("\r\n", "\n").replace('\r', "\n"), style));
                    line.1 = true;
                }
            }
        }
        if skip_empty_lines {
            lines.retain(|(l, field)| !field || l.iter().any(|(s, _)| !s.trim().is_empty()));
            // po usunięciu ostatniego wiersza poprzedni nie ma już dokąd przechodzić
            if let Some((l, _)) = lines.last_mut() {
                if l.last().is_some_and(|(s, _)| s == "\n") {
                    l.pop();
                }
            }
        }
        let mut out: Vec<Run> = lines
            .into_iter()
            .flat_map(|(l, _)| l)
            .map(|(text, i)| Run {
                text,
                ..runs[i].clone()
            })
            .collect();
        if out.is_empty() {
            out.extend(runs.first().map(|r| Run {
                text: String::new(),
                ..r.clone()
            }));
        }
        Ok(Some(out))
    }

    /// Treść z wstawionymi danymi; `None` = koniec danych.
    pub fn fill(
        &self,
        template: &str,
        offset: u32,
        now: NaiveDateTime,
    ) -> Result<Option<String>, String> {
        let run = Run {
            text: template.into(),
            ..Run::default()
        };
        let r = self.fill_runs(&[run], offset, false, now)?;
        Ok(r.map(|r| r.into_iter().map(|r| r.text).collect()))
    }

    pub fn validate(&self) -> Result<(), String> {
        if !(1..=MAX_RECORD).contains(&self.record) {
            return Err(format!("numer rekordu: od 1 do {MAX_RECORD}"));
        }
        if self.advance.is_some_and(|a| a > 1_000_000) {
            return Err("przyrost po zadaniu: najwyżej 1000000 rekordów".into());
        }
        for (n, f) in &self.fields {
            check_name(n)
                .and_then(|()| f.validate())
                .map_err(|e| format!("pole {n}: {e}"))?;
        }
        for (n, t) in &self.sources {
            let bad = |m: &str| Err(format!("źródło {n}: {m}"));
            if let Err(e) = check_name(n) {
                return bad(&e);
            }
            if t.columns.is_empty() || t.rows.iter().any(|r| r.len() != t.columns.len()) {
                return bad("wiersze mają różną liczbę kolumn");
            }
            if t.rows.len() > MAX_ROWS || t.rows.len() * t.columns.len() > MAX_CELLS {
                return bad("za dużo danych");
            }
        }
        Ok(())
    }
}

impl Object {
    /// Szablon obiektu powiązanego z danymi: treść i powiązanie.
    pub fn template(&self) -> Option<(String, &Binding)> {
        let b = self.data.as_deref()?;
        let t = match &self.kind {
            Kind::Text { spec, .. } => spec.plain(),
            Kind::Code { spec, .. } => spec.data.clone(),
            Kind::Group { .. } => b.image.as_ref()?.template.clone(),
            _ => return None,
        };
        Some((t, b))
    }
}

impl Document {
    /// Obiekty powiązane z danymi, w kolejności rysowania.
    pub fn bound(&self) -> Vec<&Object> {
        self.all_objects()
            .into_iter()
            .filter(|o| o.template().is_some())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> NaiveDateTime {
        "2026-01-31T14:05:09".parse().unwrap()
    }

    fn data(record: u64) -> VariableData {
        let table = |columns: &[&str], rows: &[&[&str]]| Table {
            path: "dane.csv".into(),
            sheet: None,
            header: true,
            delimiter: None,
            columns: columns.iter().map(|s| s.to_string()).collect(),
            rows: Arc::new(
                rows.iter()
                    .map(|r| r.iter().map(|s| s.to_string()).collect())
                    .collect(),
            ),
        };
        let serial = |start, step, end, digits, radix, wrap| Field::Serial {
            start,
            step,
            end,
            digits,
            radix,
            wrap,
        };
        VariableData {
            record,
            fields: [
                ("nr", serial(98, 1, None, 4, 10, false)),
                ("hex", serial(254, 1, None, 2, 16, false)),
                ("trzy", serial(1, 1, Some(3), 0, 10, false)),
                ("koło", serial(1, 2, Some(5), 0, 10, true)),
                ("wstecz", serial(1, -1, None, 2, 10, false)),
                (
                    "data",
                    Field::Date {
                        format: "%d.%m.%Y %H:%M".into(),
                        days: 0,
                        months: 1,
                    },
                ),
            ]
            .into_iter()
            .map(|(n, f)| (n.to_string(), f))
            .collect(),
            sources: [
                (
                    "ludzie".to_string(),
                    table(
                        &["Imię", "Firma", "Kod"],
                        &[&["Ala", "", "1"], &["Jan", "Tartak", "2"]],
                    ),
                ),
                (
                    "towary".to_string(),
                    table(&["Kod"], &[&["X"], &["Y"], &["Z"]]),
                ),
            ]
            .into(),
            ..VariableData::default()
        }
    }

    fn fill(t: &str, record: u64) -> Result<Option<String>, String> {
        data(record).fill(t, 0, now())
    }

    #[test]
    fn req_05_026_serial_numbers() {
        assert_eq!(fill("{nr}", 1).unwrap().unwrap(), "0098");
        assert_eq!(fill("SN-{nr}/{hex}", 3).unwrap().unwrap(), "SN-0100/100");
        assert_eq!(fill("{wstecz}", 3).unwrap().unwrap(), "-01");
        // koniec zakresu i zawijanie
        assert_eq!(fill("{trzy}", 3).unwrap().unwrap(), "3");
        assert_eq!(fill("{trzy}", 4).unwrap(), None);
        assert_eq!(fill("{koło}", 3).unwrap().unwrap(), "5");
        assert_eq!(fill("{koło}", 4).unwrap().unwrap(), "1");
        // przesunięcie obiektu
        let v = data(1).fill("{nr}", 9, now()).unwrap().unwrap();
        assert_eq!(v, "0107");
    }

    #[test]
    fn req_05_026_bad_ranges_are_refused() {
        let f = |start, step, end, radix| {
            Field::Serial {
                start,
                step,
                end,
                digits: 0,
                radix,
                wrap: false,
            }
            .validate()
        };
        assert!(f(1, 1, None, 10).is_ok() && f(5, -1, Some(1), 36).is_ok());
        assert!(f(3, 1, Some(3), 10).is_ok() && f(3, -1, Some(3), 10).is_ok());
        for (s, st, e, r) in [
            (1, 0, None, 10),
            (5, 1, Some(1), 10),
            (1, -1, Some(5), 10),
            (1, 1, None, 7),
        ] {
            assert!(f(s, st, e, r).is_err(), "{s} {st} {e:?} {r}");
        }
        // skrajne wartości nie przerywają programu
        let big = Field::Serial {
            start: i64::MAX,
            step: i64::MAX,
            end: None,
            digits: 0,
            radix: 36,
            wrap: false,
        };
        assert!(big.value(u64::from(u32::MAX), now()).unwrap().is_some());
    }

    #[test]
    fn req_05_027_date_and_time() {
        // 31 stycznia + 1 miesiąc = ostatni dzień lutego
        assert_eq!(fill("{data}", 1).unwrap().unwrap(), "28.02.2026 14:05");
        let f = |format: &str, days| Field::Date {
            format: format.into(),
            days,
            months: 0,
        };
        let v = f("%G-W%V", -31).value(0, now()).unwrap().unwrap();
        assert_eq!(v, "2026-W01");
        assert!(f("%Y-%Q", 0).validate().is_err());
        // strefa czasowa nie jest znana
        assert!(f("%z", 0).validate().is_err());
        assert!(f("%Y", i32::MAX).value(0, now()).is_err());
    }

    #[test]
    fn req_05_034_columns_of_many_sources() {
        assert_eq!(fill("{Imię}: {towary.Kod}", 2).unwrap().unwrap(), "Jan: Y");
        assert!(fill("{Kod}", 1).unwrap_err().contains("ludzie.Kod"));
        assert!(fill("{Nazwisko}", 1).unwrap_err().contains("Nazwisko"));
        // krótsze źródło kończy się wcześniej
        assert_eq!(fill("{towary.Kod}", 3).unwrap().unwrap(), "Z");
        assert_eq!(fill("{Imię}", 3).unwrap(), None);
    }

    #[test]
    fn braces_can_be_written() {
        assert_eq!(fill("{{{nr}}}", 1).unwrap().unwrap(), "{0098}");
        assert!(fill("{nr", 1).is_err() && fill("nr}", 1).is_err());
        assert_eq!(placeholders("{a} {{b}} { c }").unwrap(), ["a", "c"]);
    }

    #[test]
    fn req_05_033_skip_empty_lines_and_keep_styles() {
        let run = |text: &str, size| Run {
            text: text.into(),
            size,
            ..Run::default()
        };
        let runs = [run("{Imię}\n{Fir", 10.0), run("ma}\n\nkoniec", 5.0)];
        let fill = |record, skip| {
            data(record)
                .fill_runs(&runs, 0, skip, now())
                .unwrap()
                .unwrap()
        };
        let text = |r: &[Run]| r.iter().map(|r| r.text.as_str()).collect::<String>();
        assert_eq!(text(&fill(1, false)), "Ala\n\n\nkoniec");
        // znika tylko wiersz z pustym polem, własny odstęp zostaje
        assert_eq!(text(&fill(1, true)), "Ala\n\nkoniec");
        let two = fill(2, true);
        assert_eq!(text(&two), "Jan\nTartak\n\nkoniec");
        let size = |s: &str| two.iter().find(|r| r.text == s).unwrap().size;
        assert_eq!((size("Tartak"), size("koniec")), (10.0, 5.0));
        // pusty ostatni wiersz znika razem z przejściem do niego
        let last = [run("{Imię}\n{Firma}", 10.0)];
        let r = data(1).fill_runs(&last, 0, true, now()).unwrap().unwrap();
        assert_eq!(text(&r), "Ala");
        let only = [run("{Firma}", 10.0)];
        let r = data(1).fill_runs(&only, 0, true, now()).unwrap().unwrap();
        assert_eq!((r.len(), text(&r).as_str()), (1, ""));
    }
}
