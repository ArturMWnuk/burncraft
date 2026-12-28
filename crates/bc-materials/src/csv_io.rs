//! CSV biblioteki materiałów (REQ-07-090, ADR 0016 §3).

use serde_json::Value;

use crate::library::{Entry, Settings, Source};

/// Kolumny pliku, w kolejności zapisu.
const COLUMNS: [&str; 20] = [
    "id",
    "material",
    "thickness_mm",
    "operation",
    "device",
    "source",
    "lens_focal_mm",
    "mode",
    "speed_mm_s",
    "power_max_pct",
    "power_min_pct",
    "passes",
    "air_assist",
    "interval_mm",
    "kerf_mm",
    "z_offset_mm",
    "note",
    "modified_ms",
    "photos",
    "params_json",
];

const REQUIRED: [&str; 4] = ["material", "operation", "mode", "speed_mm_s"];

/// Arkusz traktuje taki początek jako formułę.
fn risky(s: &str) -> bool {
    s.trim_start_matches('\'')
        .starts_with(['=', '+', '-', '@', '\t'])
}

fn guard(s: &str) -> String {
    if risky(s) {
        format!("'{s}")
    } else {
        s.to_string()
    }
}

fn unguard(s: &str) -> String {
    match s.strip_prefix('\'') {
        Some(r) if risky(r) => r.to_string(),
        _ => s.to_string(),
    }
}

fn mode_name(s: &Settings) -> String {
    serde_json::to_value(s.mode)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default()
}

/// Zapis: `separator` `,` (kropka dziesiętna) albo `;` (przecinek dziesiętny).
pub fn write(entries: &[Entry], separator: char) -> Result<String, String> {
    let num = |v: f64| {
        let s = v.to_string();
        if separator == ';' {
            s.replace('.', ",")
        } else {
            s
        }
    };
    let opt = |v: Option<f64>| v.map(num).unwrap_or_default();
    let mut w = csv::WriterBuilder::new()
        .delimiter(separator as u8)
        .terminator(csv::Terminator::CRLF)
        .from_writer(Vec::new());
    let fail = |e: csv::Error| format!("CSV: {e}");
    w.write_record(COLUMNS).map_err(fail)?;
    for e in entries {
        let (s, p) = (&e.settings, &e.settings.params);
        let mut rest = serde_json::to_value(p).map_err(|e| e.to_string())?;
        if let Some(m) = rest.as_object_mut() {
            for k in ["interval", "kerf", "z_offset"] {
                m.remove(k);
            }
            // tylko wartości inne niż domyślne: krótszy i czytelniejszy plik
            let def = serde_json::to_value(bc_doc::LayerParams::default()).unwrap_or_default();
            m.retain(|k, v| def.get(k) != Some(v));
        }
        w.write_record([
            e.id.clone(),
            guard(&e.material),
            opt(e.thickness),
            guard(&e.operation),
            guard(e.device.as_deref().unwrap_or("")),
            e.source.map_or("", Source::as_str).to_string(),
            opt(e.lens_focal),
            mode_name(s),
            num(s.speed),
            num(s.power_max),
            num(s.power_min),
            s.passes.to_string(),
            u8::from(s.air_assist).to_string(),
            num(p.interval),
            num(p.kerf),
            num(p.z_offset),
            guard(&e.note),
            e.modified_ms.to_string(),
            e.photos.join(" "),
            rest.to_string(),
        ])
        .map_err(fail)?;
    }
    let bytes = w.into_inner().map_err(|e| format!("CSV: {e}"))?;
    // BOM: arkusz rozpoznaje UTF-8
    Ok(format!(
        "\u{feff}{}",
        String::from_utf8(bytes).map_err(|e| e.to_string())?
    ))
}

