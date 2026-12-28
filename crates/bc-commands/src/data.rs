//! Dane zmienne jako polecenia (M4.5, ADR 0020 §3–4): pola, tabele, rekordy, scalanie
//! i przyrost po zadaniu.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use bc_doc::data::{check_name, placeholders, Binding, Field, ImageBinding, Table, MAX_RECORD};
use bc_doc::{Document, Kind, Object, ObjectId};
use bc_drivers::driver::JobStatus;
use bc_geom::Affine;
use bc_io::table::{read_file, TableData, TableOptions};
use bc_io::{ImportOptions, LayerBy};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::builtin::{created, ensure_in_range, finite, positive, world_bbox, IdsResult};
use crate::edit::{add, check_unlocked, invalid};
use crate::fonts::lock;
use crate::text::some;
use crate::{ok, parse, CmdError, Registry, SafetyTier, Session};

/// Najwięcej egzemplarzy w jednym scaleniu.
const MAX_MERGE: u64 = 10_000;
/// Domyślny odstęp między egzemplarzami, mm.
const GAP: f64 = 5.0;

/// Zadanie na urządzeniu, po którym rekord ma się przesunąć.
#[derive(Debug, Clone)]
pub struct Pending {
    pub(crate) device: String,
    pub(crate) job_id: u64,
    pub(crate) advance: u64,
    /// Rekord w chwili startu: ręczna zmiana w trakcie zadania wygrywa.
    pub(crate) record: u64,
}

impl Session {
    /// Czas wstawiany w pola daty.
    pub(crate) fn now(&self) -> chrono::NaiveDateTime {
        self.clock
            .unwrap_or_else(|| chrono::Local::now().naive_local())
    }

    /// Przesuwa rekord, jeśli zadanie z danymi właśnie się skończyło (REQ-05-032).
    /// Zatrzymane i nieudane zadanie zostawia rekord bez zmian.
    pub fn settle(&mut self) {
        let Some(p) = self.pending.clone() else {
            return;
        };
        let job = match self.machines.lock() {
            Ok(mut m) => m.driver(&p.device).map(|d| d.job()),
            Err(_) => None,
        };
        match job {
            Some(j) if j.id == p.job_id => match j.status {
                JobStatus::Running | JobStatus::Paused => return,
                JobStatus::Done if self.doc.data.record == p.record => {
                    let before = self.doc.clone();
                    self.doc.data.record = (p.record + p.advance).min(MAX_RECORD);
                    refresh(self, false);
                    self.history.record("data.record", before);
                    self.touch();
                }
                _ => {}
            },
            _ => {}
        }
        self.pending = None;
    }
}

// ---------- wstawianie danych ----------

/// Przelicza wszystkie obiekty powiązane z danymi. Kłopoty nie są błędami: pokazuje je
/// [`states`]. `reload` czyta ponownie pliki zmiennych obrazów.
pub(crate) fn refresh(s: &mut Session, reload: bool) {
    let ids: Vec<ObjectId> = s.doc.bound().iter().map(|o| o.id).collect();
    if ids.is_empty() {
        return;
    }
    let now = s.now();
    let lib = lock(&s.fonts).library(&s.doc);
    for id in ids {
        match s.doc.find(id).map(|o| &o.kind) {
            // brak fontu: zostają dotychczasowe kontury, a zadanie się nie zacznie
            Some(Kind::Text { .. }) => drop(crate::text::relayout(&mut s.doc, &lib, now, id)),
            Some(Kind::Code { .. }) => drop(crate::codes::relay(&mut s.doc, id, now)),
            Some(Kind::Group { .. }) => load_image(s, id, reload),
            _ => {}
        }
    }
}

/// Pełna ścieżka obrazu: względna liczy się od folderu pliku danych albo projektu.
fn image_path(s: &Session, template: &str, value: &str) -> Result<PathBuf, String> {
    let network = |p: &str| p.starts_with("\\\\") || p.starts_with("//");
    let base = placeholders(template)?
        .iter()
        .find_map(|k| s.doc.data.column(k).ok())
        .map(|(_, t, _)| PathBuf::from(&t.path))
        .or_else(|| s.path.clone())
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let p = Path::new(value.trim());
    let full = match base {
        Some(b) if p.is_relative() => b.join(p),
        _ if p.is_absolute() => p.to_path_buf(),
        _ => return Err(format!("{value}: zapisz projekt albo podaj pełną ścieżkę")),
    };
    // otwarcie cudzego projektu nie może wywołać połączenia sieciowego
    if network(value.trim()) || network(&full.to_string_lossy()) {
        return Err(format!("{value}: ścieżki sieciowe są niedozwolone"));
    }
    Ok(full)
}

