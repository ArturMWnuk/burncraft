//! Fonty PDF: kontury glifów z fontów osadzonych, a dla pozostałych sam tekst.

use std::collections::HashMap;
use std::rc::Rc;

use bc_geom::{Affine, BezPath};
use lopdf::{Dictionary, Document, Encoding, Object};
use ttf_parser::{cff, Face, GlyphId, OutlineBuilder, PlatformId, Tag};

use super::color::nums;

const MAX_FONT: usize = 64 << 20;

enum Program {
    TrueType(Vec<u8>),
    Cff(Vec<u8>),
    /// Rysunki znaków (Type 3): macierz i strumienie wg nazwy.
    Type3(Affine, HashMap<Vec<u8>, lopdf::ObjectId>),
    /// Font nieosadzony albo w nieobsługiwanym formacie.
    None,
}

pub(super) struct Font<'a> {
    program: Program,
    /// Font złożony (Type 0): kody dwubajtowe.
    wide: bool,
    widths: HashMap<u32, f64>,
    default_width: f64,
    /// Nazwy glifów i znaki dla kodów fontu prostego.
    names: Vec<Option<Vec<u8>>>,
    chars: Vec<Option<char>>,
    has_encoding: bool,
    /// CID → numer glifu; `None` = taki sam.
    gids: Option<HashMap<u32, u16>>,
    text: Option<Encoding<'a>>,
    pub resources: Option<&'a Dictionary>,
    /// Rodzina i styl z nazwy fontu.
    pub family: (String, String),
    /// Wysokość wielkiej litery względem rozmiaru fontu.
    pub cap: f64,
    cache: HashMap<u32, Rc<BezPath>>,
}

/// Znak do narysowania.
pub(super) enum Glyph {
    Outline(Rc<BezPath>),
    /// Strumień znaku Type 3 z macierzą fontu.
    Stream(lopdf::ObjectId, Affine),
    Missing,
}

struct Pen(BezPath);

impl OutlineBuilder for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to((f64::from(x), f64::from(y)));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to((f64::from(x), f64::from(y)));
    }
    fn quad_to(&mut self, a: f32, b: f32, x: f32, y: f32) {
        self.0
            .quad_to((f64::from(a), f64::from(b)), (f64::from(x), f64::from(y)));
    }
    fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
        self.0.curve_to(
            (f64::from(a), f64::from(b)),
            (f64::from(c), f64::from(d)),
            (f64::from(x), f64::from(y)),
        );
    }
    fn close(&mut self) {
        self.0.close_path();
    }
}

/// Znaki dla 256 kodów przy podanym kodowaniu (nazwa bazowa albo tablica różnic).
fn table(doc: &Document, encoding: Object) -> Vec<Option<char>> {
    let mut d = Dictionary::new();
    d.set("Type", Object::Name(b"Font".to_vec()));
    d.set("Subtype", Object::Name(b"Type1".to_vec()));
    d.set("Encoding", encoding);
    let enc = d.get_font_encoding_with_limit(doc, 1 << 20);
    (0..=255u8)
        .map(|c| {
            let s = enc.as_ref().ok()?.bytes_to_string(&[c]).ok()?;
            s.chars().next().filter(|c| *c != '\u{fffd}' && *c != '\0')
        })
        .collect()
}

fn unicode_name(n: &[u8]) -> Option<char> {
    let s = std::str::from_utf8(n).ok()?;
    let hex = s
        .strip_prefix("uni")
        .and_then(|h| h.get(..4))
        .or_else(|| s.strip_prefix('u').filter(|h| (4..=6).contains(&h.len())))?;
    char::from_u32(u32::from_str_radix(hex, 16).ok()?)
}

/// „ABCDEF+TimesNewRomanPS-BoldMT” → („Times New Roman”, „Bold”).
fn family(base: &str) -> (String, String) {
    let s = match base.split_once('+') {
        Some((p, r)) if p.len() == 6 => r,
        _ => base,
    };
    let (name, style) = s.split_once(['-', ',']).unwrap_or((s, ""));
    let name = name.trim_end_matches("MT").trim_end_matches("PS");
    let mut out = String::new();
    let mut prev = ' ';
    for c in name.chars() {
        if c.is_uppercase() && prev.is_lowercase() {
            out.push(' ');
        }
        out.push(c);
        prev = c;
    }
    let l = style.to_lowercase();
    let style = match (l.contains("bold"), l.contains("ital") || l.contains("obl")) {
        (true, true) => "Bold Italic",
        (true, false) => "Bold",
        (false, true) => "Italic",
        _ => "Regular",
    };
    (out, style.to_string())
}

