//! Biblioteka fontów: systemowe, z folderów użytkownika, osadzone w projekcie i wbudowane.

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use bc_doc::text::{FontRef, MAX_FONT_BYTES};
use bc_geom::{BezPath, Point};

use crate::stroke::{Glyph, StrokeFont};
use crate::{hershey, shx, svg_font, TextError};

const EXT: [&str; 6] = ["ttf", "otf", "ttc", "otc", "shx", "svg"];
const MAX_FILES: usize = 20_000;
const MAX_DEPTH: u32 = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontKind {
    /// Obrysy liter (kontury zamknięte).
    Outline,
    /// Kreski: laser prowadzi jedną linię.
    Stroke,
}

/// Skąd jest font; wcześniejszy wygrywa przy tej samej nazwie.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum FontSource {
    User,
    Embedded,
    System,
    BuiltIn,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FaceInfo {
    pub family: String,
    pub style: String,
    pub source: FontSource,
    pub kind: FontKind,
}

impl FaceInfo {
    pub fn font(&self) -> FontRef {
        FontRef::new(&self.family, &self.style)
    }
}

#[derive(Debug)]
pub(crate) enum Data {
    Bytes(Arc<[u8]>),
    /// Czytany przy pierwszym użyciu.
    File(PathBuf, OnceLock<Option<Arc<[u8]>>>),
}

impl Data {
    pub(crate) fn get(&self) -> Option<Arc<[u8]>> {
        match self {
            Data::Bytes(b) => Some(b.clone()),
            Data::File(p, c) => c
                .get_or_init(|| {
                    let small = std::fs::metadata(p).ok()?.len() <= MAX_FONT_BYTES;
                    small.then(|| std::fs::read(p).ok().map(Arc::from))?
                })
                .clone(),
        }
    }
}

#[derive(Debug)]
pub(crate) enum Face {
    /// TTF albo OTF: dane i numer kroju w pliku.
    OpenType(Data, u32),
    Stroke(Arc<StrokeFont>, Option<Arc<[u8]>>),
}

#[derive(Debug)]
pub(crate) struct Entry {
    pub(crate) info: FaceInfo,
    pub(crate) face: Face,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct DirReport {
    /// Ile krojów dodano.
    pub added: usize,
    /// Pliki, których nie dało się odczytać, z powodem.
    pub failed: Vec<(PathBuf, String)>,
}

#[derive(Debug, Clone)]
pub struct Library {
    faces: Vec<Arc<Entry>>,
}

/// Nazwa stylu z grubości, szerokości i pochylenia.
fn style_name(f: &fontdb::FaceInfo) -> String {
    use fontdb::{Stretch, Style};
    let weight = match f.weight.0 {
        0..=149 => "Thin",
        150..=249 => "ExtraLight",
        250..=349 => "Light",
        350..=449 => "",
        450..=549 => "Medium",
        550..=649 => "SemiBold",
        650..=749 => "Bold",
        750..=849 => "ExtraBold",
        _ => "Black",
    };
    let width = match f.stretch {
        Stretch::UltraCondensed | Stretch::ExtraCondensed => "ExtraCondensed",
        Stretch::Condensed | Stretch::SemiCondensed => "Condensed",
        Stretch::Normal => "",
        _ => "Expanded",
    };
    let slant = match f.style {
        Style::Normal => "",
        Style::Italic => "Italic",
        Style::Oblique => "Oblique",
    };
    let v: Vec<&str> = [width, weight, slant]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect();
    if v.is_empty() {
        "Regular".into()
    } else {
        v.join(" ")
    }
}

fn from_db(
    db: &fontdb::Database,
    source: FontSource,
    bytes: Option<&Arc<[u8]>>,
) -> Vec<Arc<Entry>> {
    db.faces()
        .filter_map(|f| {
            // nazwy zaczynające się od kropki lub @ to fonty wewnętrzne systemu
            let family = f.families.first()?.0.clone();
            if family.starts_with(['.', '@']) {
                return None;
            }
            let data = match (bytes, &f.source) {
                (Some(b), _) => Data::Bytes(b.clone()),
                (None, fontdb::Source::File(p) | fontdb::Source::SharedFile(p, _)) => {
                    Data::File(p.clone(), OnceLock::new())
                }
                (None, fontdb::Source::Binary(b)) => Data::Bytes(Arc::from((**b).as_ref())),
            };
            Some(Arc::new(Entry {
                info: FaceInfo {
                    family,
                    style: style_name(f),
                    source,
                    kind: FontKind::Outline,
                },
                face: Face::OpenType(data, f.index),
            }))
        })
        .collect()
}

fn built_in() -> Vec<Arc<Entry>> {
    static ALL: OnceLock<Vec<Arc<Entry>>> = OnceLock::new();
    ALL.get_or_init(|| {
        [
            ("Hershey Sans", hershey::Font::Sans),
            ("Hershey Serif", hershey::Font::Serif),
            ("Hershey Script", hershey::Font::Script),
            ("Hershey Gothic", hershey::Font::Gothic),
        ]
        .map(|(family, f)| {
            Arc::new(Entry {
                info: FaceInfo {
                    family: family.into(),
                    style: "Regular".into(),
                    source: FontSource::BuiltIn,
                    kind: FontKind::Stroke,
                },
                face: Face::Stroke(Arc::new(hershey_font(family, f)), None),
            })
        })
        .to_vec()
    })
    .clone()
}

fn hershey_font(family: &str, f: hershey::Font) -> StrokeFont {
    let glyphs = hershey::chars(f)
        .into_iter()
        .map(|(c, advance, strokes)| {
            let strokes: Vec<BezPath> = strokes
                .iter()
                .map(|s| {
                    let p: Vec<Point> = s.iter().map(|p| Point::new(p[0], p[1])).collect();
                    bc_geom::polyline_path(&p, false)
                })
                .collect();
            (c, Glyph { advance, strokes })
        })
        .collect();
    StrokeFont {
        family: family.into(),
        cap: hershey::CAP,
        line: hershey::CAP * hershey::LINE,
        glyphs,
        ..StrokeFont::default()
    }
}

impl Library {
    /// Tylko fonty wbudowane.
    pub fn empty() -> Library {
        Library { faces: built_in() }
    }

