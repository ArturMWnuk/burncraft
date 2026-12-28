//! Biblioteka grafik (REQ-03-044, ADR 0021 §4): własny folder programu i foldery
//! użytkownika. Kategorie to podfoldery, a wpis to zwykły plik.

use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;

use base64::Engine;
use bc_doc::{Document, ObjectId};
use bc_geom::Affine;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::builtin::{ensure_in_range, finite, positive, world_bbox, IdsResult};
use crate::edit::{apply_world, invalid};
use crate::workbench::{add, Clip};
use crate::{ok, parse, CmdError, Registry, SafetyTier, Session, Workbench};

/// Pliki pokazywane w bibliotece.
const EXT: &[&str] = &[
    "bcraft", "svg", "pdf", "ai", "dxf", "plt", "hpgl", "hpg", "png", "jpg", "jpeg", "bmp", "gif",
    "tif", "tiff", "webp",
];
const MAX_ITEMS: usize = 5000;
const MAX_DEPTH: usize = 6;
const MAX_FILE: u64 = 64 << 20;
const KEY: &str = "library";

fn failed(m: impl Into<String>) -> CmdError {
    CmdError::new("failed", m)
}

fn io(p: &Path, e: std::io::Error) -> CmdError {
    failed(format!("{}: {e}", p.display()))
}

fn prefs(w: &Workbench) -> Result<&crate::prefs::PrefStore, CmdError> {
    w.prefs.as_ref().ok_or_else(|| {
        CmdError::new(
            "invalid_state",
            "biblioteka grafik wymaga katalogu preferencji",
        )
    })
}

/// Folder programu: tu trafiają zapisane i dodane grafiki.
fn own_dir(w: &Workbench) -> Result<PathBuf, CmdError> {
    Ok(prefs(w)?.dir.join("graphics"))
}

fn user_dirs(w: &Workbench) -> Result<Vec<String>, CmdError> {
    let v = prefs(w)?.load()?;
    Ok(v[KEY]["folders"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| x.as_str().map(str::to_string))
        .collect())
}

/// Nazwa pliku albo folderu dozwolona w każdym systemie.
fn check_name(what: &str, n: &str) -> Result<(), CmdError> {
    let stem = n.split('.').next().unwrap_or("").trim().to_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.ends_with(|c: char| c.is_ascii_digit()));
    if n.is_empty()
        || n.chars().count() > 100
        || n != n.trim()
        || n.starts_with('.')
        || n.ends_with('.')
        || n.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
        || n.chars().any(char::is_control)
        || reserved
    {
        return Err(invalid(format!(
            "{what}: 1–100 znaków bez / \\ : * ? \" < > |"
        )));
    }
    Ok(())
}

/// Kategoria „Zwierzęta/Koty” → podfolder.
fn category_dir(root: &Path, category: &str) -> Result<PathBuf, CmdError> {
    let mut d = root.to_path_buf();
    let c = category.trim().trim_matches('/');
    if c.is_empty() {
        return Ok(d);
    }
    for (i, part) in c.split('/').enumerate() {
        if i + 1 >= MAX_DEPTH {
            return Err(invalid("category: za dużo poziomów"));
        }
        check_name("category", part)?;
        d.push(part);
    }
    Ok(d)
}

/// Plik w folderze programu; innych plików polecenia nie zmieniają.
fn own_file(w: &Workbench, path: &str) -> Result<PathBuf, CmdError> {
    let root = own_dir(w)?;
    let missing = || CmdError::new("not_found", format!("nie ma pliku {path} w bibliotece"));
    let real = Path::new(path).canonicalize().map_err(|_| missing())?;
    let own = root.canonicalize().is_ok_and(|r| real.starts_with(r));
    if !own || !real.is_file() {
        return Err(invalid(
            "można zmieniać tylko pliki z własnego folderu biblioteki",
        ));
    }
    Ok(real)
}