impl<'a> Font<'a> {
    pub fn read(doc: &'a Document, d: &'a Dictionary) -> Font<'a> {
        let subtype = d
            .get_deref(b"Subtype", doc)
            .and_then(Object::as_name)
            .unwrap_or(b"");
        let wide = subtype == b"Type0";
        let descendant = wide
            .then(|| {
                let a = d.get_deref(b"DescendantFonts", doc).ok()?.as_array().ok()?;
                doc.dereference(a.first()?).ok()?.1.as_dict().ok()
            })
            .flatten();
        let own = descendant.unwrap_or(d);
        let desc = own
            .get_deref(b"FontDescriptor", doc)
            .and_then(Object::as_dict)
            .ok();
        let num = |k: &[u8]| {
            desc.and_then(|x| x.get_deref(k, doc).ok()?.as_float_f64().ok())
                .filter(|v| v.is_finite())
        };
        let base = d
            .get_deref(b"BaseFont", doc)
            .and_then(Object::as_name)
            .map(|n| String::from_utf8_lossy(n).into_owned())
            .unwrap_or_default();
        let mut f = Font {
            program: Program::None,
            wide,
            widths: HashMap::new(),
            default_width: if wide {
                1.0
            } else {
                num(b"MissingWidth").unwrap_or(0.0) / 1000.0
            },
            names: vec![None; 256],
            chars: vec![None; 256],
            has_encoding: false,
            gids: None,
            text: d.get_font_encoding_with_limit(doc, 16 << 20).ok(),
            resources: d
                .get_deref(b"Resources", doc)
                .and_then(Object::as_dict)
                .ok(),
            family: family(&base),
            cap: num(b"CapHeight")
                .map(|v| v / 1000.0)
                .filter(|v| (0.3..=1.2).contains(v))
                .unwrap_or(0.7),
            cache: HashMap::new(),
        };
        if subtype == b"Type3" {
            f.type3(doc, d);
        } else {
            f.program = desc.and_then(|x| program(doc, x)).unwrap_or(Program::None);
        }
        if wide {
            f.cid(doc, d, own);
        } else {
            f.simple(doc, d);
        }
        f
    }

    fn type3(&mut self, doc: &Document, d: &Dictionary) {
        let m = d
            .get(b"FontMatrix")
            .map(|o| nums(doc, o))
            .unwrap_or_default();
        let m = <[f64; 6]>::try_from(m).unwrap_or([0.001, 0.0, 0.0, 0.001, 0.0, 0.0]);
        let procs = d
            .get_deref(b"CharProcs", doc)
            .and_then(Object::as_dict)
            .map(|p| {
                p.iter()
                    .filter_map(|(n, o)| Some((n.clone(), o.as_reference().ok()?)))
                    .collect()
            })
            .unwrap_or_default();
        self.program = Program::Type3(Affine::new(m), procs);
    }

    fn simple(&mut self, doc: &Document, d: &Dictionary) {
        let first = d
            .get_deref(b"FirstChar", doc)
            .and_then(Object::as_i64)
            .unwrap_or(0);
        // w Type 3 szerokości są w jednostkach fontu
        let k = match &self.program {
            Program::Type3(m, _) => m.as_coeffs()[0].abs(),
            _ => 0.001,
        };
        let w = d.get(b"Widths").map(|o| nums(doc, o)).unwrap_or_default();
        for (i, w) in w.iter().take(256).enumerate() {
            if let Ok(c) = u32::try_from(first.saturating_add(i as i64)) {
                self.widths.insert(c, w * k);
            }
        }
        if w.is_empty() && self.default_width == 0.0 {
            self.default_width = 0.5;
        }
        let enc = d.get_deref(b"Encoding", doc).ok();
        self.has_encoding = enc.is_some();
        let basis = match enc {
            Some(Object::Name(n)) => n.clone(),
            Some(Object::Dictionary(e)) => e
                .get_deref(b"BaseEncoding", doc)
                .and_then(Object::as_name)
                .map(<[u8]>::to_vec)
                .unwrap_or_else(|_| b"StandardEncoding".to_vec()),
            _ => b"StandardEncoding".to_vec(),
        };
        self.chars = table(doc, Object::Name(basis));
        let Some(Object::Dictionary(e)) = enc else {
            return;
        };
        let Ok(Object::Array(diff)) = e.get_deref(b"Differences", doc) else {
            return;
        };
        let mut code = 0usize;
        for o in diff.iter().take(1024) {
            match doc.dereference(o) {
                Ok((_, Object::Name(n))) => {
                    if code < 256 {
                        self.names[code] = Some(n.clone());
                    }
                    code += 1;
                }
                Ok((_, Object::Integer(i))) => code = usize::try_from(*i).unwrap_or(256),
                _ => {}
            }
        }
        // nazwy zamienia na znaki tablica z biblioteki PDF
        let mut list = vec![Object::Integer(0)];
        list.extend(
            self.names
                .iter()
                .map(|n| Object::Name(n.clone().unwrap_or_else(|| b".notdef".to_vec()))),
        );
        let mut e = Dictionary::new();
        e.set("Type", Object::Name(b"Encoding".to_vec()));
        e.set("Differences", Object::Array(list));
        let named = table(doc, Object::Dictionary(e));
        for (i, n) in self.names.iter().enumerate() {
            if let Some(n) = n {
                self.chars[i] = named[i].or_else(|| unicode_name(n));
            }
        }
    }

    fn cid(&mut self, doc: &Document, d: &Dictionary, own: &Dictionary) {
        if let Ok(w) = own.get_deref(b"DW", doc).and_then(Object::as_float_f64) {
            self.default_width = w / 1000.0;
        }
        if let Ok(Object::Array(a)) = own.get_deref(b"W", doc) {
            let a: Vec<&Object> = a
                .iter()
                .filter_map(|o| Some(doc.dereference(o).ok()?.1))
                .collect();
            let mut i = 0;
            while i + 1 < a.len() {
                let Ok(c) = a[i].as_i64().map(|c| c.clamp(0, 65535) as u32) else {
                    break;
                };
                if let Object::Array(_) = a[i + 1] {
                    for (k, w) in nums(doc, a[i + 1]).iter().enumerate() {
                        self.widths.insert(c + k as u32, w / 1000.0);
                    }
                    i += 2;
                } else if let (Ok(e), Some(Ok(w))) =
                    (a[i + 1].as_i64(), a.get(i + 2).map(|o| o.as_float_f64()))
                {
                    for c in c..=(e.clamp(0, 65535) as u32) {
                        self.widths.insert(c, w / 1000.0);
                    }
                    i += 3;
                } else {
                    break;
                }
            }
        }
        let identity = matches!(
            d.get_deref(b"Encoding", doc),
            Ok(Object::Name(n)) if n.starts_with(b"Identity")
        );
        if !identity {
            // inne tablice kodów: tylko tekst
            self.program = Program::None;
            return;
        }
        match &self.program {
            Program::TrueType(_) => {
                if let Ok(Object::Stream(s)) = own.get_deref(b"CIDToGIDMap", doc) {
                    if let Ok(m) = s.decompressed_content_with_limit(1 << 18) {
                        self.gids = Some(
                            m.as_chunks::<2>()
                                .0
                                .iter()
                                .enumerate()
                                .map(|(i, b)| (i as u32, u16::from_be_bytes([b[0], b[1]])))
                                .collect(),
                        );
                    }
                }
            }
            Program::Cff(data) => {
                if let Some(t) = cff::Table::parse(data) {
                    if t.glyph_cid(GlyphId(0)).is_some() {
                        self.gids = Some(
                            (0..t.number_of_glyphs())
                                .filter_map(|g| Some((u32::from(t.glyph_cid(GlyphId(g))?), g)))
                                .collect(),
                        );
                    }
                }
            }
            _ => {}
        }
    }

    /// Czy znaki mają kontury (inaczej trzeba wziąć sam tekst).
    pub fn drawable(&self) -> bool {
        !matches!(self.program, Program::None)
    }

    pub fn codes(&self, s: &[u8]) -> Vec<u32> {
        if self.wide {
            s.chunks(2)
                .map(|c| (u32::from(c[0]) << 8) | u32::from(*c.get(1).unwrap_or(&0)))
                .collect()
        } else {
            s.iter().map(|c| u32::from(*c)).collect()
        }
    }

    /// Szerokość znaku względem rozmiaru fontu.
    pub fn width(&self, code: u32) -> f64 {
        self.widths
            .get(&code)
            .copied()
            .unwrap_or(self.default_width)
    }

    /// Odstęp między słowami dotyczy jednobajtowego kodu 32.
    pub fn is_space(&self, code: u32) -> bool {
        !self.wide && code == 32
    }

    pub fn string(&self, s: &[u8]) -> String {
        let by_table = || -> String {
            self.codes(s)
                .iter()
                .filter_map(|c| self.chars.get(*c as usize).copied().flatten())
                .collect()
        };
        let t = match &self.text {
            Some(e) => e.bytes_to_string(s).unwrap_or_else(|_| by_table()),
            None => by_table(),
        };
        t.chars()
            .filter(|c| !c.is_control() && *c != '\u{fffd}')
            .collect()
    }

    pub fn glyph(&mut self, code: u32) -> Glyph {
        if let Program::Type3(m, procs) = &self.program {
            return self
                .names
                .get(code as usize)
                .and_then(|n| procs.get(n.as_ref()?))
                .map_or(Glyph::Missing, |id| Glyph::Stream(*id, *m));
        }
        if let Some(p) = self.cache.get(&code) {
            return Glyph::Outline(p.clone());
        }
        let p = Rc::new(self.outline(code).unwrap_or_default());
        self.cache.insert(code, p.clone());
        Glyph::Outline(p)
    }

    /// Kontur w jednostkach rozmiaru fontu.
    fn outline(&self, code: u32) -> Option<BezPath> {
        let mut pen = Pen(BezPath::new());
        match &self.program {
            Program::TrueType(data) => {
                let face = Face::parse(data, 0).ok()?;
                let g = if self.wide {
                    self.cid_glyph(code)?
                } else {
                    self.truetype_glyph(&face, code)?
                };
                face.outline_glyph(g, &mut pen)?;
                pen.0
                    .apply_affine(Affine::scale(1.0 / f64::from(face.units_per_em())));
            }
            Program::Cff(data) => {
                let t = cff::Table::parse(data)?;
                let g = if self.wide {
                    self.cid_glyph(code)?
                } else {
                    self.cff_glyph(&t, code)?
                };
                t.outline(g, &mut pen).ok()?;
                let k = f64::from(t.matrix().sx);
                pen.0
                    .apply_affine(Affine::scale(if k > 0.0 { k } else { 0.001 }));
            }
            _ => return None,
        }
        Some(pen.0)
    }

    fn cid_glyph(&self, cid: u32) -> Option<GlyphId> {
        match &self.gids {
            Some(m) => m.get(&cid).map(|g| GlyphId(*g)),
            None => u16::try_from(cid).ok().map(GlyphId),
        }
    }

    fn truetype_glyph(&self, face: &Face, code: u32) -> Option<GlyphId> {
        let c = self.chars[code as usize & 255];
        let sub = |platform: PlatformId, encoding: u16, v: u32| {
            face.tables()
                .cmap?
                .subtables
                .into_iter()
                .find(|s| s.platform_id == platform && s.encoding_id == encoding)?
                .glyph_index(v)
                .filter(|g| g.0 != 0)
        };
        let unicode = || face.glyph_index(c?).filter(|g| g.0 != 0);
        let direct = || {
            sub(PlatformId::Windows, 0, 0xF000 + code)
                .or_else(|| sub(PlatformId::Windows, 0, code))
                .or_else(|| sub(PlatformId::Macintosh, 0, code))
        };
        let named = || {
            let n = std::str::from_utf8(self.names[code as usize & 255].as_ref()?).ok()?;
            face.glyph_index_by_name(n)
        };
        if self.has_encoding {
            unicode().or_else(named).or_else(direct)
        } else {
            direct().or_else(unicode)
        }
    }

    fn cff_glyph(&self, t: &cff::Table, code: u32) -> Option<GlyphId> {
        let i = code as usize & 255;
        if let Some(n) = &self.names[i] {
            return t.glyph_index_by_name(std::str::from_utf8(n).ok()?);
        }
        if !self.has_encoding {
            return t.glyph_index(i as u8);
        }
        // kodowanie bazowe: znak → nazwa glifu, porównywana przez tę samą tablicę nazw
        let c = self.chars[i]?;
        let mut buf = [0; 4];
        t.glyph_index_by_name(c.encode_utf8(&mut buf))
            .or_else(|| self.by_char(t, c))
            .or_else(|| t.glyph_index(i as u8))
    }

    fn by_char(&self, t: &cff::Table, c: char) -> Option<GlyphId> {
        (0..t.number_of_glyphs())
            .map(GlyphId)
            .find(|g| t.glyph_name(*g).is_some_and(|n| glyph_char(n) == Some(c)))
    }
}