    /// Fonty wbudowane i zainstalowane w systemie. Nazwy są czytane raz na proces.
    pub fn with_system() -> Library {
        static SYSTEM: OnceLock<Vec<Arc<Entry>>> = OnceLock::new();
        let sys = SYSTEM.get_or_init(|| {
            let mut db = fontdb::Database::new();
            db.load_system_fonts();
            from_db(&db, FontSource::System, None)
        });
        let mut l = Library::empty();
        l.faces.extend(sys.iter().cloned());
        l
    }

    /// Dodaje font z pamięci; format rozpoznaje po treści i nazwie pliku.
    pub fn add_data(
        &mut self,
        name: &str,
        data: Vec<u8>,
        source: FontSource,
    ) -> Result<usize, TextError> {
        if data.len() as u64 > MAX_FONT_BYTES {
            return Err(TextError::BadFont(format!("{name}: plik jest za duży")));
        }
        let ext = name.rsplit('.').next().unwrap_or("").to_lowercase();
        let new = if ext == "shx" || ext == "svg" {
            let mut f = if ext == "shx" {
                shx::parse(&data)?
            } else {
                svg_font::parse(&data)?
            };
            if f.family.is_empty() {
                f.family = Path::new(name)
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "SHX".into());
            }
            vec![Arc::new(Entry {
                info: FaceInfo {
                    family: f.family.clone(),
                    style: "Regular".into(),
                    source,
                    kind: if f.outline {
                        FontKind::Outline
                    } else {
                        FontKind::Stroke
                    },
                },
                face: Face::Stroke(Arc::new(f), Some(data.into())),
            })]
        } else {
            let bytes: Arc<[u8]> = data.into();
            let mut db = fontdb::Database::new();
            db.load_font_source(fontdb::Source::Binary(Arc::new(bytes.clone())));
            from_db(&db, source, Some(&bytes))
        };
        if new.is_empty() {
            return Err(TextError::BadFont(format!("{name}: to nie jest font")));
        }
        let n = new.len();
        self.faces.extend(new);
        Ok(n)
    }