/// Odczyt: separator z nagłówka, kropka albo przecinek dziesiętny. Zwraca wpisy i uwagi.
pub fn read(text: &str) -> Result<(Vec<Entry>, Vec<String>), String> {
    let text = text.trim_start_matches('\u{feff}');
    let head = text.lines().next().unwrap_or("");
    let sep = [';', '\t', ',']
        .into_iter()
        .max_by_key(|c| head.matches(*c).count())
        .expect("separator");
    let mut r = csv::ReaderBuilder::new()
        .delimiter(sep as u8)
        .flexible(true)
        .from_reader(text.as_bytes());
    let cols: Vec<String> = r
        .headers()
        .map_err(|e| format!("CSV: {e}"))?
        .iter()
        .map(|c| c.trim().to_lowercase())
        .collect();
    let missing: Vec<&str> = REQUIRED
        .into_iter()
        .filter(|k| !cols.iter().any(|c| c == k))
        .collect();
    if !missing.is_empty() {
        return Err(format!("CSV: brak kolumn {}", missing.join(", ")));
    }
    let mut warnings = Vec::new();
    let unknown: Vec<&str> = cols
        .iter()
        .map(String::as_str)
        .filter(|c| !c.is_empty() && !COLUMNS.contains(c))
        .collect();
    if !unknown.is_empty() {
        warnings.push(format!(
            "pominięte nieznane kolumny: {}",
            unknown.join(", ")
        ));
    }
    let mut out = Vec::new();
    for rec in r.records() {
        let rec = rec.map_err(|e| format!("CSV: {e}"))?;
        let row = rec.position().map_or(0, |p| p.line());
        if rec.iter().all(|f| f.trim().is_empty()) {
            continue;
        }
        let get = |k: &str| -> &str {
            cols.iter()
                .position(|c| c == k)
                .and_then(|i| rec.get(i))
                .unwrap_or("")
        };
        let e = entry(&get).map_err(|e| format!("CSV, wiersz {row}: {e}"))?;
        out.push(e);
    }
    Ok((out, warnings))
}

fn entry<'a>(get: &dyn Fn(&str) -> &'a str) -> Result<Entry, String> {
    let num = |k: &str| -> Result<Option<f64>, String> {
        let s = get(k).trim();
        if s.is_empty() {
            return Ok(None);
        }
        s.replace(',', ".")
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
            .map(Some)
            .ok_or_else(|| format!("{k}: „{s}” nie jest liczbą"))
    };
    let whole = |k: &str| -> Result<Option<u64>, String> {
        match num(k)? {
            None => Ok(None),
            Some(v) if v >= 0.0 && v.fract() == 0.0 => Ok(Some(v as u64)),
            Some(v) => Err(format!("{k}: {v} nie jest liczbą całkowitą")),
        }
    };
    let json = match get("params_json").trim() {
        "" => Value::Object(Default::default()),
        s => serde_json::from_str(s).map_err(|e| format!("params_json: {e}"))?,
    };
    let mut params: bc_doc::LayerParams =
        serde_json::from_value(json).map_err(|e| format!("params_json: {e}"))?;
    if let Some(v) = num("interval_mm")? {
        params.interval = v;
    }
    if let Some(v) = num("kerf_mm")? {
        params.kerf = v;
    }
    if let Some(v) = num("z_offset_mm")? {
        params.z_offset = v;
    }
    let mode = get("mode").trim().to_lowercase();
    let source = get("source").trim();
    let power_max = num("power_max_pct")?.unwrap_or(20.0);
    let mut e = Entry {
        id: get("id").trim().to_string(),
        material: unguard(get("material")),
        thickness: num("thickness_mm")?,
        operation: unguard(get("operation")),
        device: Some(unguard(get("device"))),
        source: if source.is_empty() {
            None
        } else {
            Some(Source::parse(source).ok_or_else(|| format!("source: nieznane „{source}”"))?)
        },
        lens_focal: num("lens_focal_mm")?,
        note: unguard(get("note")),
        photos: get("photos")
            .split_whitespace()
            .map(str::to_string)
            .collect(),
        settings: Settings {
            mode: serde_json::from_value(Value::String(mode.clone()))
                .map_err(|_| format!("mode: nieznany „{mode}”"))?,
            speed: num("speed_mm_s")?.ok_or("speed_mm_s: brak wartości")?,
            power_max,
            power_min: num("power_min_pct")?.unwrap_or(0.0),
            passes: whole("passes")?.map_or(1, |v| v.min(u32::MAX as u64) as u32),
            air_assist: match get("air_assist").trim().to_lowercase().as_str() {
                "" | "1" | "true" | "tak" | "yes" => true,
                "0" | "false" | "nie" | "no" => false,
                s => return Err(format!("air_assist: „{s}” (1 albo 0)")),
            },
            params,
        },
        modified_ms: whole("modified_ms")?.unwrap_or(0),
    };
    e.normalize()?;
    Ok(e)
}