/// Znak o standardowej nazwie glifu; litery i cyfry nazywają się same albo słowem.
fn glyph_char(n: &str) -> Option<char> {
    let mut it = n.chars();
    if let (Some(c), None) = (it.next(), it.next()) {
        return Some(c);
    }
    NAMES
        .iter()
        .find(|(k, _)| *k == n)
        .map(|(_, c)| *c)
        .or_else(|| unicode_name(n.as_bytes()))
}

/// Nazwy znaków WinAnsi i polskich liter (Adobe Glyph List, publiczna specyfikacja).
const NAMES: &[(&str, char)] = &[
    ("space", ' '),
    ("exclam", '!'),
    ("quotedbl", '"'),
    ("numbersign", '#'),
    ("dollar", '$'),
    ("percent", '%'),
    ("ampersand", '&'),
    ("quotesingle", '\''),
    ("parenleft", '('),
    ("parenright", ')'),
    ("asterisk", '*'),
    ("plus", '+'),
    ("comma", ','),
    ("hyphen", '-'),
    ("period", '.'),
    ("slash", '/'),
    ("zero", '0'),
    ("one", '1'),
    ("two", '2'),
    ("three", '3'),
    ("four", '4'),
    ("five", '5'),
    ("six", '6'),
    ("seven", '7'),
    ("eight", '8'),
    ("nine", '9'),
    ("colon", ':'),
    ("semicolon", ';'),
    ("less", '<'),
    ("equal", '='),
    ("greater", '>'),
    ("question", '?'),
    ("at", '@'),
    ("bracketleft", '['),
    ("backslash", '\\'),
    ("bracketright", ']'),
    ("asciicircum", '^'),
    ("underscore", '_'),
    ("grave", '`'),
    ("braceleft", '{'),
    ("bar", '|'),
    ("braceright", '}'),
    ("asciitilde", '~'),
    ("Euro", '€'),
    ("quotesinglbase", '‚'),
    ("florin", 'ƒ'),
    ("quotedblbase", '„'),
    ("ellipsis", '…'),
    ("dagger", '†'),
    ("daggerdbl", '‡'),
    ("circumflex", 'ˆ'),
    ("perthousand", '‰'),
    ("Scaron", 'Š'),
    ("guilsinglleft", '‹'),
    ("OE", 'Œ'),
    ("Zcaron", 'Ž'),
    ("quoteleft", '‘'),
    ("quoteright", '’'),
    ("quotedblleft", '“'),
    ("quotedblright", '”'),
    ("bullet", '•'),
    ("endash", '–'),
    ("emdash", '—'),
    ("tilde", '˜'),
    ("trademark", '™'),
    ("scaron", 'š'),
    ("guilsinglright", '›'),
    ("oe", 'œ'),
    ("zcaron", 'ž'),
    ("Ydieresis", 'Ÿ'),
    ("exclamdown", '¡'),
    ("cent", '¢'),
    ("sterling", '£'),
    ("currency", '¤'),
    ("yen", '¥'),
    ("brokenbar", '¦'),
    ("section", '§'),
    ("dieresis", '¨'),
    ("copyright", '©'),
    ("ordfeminine", 'ª'),
    ("guillemotleft", '«'),
    ("logicalnot", '¬'),
    ("registered", '®'),
    ("macron", '¯'),
    ("degree", '°'),
    ("plusminus", '±'),
    ("twosuperior", '²'),
    ("threesuperior", '³'),
    ("acute", '´'),
    ("mu", 'µ'),
    ("paragraph", '¶'),
    ("periodcentered", '·'),
    ("cedilla", '¸'),
    ("onesuperior", '¹'),
    ("ordmasculine", 'º'),
    ("guillemotright", '»'),
    ("onequarter", '¼'),
    ("onehalf", '½'),
    ("threequarters", '¾'),
    ("questiondown", '¿'),
    ("Agrave", 'À'),
    ("Aacute", 'Á'),
    ("Acircumflex", 'Â'),
    ("Atilde", 'Ã'),
    ("Adieresis", 'Ä'),
    ("Aring", 'Å'),
    ("AE", 'Æ'),
    ("Ccedilla", 'Ç'),
    ("Egrave", 'È'),
    ("Eacute", 'É'),
    ("Ecircumflex", 'Ê'),
    ("Edieresis", 'Ë'),
    ("Igrave", 'Ì'),
    ("Iacute", 'Í'),
    ("Icircumflex", 'Î'),
    ("Idieresis", 'Ï'),
    ("Eth", 'Ð'),
    ("Ntilde", 'Ñ'),
    ("Ograve", 'Ò'),
    ("Oacute", 'Ó'),
    ("Ocircumflex", 'Ô'),
    ("Otilde", 'Õ'),
    ("Odieresis", 'Ö'),
    ("multiply", '×'),
    ("Oslash", 'Ø'),
    ("Ugrave", 'Ù'),
    ("Uacute", 'Ú'),
    ("Ucircumflex", 'Û'),
    ("Udieresis", 'Ü'),
    ("Yacute", 'Ý'),
    ("Thorn", 'Þ'),
    ("germandbls", 'ß'),
    ("agrave", 'à'),
    ("aacute", 'á'),
    ("acircumflex", 'â'),
    ("atilde", 'ã'),
    ("adieresis", 'ä'),
    ("aring", 'å'),
    ("ae", 'æ'),
    ("ccedilla", 'ç'),
    ("egrave", 'è'),
    ("eacute", 'é'),
    ("ecircumflex", 'ê'),
    ("edieresis", 'ë'),
    ("igrave", 'ì'),
    ("iacute", 'í'),
    ("icircumflex", 'î'),
    ("idieresis", 'ï'),
    ("eth", 'ð'),
    ("ntilde", 'ñ'),
    ("ograve", 'ò'),
    ("oacute", 'ó'),
    ("ocircumflex", 'ô'),
    ("otilde", 'õ'),
    ("odieresis", 'ö'),
    ("divide", '÷'),
    ("oslash", 'ø'),
    ("ugrave", 'ù'),
    ("uacute", 'ú'),
    ("ucircumflex", 'û'),
    ("udieresis", 'ü'),
    ("yacute", 'ý'),
    ("thorn", 'þ'),
    ("ydieresis", 'ÿ'),
    ("fi", 'ﬁ'),
    ("fl", 'ﬂ'),
    ("Aogonek", 'Ą'),
    ("aogonek", 'ą'),
    ("Cacute", 'Ć'),
    ("cacute", 'ć'),
    ("Eogonek", 'Ę'),
    ("eogonek", 'ę'),
    ("Lslash", 'Ł'),
    ("lslash", 'ł'),
    ("Nacute", 'Ń'),
    ("nacute", 'ń'),
    ("Sacute", 'Ś'),
    ("sacute", 'ś'),
    ("Zacute", 'Ź'),
    ("zacute", 'ź'),
    ("Zdotaccent", 'Ż'),
    ("zdotaccent", 'ż'),
];

fn program(doc: &Document, desc: &Dictionary) -> Option<Program> {
    let load = |k: &[u8]| {
        desc.get_deref(k, doc)
            .ok()?
            .as_stream()
            .ok()?
            .decompressed_content_with_limit(MAX_FONT)
            .ok()
    };
    if let Some(b) = load(b"FontFile2").or_else(|| load(b"FontFile3")) {
        // font OpenType z konturami CFF: potrzebna jest sama tablica CFF
        if let Ok(raw) = ttf_parser::RawFace::parse(&b, 0) {
            if let Some(t) = raw.table(Tag::from_bytes(b"CFF ")) {
                return Some(Program::Cff(t.to_vec()));
            }
            return Face::parse(&b, 0).is_ok().then_some(Program::TrueType(b));
        }
        return cff::Table::parse(&b).is_some().then_some(Program::Cff(b));
    }
    None
}
