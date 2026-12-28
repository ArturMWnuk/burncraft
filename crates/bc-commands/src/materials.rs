//! Polecenia biblioteki materiałów (REQ-07-083…091, ADR 0016 §1–3).

use std::path::Path;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use bc_doc::ObjectId;
use bc_materials::library::{tree, ConflictInfo, TreeMaterial};
use bc_materials::{Conflict, Entry, Library, Settings, Source, Store};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::edit::invalid;
use crate::workbench::add;
use crate::{ok, parse, CmdError, Registry, SafetyTier, Workbench};

const MAX_FILE: u64 = 256 * 1024 * 1024;
const MAX_PHOTOS: usize = 20;

fn failed(m: String) -> CmdError {
    CmdError::new("failed", m)
}

fn store(w: &Workbench) -> Result<Store, CmdError> {
    w.prefs.as_ref().map(|p| Store::new(&p.dir)).ok_or_else(|| {
        CmdError::new(
            "invalid_state",
            "biblioteka materiałów wymaga katalogu preferencji",
        )
    })
}

fn missing(id: &str) -> CmdError {
    CmdError::new("not_found", format!("brak wpisu {id} w bibliotece"))
}

fn find(lib: &Library, id: &str) -> Result<Entry, CmdError> {
    lib.find(id).cloned().ok_or_else(|| missing(id))
}