/// Zawartość pliku wpisana w ramkę `w` × `h`, wyśrodkowana.
fn picture(s: &mut Session, path: &Path, layer: u8, w: f64, h: f64) -> Result<Vec<Object>, String> {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let vector = ext == "svg";
    if !vector
        && !matches!(
            ext.as_str(),
            "png" | "jpg" | "jpeg" | "bmp" | "gif" | "tif" | "tiff" | "webp"
        )
    {
        return Err(format!("{}: to nie jest obraz ani SVG", path.display()));
    }
    let opt = ImportOptions {
        layer_by: if vector {
            LayerBy::Single(layer)
        } else {
            LayerBy::Color
        },
        group: false,
        ..ImportOptions::default()
    };
    let imp = bc_io::import_file(path, &opt).map_err(|e| e.to_string())?;
    let applied = bc_io::apply(&mut s.doc, &imp, &opt).map_err(|e| e.to_string())?;
    let _ = crate::text::lay_imported(s, &applied.ids);
    let b = world_bbox(&s.doc, &applied.ids).ok().flatten();
    let mut out = Vec::new();
    for id in &applied.ids {
        out.push(s.doc.remove(*id).map_err(|e| e.to_string())?);
    }
    let b = b
        .filter(|b| b.width() > 0.0 || b.height() > 0.0)
        .ok_or_else(|| format!("{}: plik jest pusty", path.display()))?;
    let k = (w / b.width().max(1e-9)).min(h / b.height().max(1e-9));
    let c = b.center();
    let fit =
        Affine::translate((w / 2.0, h / 2.0)) * Affine::scale(k) * Affine::translate((-c.x, -c.y));
    for o in &mut out {
        o.transform = (fit * o.affine()).as_coeffs();
    }
    Ok(out)
}

fn load_image(s: &mut Session, id: ObjectId, reload: bool) {
    let Some(o) = s.doc.find(id) else { return };
    let layer = o.layer;
    let Some((template, b)) = o.template() else {
        return;
    };
    let Some(image) = b.image.clone() else { return };
    let value = s.doc.data.fill(&template, b.offset, s.now());
    // koniec danych i pusta komórka: brak obrazu
    let path = match &value {
        Ok(Some(v)) if !v.trim().is_empty() => image_path(s, &template, v).map(Some),
        Ok(_) => Ok(None),
        Err(e) => Err(e.clone()),
    };
    let shown = match &path {
        Ok(Some(p)) => p.to_string_lossy().into_owned(),
        _ => String::new(),
    };
    if !reload && path.is_ok() && image.error.is_none() && shown == image.shown {
        let empty = s.doc.find(id).is_none_or(|o| o.children().is_empty());
        if empty == shown.is_empty() {
            return;
        }
    }
    let made = match path {
        Ok(Some(p)) => picture(s, &p, layer, image.w, image.h),
        Ok(None) => Ok(Vec::new()),
        Err(e) => Err(e),
    };
    let (children, error) = match made {
        Ok(c) => (c, None),
        Err(e) => {
            let d = crate::codes::placeholder(image.w, image.h).to_svg();
            let frame = Object::new(s.doc.alloc_id(), layer, Kind::Path { d });
            (vec![frame], Some(e))
        }
    };
    let Some(o) = s.doc.find_mut(id) else { return };
    o.kind = Kind::Group { children };
    if let Some(b) = o.data.as_mut().and_then(|d| d.image.as_mut()) {
        b.shown = shown;
        b.error = error;
    }
}

/// Stan obiektu z danymi.
#[derive(Serialize, JsonSchema)]
pub(crate) struct ObjectState {
    id: ObjectId,
    #[serde(rename = "type")]
    kind: &'static str,
    /// Treść z polami.
    template: String,
    /// Ile rekordów za bieżącym.
    offset: u32,
    skip_empty_lines: bool,
    /// Treść dla bieżącego rekordu; null = koniec danych albo problem.
    value: Option<String>,
    /// Koniec danych: obiekt jest pusty.
    ended: bool,
    /// Dlaczego obiektu nie da się wypalić.
    problem: Option<String>,
}

pub(crate) fn states(s: &Session, only: Option<&HashSet<ObjectId>>) -> Vec<ObjectState> {
    let now = s.now();
    let lib = lock(&s.fonts).library(&s.doc);
    s.doc
        .bound()
        .into_iter()
        .filter(|o| only.is_none_or(|w| w.contains(&o.id)))
        .filter_map(|o| o.template().map(|(t, b)| (o, t, b)))
        .map(|(o, template, b)| {
            let v = s.doc.data.fill(&template, b.offset, now);
            let extra = || match &o.kind {
                Kind::Text { spec, .. } => spec
                    .runs
                    .iter()
                    .find(|r| lib.find(&r.font).is_none())
                    .map(|r| format!("brak fontu {}", r.font)),
                Kind::Code { .. } => match crate::codes::resolved(&s.doc, o.id, now) {
                    Ok(Some(spec)) => bc_codes::layout(&spec).err().map(|e| e.to_string()),
                    _ => None,
                },
                _ => b.image.as_ref().and_then(|i| i.error.clone()),
            };
            let (value, ended, problem) = match v {
                Ok(Some(v)) => (Some(v), false, extra()),
                Ok(None) => (None, true, None),
                Err(e) => (None, false, Some(e)),
            };
            ObjectState {
                id: o.id,
                kind: o.kind.type_name(),
                template,
                offset: b.offset,
                skip_empty_lines: b.skip_empty_lines,
                value,
                ended,
                problem,
            }
        })
        .collect()
}