    /// Dodaje fonty z folderu i jego podfolderów.
    pub fn add_dir(&mut self, dir: &Path) -> Result<DirReport, TextError> {
        let mut files = Vec::new();
        list(dir, 0, &mut files)
            .map_err(|e| TextError::BadFont(format!("{}: {e}", dir.display())))?;
        files.sort();
        let mut out = DirReport::default();
        for f in files {
            let name = f.to_string_lossy();
            let r = std::fs::metadata(&f)
                .and_then(|m| {
                    if m.len() > MAX_FONT_BYTES {
                        return Err(std::io::Error::other("plik jest za duży"));
                    }
                    std::fs::read(&f)
                })
                .map_err(|e| e.to_string());
            let r = r.and_then(|d| {
                // zwykły rysunek SVG w folderze fontów to nie błąd
                let svg = name.to_lowercase().ends_with(".svg");
                if svg && !d.windows(5).any(|w| w == b"<font") {
                    return Ok(0);
                }
                self.add_data(&name, d, FontSource::User)
                    .map_err(|e| e.to_string())
            });
            match r {
                Ok(n) => out.added += n,
                Err(e) => out.failed.push((f, e)),
            }
        }
        Ok(out)
    }

    pub fn faces(&self) -> Vec<FaceInfo> {
        self.faces.iter().map(|e| e.info.clone()).collect()
    }

    pub(crate) fn entry(&self, f: &FontRef) -> Result<Arc<Entry>, TextError> {
        self.faces
            .iter()
            .filter(|e| e.info.family == f.family && e.info.style == f.style)
            .min_by_key(|e| e.info.source)
            .cloned()
            .ok_or_else(|| TextError::MissingFont(f.to_string()))
    }

    pub fn find(&self, f: &FontRef) -> Option<FaceInfo> {
        self.entry(f).ok().map(|e| e.info.clone())
    }

    /// Style rodziny, od zwykłego.
    pub fn styles(&self, family: &str) -> Vec<String> {
        let mut v: Vec<String> = self
            .faces
            .iter()
            .filter(|e| e.info.family == family)
            .map(|e| e.info.style.clone())
            .collect();
        v.sort_by_key(|s| (s != "Regular", s.clone()));
        v.dedup();
        v
    }

    /// Cechy OpenType, które font ma w tabeli podstawień.
    pub fn features(&self, f: &FontRef) -> Vec<String> {
        let Ok(e) = self.entry(f) else {
            return Vec::new();
        };
        let Face::OpenType(d, i) = &e.face else {
            return Vec::new();
        };
        let Some(d) = d.get() else {
            return Vec::new();
        };
        let Ok(face) = ttf_parser::Face::parse(&d, *i) else {
            return Vec::new();
        };
        let mut v: Vec<String> = face
            .tables()
            .gsub
            .iter()
            .flat_map(|t| t.features.into_iter())
            .map(|x| x.tag.to_string())
            .collect();
        v.sort();
        v.dedup();
        v
    }

    /// Plik fontu do osadzenia w projekcie. Odmawia, gdy zabrania tego pole `fsType`.
    pub fn embeddable(&self, f: &FontRef) -> Result<(String, Arc<[u8]>), TextError> {
        let e = self.entry(f)?;
        let data = match &e.face {
            Face::Stroke(_, d) => d.clone(),
            Face::OpenType(d, i) => {
                let d = d
                    .get()
                    .ok_or_else(|| TextError::MissingFont(f.to_string()))?;
                let face = ttf_parser::Face::parse(&d, *i)
                    .map_err(|e| TextError::BadFont(format!("{f}: {e}")))?;
                if face.permissions() == Some(ttf_parser::Permissions::Restricted) {
                    return Err(TextError::Embedding(f.to_string()));
                }
                Some(d)
            }
        };
        let d = data.ok_or_else(|| {
            TextError::BadFont(format!("{f}: font wbudowany nie wymaga osadzania"))
        })?;
        Ok((bc_doc::text::font_name(&d), d))
    }
}

fn list(dir: &Path, depth: u32, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for e in std::fs::read_dir(dir)?.flatten() {
        if out.len() >= MAX_FILES {
            break;
        }
        // dowiązania nie są śledzone: mogłyby tworzyć pętle
        let Ok(t) = e.file_type() else { continue };
        let p = e.path();
        if t.is_dir() && depth < MAX_DEPTH {
            let _ = list(&p, depth + 1, out);
        } else if t.is_file()
            && p.extension()
                .is_some_and(|x| EXT.contains(&x.to_string_lossy().to_lowercase().as_str()))
        {
            out.push(p);
        }
    }
    Ok(())
}
