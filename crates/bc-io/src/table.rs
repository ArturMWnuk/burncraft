//! Tabele z plików CSV i XLSX (ADR 0020 §3).

use std::io::Cursor;

use bc_doc::data::{MAX_CELL, MAX_CELLS, MAX_ROWS};
use calamine::{Data, Reader};

use crate::IoError;

/// Największy wczytywany plik.
pub const MAX_BYTES: u64 = 64 << 20;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TableOptions<'a> {
    /// Pierwszy wiersz to nazwy kolumn.
    pub header: bool,
    /// CSV: separator; brak = rozpoznany.
    pub delimiter: Option<char>,
    /// XLSX: arkusz; brak = pierwszy.
    pub sheet: Option<&'a str>,
}

impl Default for TableOptions<'_> {
    fn default() -> Self {
        TableOptions {
            header: true,
            delimiter: None,
            sheet: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TableData {
    pub columns: Vec<String>,
    /// Wiersze bez pustych, każdy z tyloma komórkami, ile jest kolumn.
    pub rows: Vec<Vec<String>>,
    /// Wczytany arkusz i wszystkie arkusze (XLSX).
    pub sheet: Option<String>,
    pub sheets: Vec<String>,
}

fn bad<T>(m: impl Into<String>) -> Result<T, IoError> {
    Err(IoError::Parse(m.into()))
}

pub fn read_file(path: &std::path::Path, opt: &TableOptions) -> Result<TableData, IoError> {
    let io = |e: std::io::Error| IoError::Io(format!("{}: {e}", path.display()));
    if std::fs::metadata(path).map_err(io)?.len() > MAX_BYTES {
        return bad(format!("plik większy niż {} MB", MAX_BYTES >> 20));
    }
    read(&std::fs::read(path).map_err(io)?, opt)
}

/// Rodzaj pliku rozpoznaje treść: XLSX to archiwum ZIP.
pub fn read(data: &[u8], opt: &TableOptions) -> Result<TableData, IoError> {
    if data.starts_with(b"PK\x03\x04") {
        xlsx(data, opt)
    } else if data.starts_with(&[0xD0, 0xCF, 0x11, 0xE0]) {
        Err(IoError::Unsupported(
            "stary plik XLS — zapisz go jako XLSX albo CSV".into(),
        ))
    } else {
        csv(data, opt)
    }
}

/// Tekst z rozpoznaniem kodowania: BOM, UTF-8, a w ostateczności Windows-1250
/// (tak zapisuje CSV polski Excel).
fn decode(data: &[u8]) -> Result<String, IoError> {
    let text = match encoding_rs::Encoding::for_bom(data) {
        Some((e, n)) => e.decode_without_bom_handling(&data[n..]).0.into_owned(),
        None => match std::str::from_utf8(data) {
            Ok(s) => s.to_string(),
            Err(_) => encoding_rs::WINDOWS_1250.decode(data).0.into_owned(),
        },
    };
    if text.contains('\0') {
        return bad("to nie jest plik CSV ani XLSX");
    }
    Ok(text)
}

fn parse(text: &str, delimiter: u8) -> Result<Vec<Vec<String>>, IoError> {
    let mut r = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .delimiter(delimiter)
        .from_reader(text.as_bytes());
    let mut out = Vec::new();
    for rec in r.records() {
        let rec = rec.map_err(|e| IoError::Parse(format!("CSV: {e}")))?;
        out.push(rec.iter().map(str::to_string).collect());
        if out.len() > MAX_ROWS + 1 {
            return too_big();
        }
    }
    Ok(out)
}

fn too_big<T>() -> Result<T, IoError> {
    bad(format!(
        "tabela jest za duża (najwyżej {MAX_ROWS} wierszy i {MAX_CELLS} komórek)"
    ))
}

fn csv(data: &[u8], opt: &TableOptions) -> Result<TableData, IoError> {
    let text = decode(data)?;
    // Excel zapisuje czasem separator w pierwszym wierszu
    let (hint, body) = match text.strip_prefix("sep=") {
        Some(r) => (
            r.chars().next(),
            r.split_once('\n').map_or("", |(_, rest)| rest),
        ),
        None => (None, text.as_str()),
    };
    let delimiter = match opt.delimiter.or(hint) {
        Some(c) if c.is_ascii() && !matches!(c, '"' | '\n' | '\r') => c as u8,
        Some(c) => return bad(format!("separator {c:?}: jeden znak ASCII")),
        None => guess(body),
    };
    finish(parse(body, delimiter)?, opt.header, None, Vec::new())
}

/// Separator, który dzieli pierwsze wiersze na najwięcej równych kolumn.
fn guess(text: &str) -> u8 {
    let head: String = text.lines().take(20).collect::<Vec<_>>().join("\n");
    let score = |d: u8| {
        let rows = parse(&head, d).unwrap_or_default();
        let n = rows.first().map_or(0, Vec::len);
        let same = rows.iter().filter(|r| r.len() == n).count();
        if n < 2 {
            0
        } else {
            same * 1000 / rows.len() * 100 + n.min(99)
        }
    };
    // przy remisie wygrywa pierwszy
    b";\t,|"
        .iter()
        .copied()
        .rev()
        .max_by_key(|d| score(*d))
        .filter(|d| score(*d) > 0)
        .unwrap_or(b';')
}

fn xlsx(data: &[u8], opt: &TableOptions) -> Result<TableData, IoError> {
    let err = |e: calamine::XlsxError| IoError::Parse(format!("XLSX: {e}"));
    let mut book: calamine::Xlsx<_> = calamine::Xlsx::new(Cursor::new(data)).map_err(err)?;
    let sheets = book.sheet_names();
    let name = match opt.sheet {
        Some(s) if sheets.iter().any(|x| x == s) => s.to_string(),
        Some(s) => return bad(format!("nie ma arkusza „{s}” (są: {})", sheets.join(", "))),
        None => match sheets.first() {
            Some(s) => s.clone(),
            None => return bad("XLSX nie ma arkuszy"),
        },
    };
    let range = book.worksheet_range(&name).map_err(err)?;
    let (h, w) = range.get_size();
    if h > MAX_ROWS + 1 || h.saturating_mul(w) > MAX_CELLS {
        return too_big();
    }
    let rows = range.rows().map(|r| r.iter().map(cell).collect()).collect();
    finish(rows, opt.header, Some(name), sheets)
}

/// Wartość komórki tak, jak się ją czyta: liczby całkowite bez „.0”, daty ISO.
fn cell(c: &Data) -> String {
    match c {
        Data::Empty | Data::Error(_) => String::new(),
        Data::String(s) => s.clone(),
        Data::Bool(b) => if *b { "TRUE" } else { "FALSE" }.into(),
        Data::Int(i) => i.to_string(),
        // Display liczby zmiennoprzecinkowej nie używa wykładnika
        Data::Float(f) => f.to_string(),
        Data::DateTime(d) => match d.as_datetime() {
            Some(t) if d.is_datetime() => {
                let time = t.time();
                let midnight = time == Default::default();
                if d.as_f64() < 1.0 {
                    time.format("%H:%M:%S").to_string()
                } else if midnight {
                    t.format("%Y-%m-%d").to_string()
                } else {
                    t.format("%Y-%m-%d %H:%M:%S").to_string()
                }
            }
            _ => d.as_f64().to_string(),
        },
        Data::DateTimeIso(s) | Data::DurationIso(s) => s.clone(),
    }
}

fn finish(
    mut rows: Vec<Vec<String>>,
    header: bool,
    sheet: Option<String>,
    sheets: Vec<String>,
) -> Result<TableData, IoError> {
    for r in &mut rows {
        for c in r.iter_mut() {
            *c = c.trim().to_string();
            if c.chars().count() > MAX_CELL {
                return bad(format!("komórka dłuższa niż {MAX_CELL} znaków"));
            }
        }
    }
    rows.retain(|r| r.iter().any(|c| !c.is_empty()));
    if rows.is_empty() {
        return bad("tabela jest pusta");
    }
    let mut names = if header { rows.remove(0) } else { Vec::new() };
    // puste kolumny na końcu to pozostałość po arkuszu
    let used = |r: &[String]| r.iter().rposition(|c| !c.is_empty()).map_or(0, |i| i + 1);
    let n = rows
        .iter()
        .map(|r| used(r))
        .max()
        .unwrap_or(0)
        .max(used(&names));
    if n.saturating_mul(rows.len()) > MAX_CELLS || rows.len() > MAX_ROWS {
        return too_big();
    }
    names.resize(n, String::new());
    let mut columns: Vec<String> = Vec::with_capacity(n);
    for (i, name) in names.into_iter().enumerate() {
        // nawiasy klamrowe i końce wierszy nie dałyby się zapisać w szablonie
        let clean: String = name
            .chars()
            .map(|c| {
                if matches!(c, '{' | '}') || c.is_control() {
                    ' '
                } else {
                    c
                }
            })
            .collect();
        let base = match clean.split_whitespace().collect::<Vec<_>>().join(" ") {
            s if s.is_empty() => format!("Kolumna {}", i + 1),
            s => s,
        };
        let mut name = base.clone();
        let mut k = 2;
        while columns.contains(&name) {
            name = format!("{base} {k}");
            k += 1;
        }
        columns.push(name);
    }
    for r in &mut rows {
        r.resize(n, String::new());
    }
    Ok(TableData {
        columns,
        rows,
        sheet,
        sheets,
    })
}