/// Liczba rekordów, dla których wszystkie użyte pola mają dane; `None` = bez końca.
fn total(doc: &Document, objects: &[&Object]) -> Option<u64> {
    let mut used: Vec<u64> = Vec::new();
    for o in objects {
        let keys = o.template().and_then(|(t, _)| placeholders(&t).ok());
        for k in keys.unwrap_or_default() {
            match doc.data.fields.get(&k) {
                Some(f) => used.extend(f.len()),
                None => used.extend(doc.data.column(&k).ok().map(|c| c.1.rows.len() as u64)),
            }
        }
    }
    if objects.is_empty() {
        used.extend(doc.data.sources.values().map(|t| t.rows.len() as u64));
    }
    used.into_iter().min()
}

/// Ile rekordów zajmuje arkusz.
fn sheet(doc: &Document) -> u64 {
    doc.bound()
        .iter()
        .filter_map(|o| o.data.as_ref())
        .map(|b| u64::from(b.offset) + 1)
        .max()
        .unwrap_or(1)
}

/// Przed wypaleniem albo eksportem: odświeża daty i odmawia, gdy dane są niekompletne.
/// Zwraca przesunięcie po zadaniu; `None` = zadanie bez danych zmiennych.
pub(crate) fn before_job(s: &mut Session, selection_only: bool) -> Result<Option<u64>, CmdError> {
    let mut want = HashSet::new();
    for o in s.doc.objects.iter().filter(|o| o.visible) {
        o.visit(&mut |o| {
            want.insert(o.id);
        });
    }
    if selection_only {
        let mut chosen = HashSet::new();
        for id in &s.selection {
            if let Some(o) = s.doc.find(*id) {
                o.visit(&mut |o| {
                    chosen.insert(o.id);
                });
            }
        }
        want.retain(|id| chosen.contains(id));
    }
    if !s.doc.bound().iter().any(|o| want.contains(&o.id)) {
        return Ok(None);
    }
    let dated = |f: &Field| matches!(f, Field::Date { .. });
    if s.doc.data.fields.values().any(dated) {
        let before = s.doc.clone();
        refresh(s, false);
        if before != s.doc {
            s.touch();
        }
    }
    let st = states(s, Some(&want));
    if let Some((id, p)) = st
        .iter()
        .find_map(|o| o.problem.as_ref().map(|p| (o.id, p)))
    {
        return Err(CmdError::new(
            "invalid_state",
            format!("obiekt {id} z danymi zmiennymi: {p}"),
        ));
    }
    if st.iter().all(|o| o.ended) {
        return Err(CmdError::new(
            "invalid_state",
            format!(
                "dane się skończyły: bieżący rekord to {} — ustaw inny (data.record)",
                s.doc.data.record
            ),
        ));
    }
    let d = &s.doc.data;
    Ok(Some(d.advance.map_or_else(|| sheet(&s.doc), u64::from)))
}

// ---------- data.info ----------

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct NoParams {}

#[derive(Serialize, JsonSchema)]
struct FieldInfo {
    name: String,
    field: Field,
    /// Wartość dla bieżącego rekordu; null = za końcem numeracji.
    value: Option<String>,
}

#[derive(Serialize, JsonSchema)]
struct ColumnInfo {
    name: String,
    /// Wartość dla bieżącego rekordu; null = za końcem tabeli.
    value: Option<String>,
}

#[derive(Serialize, JsonSchema)]
struct SourceInfo {
    name: String,
    path: String,
    sheet: Option<String>,
    header: bool,
    rows: usize,
    columns: Vec<ColumnInfo>,
}

#[derive(Serialize, JsonSchema)]
struct DataInfo {
    /// Bieżący rekord, od 1.
    record: u64,
    /// Liczba rekordów z pełnymi danymi; null = bez końca.
    total: Option<u64>,
    /// Po zakończonym zadaniu przejdź do następnych rekordów.
    auto_advance: bool,
    /// O ile rekordów; null = tyle, ile jest na arkuszu (records_per_job).
    advance: Option<u32>,
    records_per_job: u64,
    fields: Vec<FieldInfo>,
    sources: Vec<SourceInfo>,
    objects: Vec<ObjectState>,
}