fn ext_of(p: &Path) -> String {
    p.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

fn stem_of(p: &Path) -> String {
    p.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

// ---------- library.list ----------

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ListParams {
    /// Słowa z nazwy pliku albo kategorii; wielkość liter i polskie znaki bez znaczenia.
    #[serde(default)]
    query: Option<String>,
    /// Tylko ta kategoria (podfolder) z jej podkategoriami.
    #[serde(default)]
    category: Option<String>,
    /// Tylko ten folder (library.list → folders).
    #[serde(default)]
    folder: Option<String>,
}

#[derive(Serialize, JsonSchema)]
struct Folder {
    path: String,
    /// Folder programu: tylko w nim polecenia zapisują, przenoszą i usuwają pliki.
    own: bool,
    /// false = folder jest teraz niedostępny
    available: bool,
}

#[derive(Serialize, JsonSchema)]
struct Category {
    folder: String,
    /// Podfolder, np. „Zwierzęta/Koty”; pusty = bez kategorii.
    name: String,
    count: usize,
}

#[derive(Serialize, JsonSchema)]
struct Item {
    path: String,
    /// Nazwa bez rozszerzenia.
    name: String,
    ext: String,
    folder: String,
    category: String,
    bytes: u64,
    /// Czas ostatniej zmiany (ms od epoki).
    modified_ms: u64,
    own: bool,
}

#[derive(Serialize, JsonSchema)]
struct ListResult {
    folders: Vec<Folder>,
    categories: Vec<Category>,
    items: Vec<Item>,
    /// Liczba wszystkich grafik.
    total: usize,
    /// true = plików jest więcej niż limit i część pominięto
    truncated: bool,
}

struct Scan {
    items: Vec<Item>,
    truncated: bool,
}

fn scan(root: &Path, dir: &Path, own: bool, depth: usize, out: &mut Scan) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let category = dir
        .strip_prefix(root)
        .map(|p| {
            p.components()
                .filter_map(|c| match c {
                    Component::Normal(s) => Some(s.to_string_lossy()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("/")
        })
        .unwrap_or_default();
    for e in rd.filter_map(Result::ok) {
        if out.items.len() >= MAX_ITEMS {
            out.truncated = true;
            return;
        }
        let path = e.path();
        // dowiązania pomijamy: mogłyby prowadzić w kółko
        let Ok(t) = e.file_type() else { continue };
        if e.file_name().to_string_lossy().starts_with('.') || t.is_symlink() {
            continue;
        }
        if t.is_dir() {
            if depth + 1 < MAX_DEPTH {
                scan(root, &path, own, depth + 1, out);
            }
            continue;
        }
        let ext = ext_of(&path);
        let Ok(m) = e.metadata() else { continue };
        if !EXT.contains(&ext.as_str()) {
            continue;
        }
        out.items.push(Item {
            name: stem_of(&path),
            path: path.display().to_string(),
            ext,
            folder: root.display().to_string(),
            category: category.clone(),
            bytes: m.len(),
            modified_ms: m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_millis() as u64),
            own,
        });
    }
}

fn list(w: &mut Workbench, p: Value) -> Result<Value, CmdError> {
    use bc_materials::library::fold;
    let p: ListParams = parse(p)?;
    let own = own_dir(w)?;
    let mut folders = vec![(own, true)];
    folders.extend(user_dirs(w)?.into_iter().map(|d| (PathBuf::from(d), false)));
    let mut s = Scan {
        items: Vec::new(),
        truncated: false,
    };
    for (f, own) in &folders {
        scan(f, f, *own, 0, &mut s);
    }
    let mut categories: Vec<Category> = Vec::new();
    for i in &s.items {
        match categories
            .iter_mut()
            .find(|c| c.folder == i.folder && c.name == i.category)
        {
            Some(c) => c.count += 1,
            None => categories.push(Category {
                folder: i.folder.clone(),
                name: i.category.clone(),
                count: 1,
            }),
        }
    }
    categories.sort_by_key(|c| (c.folder.clone(), fold(&c.name)));
    let total = s.items.len();
    let words: Vec<String> = fold(p.query.as_deref().unwrap_or(""))
        .split_whitespace()
        .map(str::to_string)
        .collect();
    let mut items = s.items;
    items.retain(|i| {
        let hay = fold(&format!("{} {} {}", i.name, i.category, i.ext));
        words.iter().all(|q| hay.contains(q))
            && p.folder.as_ref().is_none_or(|f| *f == i.folder)
            && p.category.as_ref().is_none_or(|c| {
                i.category == *c
                    || (!c.is_empty()
                        && i.category
                            .strip_prefix(c.as_str())
                            .is_some_and(|r| r.starts_with('/')))
            })
    });
    items.sort_by_cached_key(|i| (fold(&i.name), i.path.clone()));
    ok(ListResult {
        folders: folders
            .into_iter()
            .map(|(f, own)| Folder {
                // folder programu powstaje przy pierwszym zapisie
                available: own || f.is_dir(),
                path: f.display().to_string(),
                own,
            })
            .collect(),
        categories,
        items,
        total,
        truncated: s.truncated,
    })
}

// ---------- library.folders ----------

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct FoldersParams {
    /// Dodaj folder z grafikami (pełna ścieżka). Pliki zostają na miejscu.
    #[serde(default)]
    add: Option<String>,
    /// Przestań pokazywać ten folder; pliki zostają na dysku.
    #[serde(default)]
    remove: Option<String>,
}

#[derive(Serialize, JsonSchema)]
struct FoldersResult {
    folders: Vec<String>,
}

fn folders(w: &mut Workbench, p: Value) -> Result<Value, CmdError> {
    let p: FoldersParams = parse(p)?;
    let mut v = user_dirs(w)?;
    let before = v.clone();
    if let Some(r) = &p.remove {
        v.retain(|x| x != r);
        if v == before {
            return Err(CmdError::new(
                "not_found",
                format!("folderu {r} nie ma na liście"),
            ));
        }
    }
    if let Some(a) = &p.add {
        let d = Path::new(a.trim());
        if !d.is_absolute() || !d.is_dir() {
            return Err(invalid(format!(
                "{a}: podaj pełną ścieżkę istniejącego folderu"
            )));
        }
        let own = own_dir(w)?;
        let a = d.display().to_string();
        if d.canonicalize().ok() != own.canonicalize().ok() && !v.contains(&a) {
            v.push(a);
        }
    }
    if v != before {
        let st = prefs(w)?;
        let mut all = st.load()?;
        crate::plan::merge(&mut all, &json!({ KEY: { "folders": v } }));
        st.save(&all)?;
    }
    ok(FoldersResult { folders: v })
}

// ---------- library.thumb ----------

fn default_size() -> u32 {
    160
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ThumbParams {
    /// Plik z library.list.
    path: String,
    /// Dłuższy bok miniatury w pikselach (16–1024).
    #[serde(default = "default_size")]
    max_size: u32,
}

#[derive(Serialize, JsonSchema)]
struct ThumbResult {
    width: u32,
    height: u32,
    /// PNG (base64).
    png: String,
    /// Rozmiar grafiki w mm; null = pusta.
    size: Option<[f64; 2]>,
}

/// Plik otwarty w osobnej sesji: dokument użytkownika się nie zmienia.
fn open(w: &Workbench, path: &Path) -> Result<Session, CmdError> {
    let m = std::fs::metadata(path).map_err(|e| io(path, e))?;
    if !m.is_file() || m.len() > MAX_FILE {
        return Err(invalid(format!(
            "{}: to nie jest plik albo jest większy niż 64 MB",
            path.display()
        )));
    }
    let ext = ext_of(path);
    if !EXT.contains(&ext.as_str()) {
        return Err(invalid(format!("biblioteka nie obsługuje plików .{ext}")));
    }
    let doc = if ext == "bcraft" {
        bc_doc::bcraft::load(path)?.0
    } else {
        let mut d = Document::new(&stem_of(path));
        d.workspace = w.active().doc.workspace.clone();
        d
    };
    let mut s = Session::new(doc);
    s.fonts = w.active().fonts.clone();
    if ext != "bcraft" {
        crate::files::file_import(&mut s, json!({ "path": path.display().to_string() }))?;
    }
    Ok(s)
}

fn thumb(w: &mut Workbench, p: Value) -> Result<Value, CmdError> {
    let p: ThumbParams = parse(p)?;
    if !(16..=1024).contains(&p.max_size) {
        return Err(invalid("max_size: od 16 do 1024"));
    }
    let s = open(w, Path::new(&p.path))?;
    let ids: Vec<ObjectId> = s.doc.objects.iter().map(|o| o.id).collect();
    let area = world_bbox(&s.doc, &ids)?;
    let size = area.map(|b| [b.width(), b.height()]);
    let img = bc_sim::render_design(
        &s.doc,
        &bc_sim::PreviewOptions {
            // sama grafika z małym marginesem
            bbox: area.map(|b| {
                let m = (b.width().max(b.height()) * 0.04).max(0.1);
                b.inflate(m, m)
            }),
            max_size: p.max_size,
            show_workspace: false,
        },
    )
    .map_err(|e| failed(e.to_string()))?;
    ok(ThumbResult {
        width: img.width,
        height: img.height,
        png: base64::engine::general_purpose::STANDARD.encode(&img.png),
        size,
    })
}

// ---------- library.insert ----------

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct InsertParams {
    /// Plik z library.list.
    path: String,
    /// Środek wstawionej grafiki w mm; bez x i y zostaje położenie z pliku.
    #[serde(default)]
    x: Option<f64>,
    #[serde(default)]
    y: Option<f64>,
    /// Szerokość w mm z zachowaniem proporcji; brak = rozmiar z pliku.
    #[serde(default)]
    width: Option<f64>,
}

fn insert(w: &mut Workbench, p: Value) -> Result<Value, CmdError> {
    let p: InsertParams = parse(p)?;
    let at = match (p.x, p.y) {
        (Some(x), Some(y)) => Some((finite("x", x)?, finite("y", y)?)),
        (None, None) => None,
        _ => return Err(invalid("podaj x i y razem")),
    };
    let width = p.width.map(|v| positive("width", v)).transpose()?;
    let path = Path::new(&p.path);
    let src = open(w, path)?;
    let ids: Vec<ObjectId> = src.doc.objects.iter().map(|o| o.id).collect();
    if ids.is_empty() {
        return Err(invalid(format!("{}: plik jest pusty", path.display())));
    }
    let clip = Clip::of(&src, &ids)?;
    let name = stem_of(path);
    let s = w.active_mut();
    let new = clip.paste(s, Affine::IDENTITY)?;
    if let Some(b) = world_bbox(&s.doc, &new)? {
        let k = match width {
            Some(v) if b.width() > 1e-9 => v / b.width(),
            _ => 1.0,
        };
        let c = b.center();
        let (x, y) = at.unwrap_or((c.x, c.y));
        let t = Affine::translate((x, y)) * Affine::scale(k) * Affine::translate((-c.x, -c.y));
        for id in &new {
            apply_world(&mut s.doc, *id, t);
        }
    }
    let ids = if new.len() > 1 {
        let r = crate::builtin::object_group(s, json!({ "ids": new }))?;
        vec![r["id"].as_u64().ok_or_else(|| failed("grupa"))?]
    } else {
        new
    };
    if let Some(o) = s.doc.find_mut(ids[0]) {
        if o.name.is_none() {
            o.name = Some(name);
        }
    }
    s.selection = ids.clone();
    ensure_in_range(&s.doc, &ids)?;
    ok(IdsResult { ids })
}

// ---------- zapis w bibliotece ----------

#[derive(Serialize, JsonSchema)]
struct PathResult {
    path: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SaveParams {
    /// Nazwa grafiki.
    name: String,
    /// Kategoria, np. „Zwierzęta/Koty”.
    #[serde(default)]
    category: String,
    /// Obiekty; brak = zaznaczenie.
    #[serde(default)]
    ids: Option<Vec<ObjectId>>,
    /// Zastąp grafikę o tej samej nazwie.
    #[serde(default)]
    replace: bool,
}

fn save(w: &mut Workbench, p: Value) -> Result<Value, CmdError> {
    let p: SaveParams = parse(p)?;
    let name = p.name.trim();
    check_name("name", name)?;
    let ids = w.active().targets(&p.ids)?;
    if ids.is_empty() {
        return Err(invalid("zaznacz obiekty do zapisania"));
    }
    let clip = Clip::of(w.active(), &ids)?;
    let mut doc = Document::new(name);
    doc.workspace = w.active().doc.workspace.clone();
    for l in &clip.layers {
        match doc.layers.iter_mut().find(|x| x.index == l.index) {
            Some(x) => *x = l.clone(),
            None => doc.layers.push(l.clone()),
        }
    }
    let mut s = Session::new(doc);
    clip.paste(&mut s, Affine::IDENTITY)?;
    let dir = category_dir(&own_dir(w)?, &p.category)?;
    let f = dir.join(format!("{name}.bcraft"));
    if f.exists() && !p.replace {
        return Err(CmdError::new(
            "exists",
            format!("w bibliotece jest już „{name}”"),
        ));
    }
    std::fs::create_dir_all(&dir).map_err(|e| io(&dir, e))?;
    crate::builtin::write_bcraft(&s, &f, false)?;
    ok(PathResult {
        path: f.display().to_string(),
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct AddParams {
    /// Pliki do skopiowania: BurnCraft, SVG, PDF, AI, DXF, HPGL albo obraz.
    paths: Vec<String>,
    /// Kategoria, np. „Zwierzęta/Koty”.
    #[serde(default)]
    category: String,
}

#[derive(Serialize, JsonSchema)]
struct AddResult {
    paths: Vec<String>,
}

/// Wolna nazwa: „kot.svg”, „kot (2).svg”…
fn free(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let first = dir.join(format!("{stem}.{ext}"));
    if !first.exists() {
        return first;
    }
    (2..)
        .map(|i| dir.join(format!("{stem} ({i}).{ext}")))
        .find(|p| !p.exists())
        .expect("wolna nazwa")
}

fn add_files(w: &mut Workbench, p: Value) -> Result<Value, CmdError> {
    let p: AddParams = parse(p)?;
    if p.paths.is_empty() {
        return Err(invalid("paths: podaj pliki"));
    }
    let dir = category_dir(&own_dir(w)?, &p.category)?;
    // najpierw sprawdzenie wszystkich, potem kopiowanie
    for f in &p.paths {
        open(w, Path::new(f))?;
    }
    std::fs::create_dir_all(&dir).map_err(|e| io(&dir, e))?;
    let mut paths = Vec::new();
    for f in &p.paths {
        let f = Path::new(f);
        let to = free(&dir, &stem_of(f), &ext_of(f));
        std::fs::copy(f, &to).map_err(|e| io(f, e))?;
        paths.push(to.display().to_string());
    }
    ok(AddResult { paths })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct MoveParams {
    /// Plik z własnego folderu biblioteki.
    path: String,
    /// Nowa nazwa bez rozszerzenia; brak = bez zmiany.
    #[serde(default)]
    name: Option<String>,
    /// Nowa kategoria; pusta = bez kategorii, brak = bez zmiany.
    #[serde(default)]
    category: Option<String>,
}

fn move_file(w: &mut Workbench, p: Value) -> Result<Value, CmdError> {
    let p: MoveParams = parse(p)?;
    let f = own_file(w, &p.path)?;
    let name = match &p.name {
        Some(n) => n.trim().to_string(),
        None => stem_of(&f),
    };
    check_name("name", &name)?;
    let dir = match &p.category {
        Some(c) => category_dir(&own_dir(w)?, c)?,
        None => Path::new(&p.path)
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_default(),
    };
    let to = dir.join(format!("{name}.{}", ext_of(&f)));
    // zmiana samej wielkości liter trafia na ten sam plik
    if to.exists() && to.canonicalize().ok().as_deref() != Some(f.as_path()) {
        return Err(CmdError::new(
            "exists",
            format!("w bibliotece jest już „{name}”"),
        ));
    }
    std::fs::create_dir_all(&dir).map_err(|e| io(&dir, e))?;
    std::fs::rename(&f, &to).map_err(|e| io(&f, e))?;
    ok(PathResult {
        path: to.display().to_string(),
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct RemoveParams {
    /// Plik z własnego folderu biblioteki.
    path: String,
}

fn remove(w: &mut Workbench, p: Value) -> Result<Value, CmdError> {
    let p: RemoveParams = parse(p)?;
    let f = own_file(w, &p.path)?;
    let bin = prefs(w)?.dir.join("graphics-deleted");
    std::fs::create_dir_all(&bin).map_err(|e| io(&bin, e))?;
    let to = free(&bin, &stem_of(&f), &ext_of(&f));
    std::fs::rename(&f, &to).map_err(|e| io(&f, e))?;
    ok(PathResult {
        path: to.display().to_string(),
    })
}

pub(crate) fn register_all(r: &mut Registry) {
    use SafetyTier::*;
    const REQ: &[&str] = &["REQ-03-044"];
    add::<ListParams, ListResult>(r, "library.list", "Biblioteka grafik", "Grafiki z folderu programu i z folderów użytkownika: nazwa, kategoria (podfolder), rozmiar i data. Wyszukiwanie po nazwie i kategorii.", Read, false, None, REQ, list);
    add::<FoldersParams, FoldersResult>(r, "library.folders", "Foldery biblioteki grafik", "Lista folderów użytkownika pokazywanych w bibliotece grafik; dodaje albo odłącza folder. Plików nie zmienia.", Design, false, None, REQ, folders);
    add::<ThumbParams, ThumbResult>(
        r,
        "library.thumb",
        "Miniatura grafiki",
        "Miniatura PNG i rozmiar w mm grafiki z biblioteki.",
        Read,
        false,
        None,
        REQ,
        thumb,
    );
    add::<InsertParams, IdsResult>(r, "library.insert", "Wstaw grafikę", "Wstawia grafikę z biblioteki do dokumentu, w podanym miejscu i szerokości albo jak w pliku. Kilka obiektów trafia do grupy.", Design, true, None, REQ, insert);
    add::<SaveParams, PathResult>(
        r,
        "library.save",
        "Zapisz w bibliotece grafik",
        "Zapisuje zaznaczone obiekty z ustawieniami ich warstw jako grafikę w folderze programu.",
        Design,
        false,
        None,
        REQ,
        save,
    );
    add::<AddParams, AddResult>(
        r,
        "library.add",
        "Dodaj pliki do biblioteki grafik",
        "Kopiuje pliki do folderu programu. Oryginały zostają na miejscu.",
        Design,
        false,
        None,
        REQ,
        add_files,
    );
    add::<MoveParams, PathResult>(
        r,
        "library.move",
        "Zmień nazwę lub kategorię grafiki",
        "Zmienia nazwę albo kategorię grafiki z folderu programu.",
        Design,
        false,
        None,
        REQ,
        move_file,
    );
    add::<RemoveParams, PathResult>(
        r,
        "library.remove",
        "Usuń z biblioteki grafik",
        "Przenosi grafikę z folderu programu do folderu graphics-deleted w katalogu preferencji.",
        Design,
        false,
        None,
        REQ,
        remove,
    );
}