/// Czyta bibliotekę, zmienia wpis `id` i zapisuje.
fn change(
    st: &Store,
    id: &str,
    f: impl FnOnce(&mut Entry) -> Result<(), CmdError>,
) -> Result<Entry, CmdError> {
    let before = st.load().map_err(failed)?;
    let mut e = find(&before, id)?;
    f(&mut e)?;
    e.modified_ms = bc_materials::now_ms();
    let mut lib = before.clone();
    lib.put(e.clone());
    st.save(&lib, &before).map_err(failed)?;
    Ok(e)
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ListParams {
    /// Słowa, które wpis musi zawierać (materiał, operacja, urządzenie, notatka); liczba, np. 3 mm, to grubość. Wielkość liter i polskie znaki bez znaczenia.
    #[serde(default)]
    query: Option<String>,
    /// Tylko ten materiał.
    #[serde(default)]
    material: Option<String>,
    /// Tylko ta grubość, mm.
    #[serde(default)]
    thickness: Option<f64>,
    /// Wpisy tego urządzenia i wpisy bez przypisanego urządzenia.
    #[serde(default)]
    device: Option<String>,
    #[serde(default)]
    source: Option<Source>,
}

#[derive(Serialize, JsonSchema)]
struct ListResult {
    entries: Vec<Entry>,
    /// materiał → grubość → operacja
    tree: Vec<TreeMaterial>,
    /// Liczba wszystkich wpisów w bibliotece.
    total: usize,
    /// Wybrane urządzenie sesji.
    active_device: Option<String>,
}

fn list(w: &mut Workbench, p: Value) -> Result<Value, CmdError> {
    let p: ListParams = parse(p)?;
    let lib = store(w)?.load().map_err(failed)?;
    let total = lib.entries.len();
    let same = |a: &str, b: &str| a.trim().to_lowercase() == b.trim().to_lowercase();
    let entries: Vec<Entry> = lib
        .entries
        .into_iter()
        .filter(|e| p.query.as_deref().is_none_or(|q| e.matches(q)))
        .filter(|e| p.material.as_deref().is_none_or(|m| same(m, &e.material)))
        .filter(|e| {
            p.thickness
                .is_none_or(|t| e.thickness.is_some_and(|x| (x - t).abs() < 1e-6))
        })
        .filter(|e| {
            p.device
                .as_deref()
                .is_none_or(|d| e.device.as_deref().is_none_or(|x| same(x, d)))
        })
        .filter(|e| p.source.is_none_or(|s| e.source == Some(s)))
        .collect();
    ok(ListResult {
        tree: tree(&entries),
        entries,
        total,
        active_device: w.active().device.clone(),
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct IdParam {
    /// Id wpisu (material.list).
    id: String,
}

#[derive(Serialize, JsonSchema)]
struct EntryResult {
    entry: Entry,
}

fn get(w: &mut Workbench, p: Value) -> Result<Value, CmdError> {
    let p: IdParam = parse(p)?;
    let lib = store(w)?.load().map_err(failed)?;
    ok(EntryResult {
        entry: find(&lib, &p.id)?,
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SaveParams {
    /// Wpis: material, thickness (mm), operation, device, source, lens_focal, note, settings {mode, speed, power_max, power_min, passes, air_assist, params}. Z polem id zmienia podane pola istniejącego wpisu, bez id tworzy nowy.
    entry: Value,
}

#[derive(Serialize, JsonSchema)]
struct SaveResult {
    entry: Entry,
    /// true = nowy wpis
    created: bool,
}

fn save(w: &mut Workbench, p: Value) -> Result<Value, CmdError> {
    let p: SaveParams = parse(p)?;
    if !p.entry.is_object() {
        return Err(invalid("entry: obiekt"));
    }
    let st = store(w)?;
    let id = p
        .entry
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let decode = |v: Value| -> Result<Entry, CmdError> {
        serde_json::from_value(v).map_err(|e| invalid(format!("entry: {e}")))
    };
    let check = |mut e: Entry| -> Result<Entry, CmdError> {
        e.settings.strip();
        e.normalize().map_err(invalid)?;
        Ok(e)
    };
    if let Some(id) = id {
        let entry = change(&st, &id, |e| {
            let photos = e.photos.clone();
            let mut v = serde_json::to_value(&*e).map_err(|x| failed(x.to_string()))?;
            crate::plan::merge(&mut v, &p.entry);
            *e = check(decode(v)?)?;
            // zdjęcia zmieniają tylko material.photo_add i photo_remove
            e.photos = photos;
            Ok(())
        })?;
        return ok(SaveResult {
            entry,
            created: false,
        });
    }
    let mut e = check(decode(p.entry)?)?;
    e.photos.clear();
    ok(SaveResult {
        entry: insert(&st, e)?,
        created: true,
    })
}

fn insert(st: &Store, mut e: Entry) -> Result<Entry, CmdError> {
    let before = st.load().map_err(failed)?;
    e.id = bc_materials::new_id();
    e.modified_ms = bc_materials::now_ms();
    let mut lib = before.clone();
    lib.put(e.clone());
    st.save(&lib, &before).map_err(failed)?;
    Ok(e)
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct FromLayerParams {
    /// Indeks warstwy, z której wziąć ustawienia.
    layer: u8,
    /// Pole testu albo inny obiekt z własnymi ustawieniami cięcia — mają pierwszeństwo przed warstwą.
    #[serde(default)]
    object: Option<ObjectId>,
    material: String,
    /// mm
    #[serde(default)]
    thickness: Option<f64>,
    operation: String,
    #[serde(default)]
    device: Option<String>,
    #[serde(default)]
    source: Option<Source>,
    /// mm
    #[serde(default)]
    lens_focal: Option<f64>,
    #[serde(default)]
    note: String,
}

fn from_layer(w: &mut Workbench, p: Value) -> Result<Value, CmdError> {
    let p: FromLayerParams = parse(p)?;
    let st = store(w)?;
    let doc = &w.active().doc;
    let l = doc.layer(p.layer).map_err(|e| invalid(e.to_string()))?;
    let cut = p
        .object
        .map(|id| crate::mattest::effective_cut(doc, id))
        .transpose()?;
    let mut e = Entry {
        id: String::new(),
        material: p.material,
        thickness: p.thickness,
        operation: p.operation,
        device: p.device,
        source: p.source,
        lens_focal: p.lens_focal,
        note: p.note,
        photos: Vec::new(),
        settings: Settings::from_layer(l, cut.as_ref()),
        modified_ms: 0,
    };
    e.normalize().map_err(invalid)?;
    ok(SaveResult {
        entry: insert(&st, e)?,
        created: true,
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct DeleteParams {
    ids: Vec<String>,
}

#[derive(Serialize, JsonSchema)]
struct DeleteResult {
    deleted: usize,
}

fn delete(w: &mut Workbench, p: Value) -> Result<Value, CmdError> {
    let p: DeleteParams = parse(p)?;
    let st = store(w)?;
    let before = st.load().map_err(failed)?;
    if let Some(id) = p.ids.iter().find(|id| before.find(id).is_none()) {
        return Err(missing(id));
    }
    let mut lib = before.clone();
    lib.entries.retain(|e| !p.ids.contains(&e.id));
    let deleted = before.entries.len() - lib.entries.len();
    st.save(&lib, &before).map_err(failed)?;
    ok(DeleteResult { deleted })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ApplyParams {
    /// Indeks warstwy (0–29).
    layer: u8,
    /// Id wpisu (material.list).
    entry_id: String,
}

#[derive(Serialize, JsonSchema)]
struct ApplyResult {
    layer: bc_doc::Layer,
}

fn apply(w: &mut Workbench, p: Value) -> Result<Value, CmdError> {
    let p: ApplyParams = parse(p)?;
    let e = find(&store(w)?.load().map_err(failed)?, &p.entry_id)?;
    let l = w
        .active_mut()
        .doc
        .layer_mut(p.layer)
        .map_err(|e| invalid(e.to_string()))?;
    if l.role != bc_doc::LayerRole::Cut {
        return Err(invalid("warstwa pomocnicza nie ma ustawień cięcia"));
    }
    e.settings.apply(l);
    ok(ApplyResult { layer: l.clone() })
}

// ---------- zdjęcia ----------

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PhotoAddParams {
    id: String,
    /// Plik PNG albo JPEG (do 8 MB).
    #[serde(default)]
    path: Option<String>,
    /// Zamiast pliku: treść w base64.
    #[serde(default)]
    data: Option<String>,
}

fn read_limited(path: &str, max: u64) -> Result<Vec<u8>, CmdError> {
    let err = |e: std::io::Error| failed(format!("{path}: {e}"));
    let m = std::fs::metadata(path).map_err(err)?;
    if !m.is_file() || m.len() > max {
        return Err(invalid(format!(
            "{path}: to nie jest plik albo jest większy niż {} MB",
            max / 1024 / 1024
        )));
    }
    std::fs::read(path).map_err(err)
}

fn photo_add(w: &mut Workbench, p: Value) -> Result<Value, CmdError> {
    let p: PhotoAddParams = parse(p)?;
    let st = store(w)?;
    find(&st.load().map_err(failed)?, &p.id)?;
    let data = match (&p.path, &p.data) {
        (Some(f), None) => read_limited(f, bc_materials::MAX_PHOTO as u64)?,
        (None, Some(d)) => STANDARD
            .decode(d.trim())
            .map_err(|e| invalid(format!("data: {e}")))?,
        _ => return Err(invalid("podaj path albo data")),
    };
    let entry = change(&st, &p.id, |e| {
        if e.photos.len() >= MAX_PHOTOS {
            return Err(invalid(format!("najwyżej {MAX_PHOTOS} zdjęć na wpis")));
        }
        let name = st.add_photo(&data).map_err(invalid)?;
        if !e.photos.contains(&name) {
            e.photos.push(name);
        }
        Ok(())
    })?;
    ok(EntryResult { entry })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PhotoRemoveParams {
    id: String,
    /// Nazwa zdjęcia z pola photos.
    name: String,
}

fn photo_remove(w: &mut Workbench, p: Value) -> Result<Value, CmdError> {
    let p: PhotoRemoveParams = parse(p)?;
    let entry = change(&store(w)?, &p.id, |e| {
        let i =
            e.photos.iter().position(|n| *n == p.name).ok_or_else(|| {
                CmdError::new("not_found", format!("wpis nie ma zdjęcia {}", p.name))
            })?;
        e.photos.remove(i);
        Ok(())
    })?;
    ok(EntryResult { entry })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PhotoParams {
    /// Nazwa zdjęcia z pola photos.
    name: String,
}

#[derive(Serialize, JsonSchema)]
struct PhotoResult {
    name: String,
    mime: &'static str,
    /// base64
    data: String,
}

fn photo(w: &mut Workbench, p: Value) -> Result<Value, CmdError> {
    let p: PhotoParams = parse(p)?;
    if !bc_materials::library::valid_photo_name(&p.name) {
        return Err(invalid(format!("zła nazwa zdjęcia {}", p.name)));
    }
    let b = store(w)?
        .photo(&p.name)
        .map_err(|e| CmdError::new("not_found", e))?;
    ok(PhotoResult {
        mime: bc_doc::note_image_mime(&b).unwrap_or("application/octet-stream"),
        data: STANDARD.encode(&b),
        name: p.name,
    })
}

// ---------- pliki ----------

#[derive(Clone, Copy)]
enum Format {
    Json,
    Csv,
}

fn format_of(path: &str) -> Result<Format, CmdError> {
    match Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_lowercase)
        .as_deref()
    {
        Some("json") => Ok(Format::Json),
        Some("csv") => Ok(Format::Csv),
        _ => Err(invalid("path: plik .json albo .csv")),
    }
}

#[derive(Deserialize, JsonSchema, Default, Clone, Copy)]
enum Separator {
    /// Przecinek; liczby z kropką.
    #[default]
    #[serde(rename = ",")]
    Comma,
    /// Średnik; liczby z przecinkiem (polski arkusz kalkulacyjny).
    #[serde(rename = ";")]
    Semicolon,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ExportParams {
    /// Plik .json (wszystko razem ze zdjęciami) albo .csv (bez zdjęć).
    path: String,
    /// Tylko te wpisy; brak = cała biblioteka.
    #[serde(default)]
    ids: Option<Vec<String>>,
    /// Separator CSV.
    #[serde(default)]
    separator: Separator,
}

#[derive(Serialize, JsonSchema)]
struct ExportResult {
    path: String,
    entries: usize,
    bytes: usize,
}

fn export(w: &mut Workbench, p: Value) -> Result<Value, CmdError> {
    let p: ExportParams = parse(p)?;
    let fmt = format_of(&p.path)?;
    let st = store(w)?;
    let mut entries = st.load().map_err(failed)?.entries;
    if let Some(ids) = &p.ids {
        entries.retain(|e| ids.contains(&e.id));
    }
    if entries.is_empty() {
        return Err(invalid("nie ma wpisów do zapisania"));
    }
    let count = entries.len();
    let bytes = match fmt {
        Format::Json => st.export_json(entries).map_err(failed)?,
        Format::Csv => {
            let sep = match p.separator {
                Separator::Comma => ',',
                Separator::Semicolon => ';',
            };
            bc_materials::write_csv(&entries, sep)
                .map_err(failed)?
                .into_bytes()
        }
    };
    std::fs::write(&p.path, &bytes).map_err(|e| failed(format!("{}: {e}", p.path)))?;
    ok(ExportResult {
        entries: count,
        bytes: bytes.len(),
        path: p.path,
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ImportParams {
    /// Plik .json albo .csv.
    path: String,
    /// Wpis różny od mojego: keep (zostaw mój), replace (weź z pliku), newer (weź nowszy), both (dodaj jako osobny).
    #[serde(default)]
    conflict: Conflict,
    /// Tylko policz, bez zmian w bibliotece.
    #[serde(default)]
    dry_run: bool,
}

#[derive(Serialize, JsonSchema)]
struct ImportResult {
    added: usize,
    updated: usize,
    /// Różne, ale zostawione bez zmian.
    kept: usize,
    /// Takie same jak w bibliotece.
    unchanged: usize,
    /// Wpisy różne w pliku i w bibliotece.
    conflicts: Vec<ConflictInfo>,
    warnings: Vec<String>,
    dry_run: bool,
}

fn import(w: &mut Workbench, p: Value) -> Result<Value, CmdError> {
    let p: ImportParams = parse(p)?;
    let fmt = format_of(&p.path)?;
    let st = store(w)?;
    let before = st.load().map_err(failed)?;
    let bytes = read_limited(&p.path, MAX_FILE)?;
    let (mut entries, photos, mut warnings) = match fmt {
        Format::Json => bc_materials::read_json(&bytes).map_err(invalid)?,
        Format::Csv => {
            let text = String::from_utf8(bytes)
                .map_err(|_| invalid("CSV: plik musi być zapisany w UTF-8"))?;
            let (e, w) = bc_materials::read_csv(&text).map_err(invalid)?;
            (e, Default::default(), w)
        }
    };
    let (mut macros, mut lost) = (0, 0);
    for e in &mut entries {
        macros += usize::from(e.settings.strip());
        let n = e.photos.len();
        e.photos
            .retain(|n| photos.contains_key(n) || st.photo(n).is_ok());
        lost += n - e.photos.len();
    }
    if macros > 0 {
        warnings.insert(
            0,
            format!("usunięte makra G-code z {macros} wpisów — biblioteka ich nie przechowuje"),
        );
    }
    if lost > 0 {
        warnings.push(format!("pominięte zdjęcia, których nie ma w pliku: {lost}"));
    }
    let mut lib = before.clone();
    let rep = lib.merge(entries, p.conflict, bc_materials::new_id);
    if !p.dry_run && lib != before {
        let used = lib.photo_uses();
        for (n, data) in &photos {
            if used.contains_key(n.as_str()) {
                st.add_photo(data).map_err(failed)?;
            }
        }
        st.save(&lib, &before).map_err(failed)?;
    }
    ok(ImportResult {
        added: rep.added,
        updated: rep.updated,
        kept: rep.kept,
        unchanged: rep.unchanged,
        conflicts: rep.conflicts,
        warnings,
        dry_run: p.dry_run,
    })
}

// ---------- wspólna biblioteka (REQ-07-093) ----------

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct RemoteSetParams {
    /// Miejsce wspólnej biblioteki; null = wyłącz (moja biblioteka zostaje bez zmian).
    remote: Option<bc_materials::Remote>,
}

#[derive(Serialize, JsonSchema)]
struct RemoteResult {
    /// null = nie ustawiono.
    remote: Option<bc_materials::Remote>,
    /// Ostatnia synchronizacja (ms od epoki).
    last_sync_ms: Option<u64>,
}

fn remote_get(w: &mut Workbench, p: Value) -> Result<Value, CmdError> {
    let _: crate::builtin::NoParams = parse(p)?;
    let (remote, last_sync_ms) = store(w)?.remote().map_err(failed)?;
    ok(RemoteResult {
        remote,
        last_sync_ms,
    })
}

fn remote_set(w: &mut Workbench, p: Value) -> Result<Value, CmdError> {
    let mut p: RemoteSetParams = parse(p)?;
    if let Some(r) = &mut p.remote {
        r.normalize().map_err(invalid)?;
    }
    store(w)?.set_remote(p.remote).map_err(failed)?;
    remote_get(w, serde_json::json!({}))
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SyncParams {
    /// Wpis zmieniony po obu stronach: newer (zostaje nowszy), mine (mój) albo theirs (wspólny).
    #[serde(default)]
    conflict: bc_materials::SyncPolicy,
    /// Tylko policz, bez zmian po żadnej stronie.
    #[serde(default)]
    dry_run: bool,
}

fn sync(w: &mut Workbench, p: Value) -> Result<Value, CmdError> {
    let p: SyncParams = parse(p)?;
    crate::depth::no_job(w, "synchronizacja")?;
    ok(store(w)?.sync(p.conflict, p.dry_run).map_err(failed)?)
}

pub(crate) fn register_all(r: &mut Registry) {
    use SafetyTier::*;
    add::<crate::builtin::NoParams, RemoteResult>(
        r,
        "material.remote",
        "Miejsce wspólnej biblioteki materiałów",
        "Pokazuje, gdzie jest wspólna biblioteka materiałów i kiedy była synchronizowana.",
        Read,
        false,
        None,
        &["REQ-07-093"],
        remote_get,
    );
    add::<RemoteSetParams, RemoteResult>(r, "material.remote_set", "Ustaw wspólną bibliotekę materiałów", "Ustawia miejsce wspólnej biblioteki: folder sieciowy, plik na serwerze HTTPS (GET i PUT) albo repozytorium Git. Hasła program nie zapisuje.", Design, false, None, &["REQ-07-093"], remote_set);
    add::<SyncParams, bc_materials::SyncResult>(r, "material.sync", "Synchronizuj bibliotekę materiałów", "Łączy moją bibliotekę materiałów ze wspólną w obie strony, razem z usunięciami. Zmiana wygrywa z usunięciem. Nie działa w trakcie zadania na urządzeniu.", Design, false, None, &["REQ-07-093"], sync);
    add::<ListParams, ListResult>(r, "material.list", "Biblioteka materiałów", "Wpisy biblioteki materiałów użytkownika (materiał → grubość → operacja) z wyszukiwaniem. Ustawienia pochodzą od użytkownika albo z pliku, który wczytał; program ich nie sprawdza.", Read, false, None, &["REQ-07-083", "REQ-07-084", "REQ-15-048", "REQ-15-085"], list);
    add::<IdParam, EntryResult>(
        r,
        "material.get",
        "Wpis materiału",
        "Jeden wpis biblioteki materiałów.",
        Read,
        false,
        None,
        &["REQ-07-083"],
        get,
    );
    add::<SaveParams, SaveResult>(r, "material.save", "Zapisz wpis materiału", "Dodaje wpis do biblioteki albo zmienia podane pola istniejącego (id). Makra G-code, priorytet i pauza nie są zapisywane.", Design, false, None, &["REQ-07-083", "REQ-07-084", "REQ-07-085", "REQ-07-087"], save);
    add::<FromLayerParams, SaveResult>(
        r,
        "material.from_layer",
        "Zapisz warstwę w bibliotece",
        "Tworzy wpis z ustawień warstwy albo z wybranego pola płytki testowej (object).",
        Design,
        false,
        None,
        &["REQ-07-083", "REQ-07-088"],
        from_layer,
    );
    add::<DeleteParams, DeleteResult>(
        r,
        "material.delete",
        "Usuń wpisy materiałów",
        "Usuwa wpisy z biblioteki. Poprzednia wersja pliku zostaje jako materials.json.bak.",
        Design,
        false,
        None,
        &["REQ-07-083"],
        delete,
    );
    add::<ApplyParams, ApplyResult>(r, "material.apply", "Zastosuj materiał do warstwy", "Przepisuje ustawienia cięcia z wpisu do warstwy. Nazwa, kolor, wyjście, makra G-code, priorytet i pauza warstwy zostają.", Design, true, None, &["REQ-07-088", "REQ-15-049"], apply);
    add::<PhotoAddParams, EntryResult>(
        r,
        "material.photo_add",
        "Dodaj zdjęcie materiału",
        "Dodaje do wpisu zdjęcie PNG albo JPEG z pliku lub z base64.",
        Design,
        false,
        None,
        &["REQ-07-086"],
        photo_add,
    );
    add::<PhotoRemoveParams, EntryResult>(
        r,
        "material.photo_remove",
        "Usuń zdjęcie materiału",
        "Usuwa zdjęcie z wpisu; plik znika, gdy nie używa go inny wpis.",
        Design,
        false,
        None,
        &["REQ-07-086"],
        photo_remove,
    );
    add::<PhotoParams, PhotoResult>(
        r,
        "material.photo",
        "Zdjęcie materiału",
        "Zwraca zdjęcie z biblioteki (base64).",
        Read,
        false,
        None,
        &["REQ-07-086"],
        photo,
    );
    add::<ExportParams, ExportResult>(
        r,
        "material.export",
        "Eksport biblioteki materiałów",
        "Zapisuje bibliotekę albo wybrane wpisy do pliku JSON (ze zdjęciami) lub CSV (do arkusza).",
        Design,
        false,
        None,
        &["REQ-07-090", "REQ-07-091"],
        export,
    );
    add::<ImportParams, ImportResult>(r, "material.import", "Połącz z biblioteką z pliku", "Dołącza wpisy z pliku JSON lub CSV do biblioteki. Przy różnicach domyślnie zostają wpisy użytkownika; dry_run pokazuje wynik bez zmian.", Design, false, None, &["REQ-07-089", "REQ-07-090", "REQ-07-091"], import);
}