fn info(s: &Session) -> Result<Value, CmdError> {
    let d = &s.doc.data;
    let now = s.now();
    let row = usize::try_from(d.record - 1).unwrap_or(usize::MAX);
    ok(DataInfo {
        record: d.record,
        total: total(&s.doc, &s.doc.bound()),
        auto_advance: d.auto_advance,
        advance: d.advance,
        records_per_job: sheet(&s.doc),
        fields: d
            .fields
            .iter()
            .map(|(n, f)| FieldInfo {
                name: n.clone(),
                field: f.clone(),
                value: f.value(d.record - 1, now).ok().flatten(),
            })
            .collect(),
        sources: d
            .sources
            .iter()
            .map(|(n, t)| SourceInfo {
                name: n.clone(),
                path: t.path.clone(),
                sheet: t.sheet.clone(),
                header: t.header,
                rows: t.rows.len(),
                columns: t
                    .columns
                    .iter()
                    .enumerate()
                    .map(|(i, c)| ColumnInfo {
                        name: c.clone(),
                        value: t.rows.get(row).map(|r| r[i].clone()),
                    })
                    .collect(),
            })
            .collect(),
        objects: states(s, None),
    })
}

fn data_info(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let NoParams {} = parse(p)?;
    info(s)
}

// ---------- pola ----------

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct FieldSetParams {
    /// Nazwa używana w nawiasach: {nazwa}.
    name: String,
    /// Numer seryjny albo data.
    field: Field,
}

fn field_set(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: FieldSetParams = parse(p)?;
    let name = p.name.trim().to_string();
    check_name(&name)
        .and_then(|()| p.field.validate())
        .map_err(invalid)?;
    s.doc.data.fields.insert(name, p.field);
    refresh(s, false);
    info(s)
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct NameParams {
    name: String,
}

fn no_name(what: &str, name: &str) -> CmdError {
    CmdError::new("not_found", format!("nie ma {what} „{name}” (data.info)"))
}

fn field_remove(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: NameParams = parse(p)?;
    if s.doc.data.fields.remove(&p.name).is_none() {
        return Err(no_name("pola", &p.name));
    }
    refresh(s, false);
    info(s)
}

// ---------- źródła ----------

fn yes() -> bool {
    true
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SourceAddParams {
    /// Plik CSV albo XLSX.
    path: String,
    /// Nazwa źródła; brak = nazwa pliku. Istniejące źródło o tej nazwie jest zastępowane.
    #[serde(default)]
    name: Option<String>,
    /// Arkusz pliku XLSX; brak = pierwszy.
    #[serde(default)]
    sheet: Option<String>,
    /// Pierwszy wiersz to nazwy kolumn.
    #[serde(default = "yes")]
    header: bool,
    /// Separator CSV; brak = rozpoznany.
    #[serde(default)]
    delimiter: Option<char>,
}

#[derive(Serialize, JsonSchema)]
struct SourceResult {
    name: String,
    columns: Vec<String>,
    rows: usize,
    /// Wczytany arkusz i wszystkie arkusze pliku XLSX.
    sheet: Option<String>,
    sheets: Vec<String>,
}

fn load(t: &Table) -> Result<TableData, CmdError> {
    read_file(
        Path::new(&t.path),
        &TableOptions {
            header: t.header,
            delimiter: t.delimiter,
            sheet: t.sheet.as_deref(),
        },
    )
    .map_err(|e| CmdError::new("failed", e.to_string()))
}

fn source_add(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: SourceAddParams = parse(p)?;
    let name = match &p.name {
        Some(n) => n.trim().to_string(),
        None => {
            let stem = Path::new(&p.path)
                .file_stem()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            // nazwa z pliku może mieć znaki niedozwolone w polach
            let n: String = stem
                .chars()
                .map(|c| if matches!(c, '.' | '{' | '}') { '_' } else { c })
                .take(60)
                .collect();
            n.trim().to_string()
        }
    };
    check_name(&name).map_err(invalid)?;
    let mut t = Table {
        path: p.path,
        sheet: p.sheet,
        header: p.header,
        delimiter: p.delimiter,
        columns: Vec::new(),
        rows: Arc::default(),
    };
    let d = load(&t)?;
    let out = SourceResult {
        name: name.clone(),
        columns: d.columns.clone(),
        rows: d.rows.len(),
        sheet: d.sheet.clone(),
        sheets: d.sheets,
    };
    (t.columns, t.rows, t.sheet) = (d.columns, Arc::new(d.rows), d.sheet);
    s.doc.data.sources.insert(name, t);
    refresh(s, false);
    ok(out)
}

fn source_remove(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: NameParams = parse(p)?;
    if s.doc.data.sources.remove(&p.name).is_none() {
        return Err(no_name("źródła", &p.name));
    }
    refresh(s, false);
    info(s)
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ReloadParams {
    /// Źródło; brak = wszystkie.
    #[serde(default)]
    name: Option<String>,
}

fn source_reload(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: ReloadParams = parse(p)?;
    let names: Vec<String> = match p.name {
        Some(n) if !s.doc.data.sources.contains_key(&n) => return Err(no_name("źródła", &n)),
        Some(n) => vec![n],
        None => s.doc.data.sources.keys().cloned().collect(),
    };
    for n in names {
        let t = s.doc.data.sources.get_mut(&n).expect("sprawdzone");
        let d = load(t)?;
        (t.columns, t.rows) = (d.columns, Arc::new(d.rows));
    }
    refresh(s, true);
    info(s)
}

fn hundred() -> usize {
    100
}

fn first() -> usize {
    1
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct RowsParams {
    name: String,
    /// Pierwszy wiersz, od 1.
    #[serde(default = "first")]
    from: usize,
    /// Najwyżej 1000.
    #[serde(default = "hundred")]
    count: usize,
}

#[derive(Serialize, JsonSchema)]
struct RowsResult {
    columns: Vec<String>,
    rows: Vec<Vec<String>>,
    total: usize,
}

fn data_rows(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: RowsParams = parse(p)?;
    let Some(t) = s.doc.data.sources.get(&p.name) else {
        return Err(no_name("źródła", &p.name));
    };
    ok(RowsResult {
        columns: t.columns.clone(),
        rows: t
            .rows
            .iter()
            .skip(p.from.max(1) - 1)
            .take(p.count.min(1000))
            .cloned()
            .collect(),
        total: t.rows.len(),
    })
}

// ---------- rekord ----------

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct RecordParams {
    /// Numer rekordu, od 1.
    #[serde(default)]
    record: Option<u64>,
    /// Przesunięcie: 1 = następny, -1 = poprzedni.
    #[serde(default)]
    step: Option<i64>,
}

fn data_record(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: RecordParams = parse(p)?;
    let n = match (p.record, p.step) {
        (Some(n), None) => Some(n),
        (None, Some(k)) => s.doc.data.record.checked_add_signed(k),
        _ => return Err(invalid("podaj record albo step")),
    };
    s.doc.data.record = n
        .filter(|n| (1..=MAX_RECORD).contains(n))
        .ok_or_else(|| invalid(format!("numer rekordu: od 1 do {MAX_RECORD}")))?;
    refresh(s, false);
    info(s)
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SettingsParams {
    /// Po zakończonym zadaniu przejdź do następnych rekordów.
    #[serde(default)]
    auto_advance: Option<bool>,
    /// O ile rekordów; null = tyle, ile jest na arkuszu.
    #[serde(default, deserialize_with = "some")]
    advance: Option<Option<u32>>,
}

fn data_settings(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: SettingsParams = parse(p)?;
    let d = &mut s.doc.data;
    d.auto_advance = p.auto_advance.unwrap_or(d.auto_advance);
    d.advance = p.advance.unwrap_or(d.advance);
    d.validate().map_err(invalid)?;
    info(s)
}

// ---------- powiązanie obiektów ----------

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct BindParams {
    /// Teksty, kody i zmienne obrazy; brak = zaznaczenie.
    #[serde(default)]
    ids: Option<Vec<ObjectId>>,
    /// Czy pola {nazwa} mają być zastępowane danymi.
    #[serde(default)]
    variable: Option<bool>,
    /// Ile rekordów za bieżącym.
    #[serde(default)]
    offset: Option<u32>,
    /// Usuń wiersze tekstu, które po wstawieniu danych są puste.
    #[serde(default)]
    skip_empty_lines: Option<bool>,
}

fn data_bind(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: BindParams = parse(p)?;
    let ids = s.targets(&p.ids)?;
    check_unlocked(&s.doc, &ids, false)?;
    let now = s.now();
    let lib = lock(&s.fonts).library(&s.doc);
    for id in ids {
        let o = s.doc.find_mut(id).expect("sprawdzony");
        let image = o.data.as_ref().is_some_and(|b| b.image.is_some());
        if !image && !matches!(o.kind, Kind::Text { .. } | Kind::Code { .. }) {
            return Err(invalid(format!(
                "obiekt {id} ({}) nie jest tekstem, kodem ani zmiennym obrazem",
                o.kind.type_name()
            )));
        }
        if image && p.variable == Some(false) {
            // zawartość zostaje jako zwykła grupa
            o.data = None;
            continue;
        }
        crate::codes::set_variable(&mut s.doc, id, p.variable);
        let o = s.doc.find_mut(id).expect("sprawdzony");
        match &mut o.data {
            Some(b) => {
                b.offset = p.offset.unwrap_or(b.offset);
                b.skip_empty_lines = p.skip_empty_lines.unwrap_or(b.skip_empty_lines);
            }
            None if p.offset.is_some() || p.skip_empty_lines.is_some() => {
                return Err(invalid(format!(
                    "obiekt {id} nie korzysta z danych — podaj variable=true"
                )));
            }
            None => {}
        }
        match o.kind {
            Kind::Text { .. } => drop(crate::text::relayout(&mut s.doc, &lib, now, id)?),
            Kind::Code { .. } => drop(crate::codes::relay(&mut s.doc, id, now)?),
            _ => load_image(s, id, false),
        }
        ensure_in_range(&s.doc, &[id])?;
    }
    info(s)
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ImageParams {
    /// Zmienny obraz do zmiany; brak = nowy.
    #[serde(default)]
    id: Option<ObjectId>,
    /// Ścieżka pliku obrazu albo SVG z polami, np. {Logo} albo loga/{Firma}.svg.
    /// Względna liczy się od folderu pliku danych.
    #[serde(default)]
    template: Option<String>,
    /// Lewy dolny róg ramki nowego obrazu, mm.
    #[serde(default)]
    x: f64,
    #[serde(default)]
    y: f64,
    /// Ramka, w którą wpisuje się obraz, mm (nowy: 40 × 40).
    #[serde(default)]
    w: Option<f64>,
    #[serde(default)]
    h: Option<f64>,
    /// Warstwa zawartości SVG; obraz rastrowy trafia na warstwę w trybie Image.
    #[serde(default)]
    layer: Option<u8>,
}

#[derive(Serialize, JsonSchema)]
struct ImageResult {
    id: ObjectId,
    /// Pokazany plik; pusty = brak danych.
    file: String,
    problem: Option<String>,
}

fn data_image(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: ImageParams = parse(p)?;
    let size = |v: Option<f64>, old: f64, n: &str| v.map_or(Ok(old), |v| positive(n, v));
    let id = match p.id {
        Some(id) => {
            let o = s.doc.find(id).ok_or_else(|| {
                CmdError::new("not_found", format!("nie znaleziono obiektu {id}"))
            })?;
            if o.data.as_ref().is_none_or(|b| b.image.is_none()) {
                return Err(invalid(format!("obiekt {id} nie jest zmiennym obrazem")));
            }
            check_unlocked(&s.doc, &[id], false)?;
            if let Some(l) = p.layer {
                s.doc.layer(l).map_err(|e| invalid(e.to_string()))?;
                s.doc.find_mut(id).expect("sprawdzony").layer = l;
            }
            id
        }
        None => {
            let template = p.template.clone().unwrap_or_default();
            if template.trim().is_empty() {
                return Err(invalid("template: podaj ścieżkę z polem, np. {Logo}"));
            }
            let at = (finite("x", p.x)?, finite("y", p.y)?);
            let layer = match p.layer {
                Some(l) => l,
                None => crate::images::shape_layer(&s.doc),
            };
            let kind = Kind::Group {
                children: Vec::new(),
            };
            let id = created(s, layer, kind)?["id"].as_u64().expect("id obiektu");
            let o = s.doc.find_mut(id).expect("utworzony");
            o.transform = Affine::translate(at).as_coeffs();
            o.data = Some(Box::new(Binding {
                image: Some(ImageBinding {
                    template,
                    w: 40.0,
                    h: 40.0,
                    shown: String::new(),
                    error: None,
                }),
                ..Binding::default()
            }));
            id
        }
    };
    let b = s
        .doc
        .find_mut(id)
        .and_then(|o| o.data.as_mut())
        .and_then(|b| b.image.as_mut())
        .expect("zmienny obraz");
    b.w = size(p.w, b.w, "w")?;
    b.h = size(p.h, b.h, "h")?;
    if let Some(t) = p.template.filter(|t| !t.trim().is_empty()) {
        b.template = t.trim().to_string();
    }
    load_image(s, id, true);
    ensure_in_range(&s.doc, &[id])?;
    let b = s.doc.find(id).and_then(|o| o.data.as_ref()?.image.clone());
    let b = b.expect("zmienny obraz");
    ok(ImageResult {
        id,
        file: b.shown,
        problem: b.error,
    })
}

// ---------- scalanie ----------

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct MergeParams {
    /// Wzór: obiekty jednego egzemplarza; brak = zaznaczenie.
    #[serde(default)]
    ids: Option<Vec<ObjectId>>,
    /// Liczba egzemplarzy razem ze wzorem; brak = ile się zmieści w obszarze roboczym i na ile starczy danych.
    #[serde(default)]
    count: Option<u64>,
    /// Egzemplarze w rzędzie; brak = ile się zmieści.
    #[serde(default)]
    columns: Option<u64>,
    /// Odstęp między początkami egzemplarzy w poziomie, mm; brak = szerokość wzoru + 5.
    #[serde(default)]
    dx: Option<f64>,
    /// Odstęp w pionie, mm (dodatni = w górę); brak = wysokość wzoru + 5.
    #[serde(default)]
    dy: Option<f64>,
}

/// Ile kolejnych rekordów mierzy się przed scaleniem.
const PROBED: u64 = 200;

struct Grid {
    count: u64,
    columns: u64,
    dx: f64,
    dy: f64,
}

/// Obrys wzoru wspólny dla podanych rekordów (liczonych od bieżącego).
fn extent(
    s: &Session,
    ids: &[ObjectId],
    inside: &[ObjectId],
    records: impl IntoIterator<Item = u64>,
    start: Option<bc_geom::Rect>,
) -> Result<bc_geom::Rect, CmdError> {
    let now = s.now();
    let lib = lock(&s.fonts).library(&s.doc);
    let mut doc = s.doc.clone();
    let mut all = start;
    for r in records {
        doc.data.record = s.doc.data.record + r;
        for id in inside {
            match doc.find(*id).map(|o| &o.kind) {
                Some(Kind::Text { .. }) => drop(crate::text::relayout(&mut doc, &lib, now, *id)),
                Some(Kind::Code { .. }) => drop(crate::codes::relay(&mut doc, *id, now)),
                // zmienny obraz nie wychodzi poza swoją ramkę
                _ => {}
            }
        }
        if let Some(b) = world_bbox(&doc, ids)? {
            all = Some(all.map_or(b, |a| a.union(b)));
        }
    }
    all.filter(|b| b.width() > 0.0 && b.height() > 0.0)
        .ok_or_else(|| invalid("wzór jest pusty dla bieżącego rekordu"))
}

fn grid(
    p: &MergeParams,
    doc: &Document,
    b: bc_geom::Rect,
    left: Option<u64>,
) -> Result<Grid, CmdError> {
    let step = |v: Option<f64>, n: &str, d: f64| match v {
        Some(0.0) => Err(invalid(format!("{n} musi być różne od 0"))),
        Some(v) => finite(n, v),
        None => Ok(d),
    };
    let dx = step(p.dx, "dx", b.width() + GAP)?;
    let dy = step(p.dy, "dy", b.height() + GAP)?;
    // ile kroków zmieści się w stronę, w którą rosną egzemplarze
    let fit = |d: f64, lo: f64, hi: f64, size: f64| -> u64 {
        let room = if d > 0.0 { size - hi } else { lo };
        ((room / d.abs() + 1e-9).floor().max(0.0) as u64 + 1).min(MAX_MERGE)
    };
    let ws = &doc.workspace;
    let columns = p
        .columns
        .unwrap_or_else(|| fit(dx, b.x0, b.x1, ws.width))
        .max(1);
    let count = p.count.unwrap_or_else(|| {
        let n = columns.saturating_mul(fit(dy, b.y0, b.y1, ws.height));
        n.min(left.unwrap_or(n)).max(1)
    });
    Ok(Grid {
        count,
        columns,
        dx,
        dy,
    })
}

fn data_merge(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: MergeParams = parse(p)?;
    let ids = crate::builtin::top_most(&s.doc, s.targets(&p.ids)?);
    check_unlocked(&s.doc, &ids, false)?;
    let mut offsets: Vec<u32> = Vec::new();
    // koniec danych liczy się tylko dla pól wzoru
    let mut inside: Vec<ObjectId> = Vec::new();
    for id in &ids {
        s.doc.find(*id).expect("sprawdzony").visit(&mut |o| {
            if let Some((_, b)) = o.template() {
                offsets.push(b.offset);
                inside.push(o.id);
            }
        });
    }
    // wzór może sam zajmować kilka rekordów
    let Some(stride) = offsets.iter().max().map(|m| m + 1) else {
        return Err(invalid(
            "wzór nie ma tekstu, kodu ani obrazu z danymi zmiennymi (data.bind)",
        ));
    };
    let pattern: Vec<&Object> = inside.iter().filter_map(|id| s.doc.find(*id)).collect();
    let left = total(&s.doc, &pattern).map(|t| {
        (t + 1)
            .saturating_sub(s.doc.data.record)
            .div_ceil(u64::from(stride))
    });
    // rozstaw musi pomieścić także dłuższe nazwy i numery z dalszych rekordów
    let most = left.or(p.count).unwrap_or(MAX_MERGE).clamp(1, MAX_MERGE);
    let probe = (0..most.min(PROBED)).map(|i| i * u64::from(stride));
    let mut b = extent(s, &ids, &inside, probe, None)?;
    let mut n = grid(&p, &s.doc, b, left)?;
    if n.count > PROBED {
        b = extent(
            s,
            &ids,
            &inside,
            [(n.count - 1) * u64::from(stride)],
            Some(b),
        )?;
        n = grid(&p, &s.doc, b, left)?;
    }
    let Grid {
        count,
        columns,
        dx,
        dy,
    } = n;
    if !(1..=MAX_MERGE).contains(&count) {
        return Err(invalid(format!("count: od 1 do {MAX_MERGE}")));
    }
    let transforms: Vec<Affine> = (1..count)
        .map(|i| Affine::translate(((i % columns) as f64 * dx, (i / columns) as f64 * dy)))
        .collect();
    let new = if transforms.is_empty() {
        Vec::new()
    } else {
        crate::edit::copies(s, &ids, &transforms)?
    };
    for (i, id) in new.iter().enumerate() {
        let k = (i / ids.len()) as u32 + 1;
        shift(s.doc.find_mut(*id).expect("kopia"), k * stride);
    }
    refresh(s, false);
    let all: Vec<ObjectId> = ids.into_iter().chain(new).collect();
    ensure_in_range(&s.doc, &all)?;
    s.selection = all.clone();
    ok(IdsResult { ids: all })
}

fn shift(o: &mut Object, by: u32) {
    if let Some(b) = &mut o.data {
        b.offset += by;
    }
    for c in o.children_mut().into_iter().flatten() {
        shift(c, by);
    }
}

pub(crate) fn register_all(r: &mut Registry) {
    use SafetyTier::*;
    add::<NoParams, DataInfo>(r, "data.info", "Dane zmienne", "Bieżący rekord, pola, tabele z wartościami i obiekty, które ich używają, razem z problemami.", Read, false, &["REQ-02-015", "REQ-05-031"], data_info);
    add::<FieldSetParams, DataInfo>(r, "data.field_set", "Ustaw pole", "Dodaje albo zmienia pole: numer seryjny (start, krok, koniec, liczba cyfr, podstawa) albo datę i godzinę. W tekście i kodzie pole zapisuje się w nawiasach: {nazwa}.", Design, true, &["REQ-05-026", "REQ-05-027"], field_set);
    add::<NameParams, DataInfo>(
        r,
        "data.field_remove",
        "Usuń pole",
        "Usuwa pole danych zmiennych. Obiekty, które go używają, zostają i zgłaszają problem.",
        Design,
        true,
        &["REQ-05-026"],
        field_remove,
    );
    add::<SourceAddParams, SourceResult>(r, "data.source_add", "Dodaj plik danych", "Wczytuje tabelę CSV albo XLSX do projektu; kolumny są polami {kolumna} albo {źródło.kolumna}. Projekt może mieć wiele tabel.", Design, true, &["REQ-05-028", "REQ-05-029", "REQ-05-034"], source_add);
    add::<NameParams, DataInfo>(
        r,
        "data.source_remove",
        "Usuń plik danych",
        "Usuwa tabelę z projektu; plik na dysku zostaje.",
        Design,
        true,
        &["REQ-05-034"],
        source_remove,
    );
    add::<ReloadParams, DataInfo>(
        r,
        "data.source_reload",
        "Wczytaj dane ponownie",
        "Czyta ponownie pliki tabel i zmiennych obrazów.",
        Design,
        true,
        &["REQ-05-028", "REQ-05-029"],
        source_reload,
    );
    add::<RowsParams, RowsResult>(
        r,
        "data.rows",
        "Wiersze tabeli",
        "Wiersze wczytanej tabeli.",
        Read,
        false,
        &["REQ-05-031"],
        data_rows,
    );
    add::<RecordParams, DataInfo>(
        r,
        "data.record",
        "Przejdź do rekordu",
        "Ustawia bieżący rekord; projekt pokazuje jego dane.",
        Design,
        true,
        &["REQ-05-031"],
        data_record,
    );
    add::<SettingsParams, DataInfo>(r, "data.settings", "Przyrost po zadaniu", "Czy i o ile rekordów przejść dalej, gdy zadanie na urządzeniu się skończy. Zatrzymane zadanie nie zmienia rekordu.", Design, true, &["REQ-05-032"], data_settings);
    add::<BindParams, DataInfo>(r, "data.bind", "Powiąż z danymi", "Włącza pola {nazwa} w tekstach i kodach, ustawia przesunięcie rekordu i pomijanie pustych wierszy.", Design, true, &["REQ-02-015", "REQ-05-033", "REQ-05-036"], data_bind);
    add::<ImageParams, ImageResult>(r, "data.image", "Zmienny obraz", "Ramka, w której dla każdego rekordu pojawia się inny obraz albo SVG; ścieżka pliku pochodzi z danych.", Design, true, &["REQ-05-035"], data_image);
    add::<MergeParams, IdsResult>(
        r,
        "data.merge",
        "Scal rekordy",
        "Powiela wzór na arkuszu; każdy egzemplarz dostaje następny rekord.",
        Design,
        true,
        &["REQ-05-030"],
        data_merge,
    );
}
