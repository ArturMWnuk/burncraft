//! Biblioteka materiałów: wpisy, wyszukiwanie, drzewo, łączenie (ADR 0016 §1–3).

use std::collections::BTreeMap;

use bc_doc::{CutOverride, Layer, LayerMode, LayerParams};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Wersja pliku `materials.json`.
pub const LIBRARY_SCHEMA: u32 = 1;

/// Typ źródła lasera (REQ-07-084).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Co2,
    Diode,
    Fiber,
    Uv,
    Ir,
    Other,
}

impl Source {
    pub const ALL: [(Source, &'static str); 6] = [
        (Source::Co2, "co2"),
        (Source::Diode, "diode"),
        (Source::Fiber, "fiber"),
        (Source::Uv, "uv"),
        (Source::Ir, "ir"),
        (Source::Other, "other"),
    ];

    pub fn as_str(self) -> &'static str {
        Source::ALL
            .iter()
            .find(|(s, _)| *s == self)
            .expect("źródło")
            .1
    }

    pub fn parse(s: &str) -> Option<Source> {
        Source::ALL
            .iter()
            .find(|(_, n)| n.eq_ignore_ascii_case(s))
            .map(|(s, _)| *s)
    }
}

fn d_power() -> f64 {
    20.0
}
fn one() -> u32 {
    1
}
fn yes() -> bool {
    true
}

/// Ustawienia cięcia wpisu: to, co warstwa ma poza nazwą, kolorem i widocznością.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub mode: LayerMode,
    /// mm/s
    pub speed: f64,
    /// %
    #[serde(default = "d_power")]
    pub power_max: f64,
    /// %
    #[serde(default)]
    pub power_min: f64,
    #[serde(default = "one")]
    pub passes: u32,
    #[serde(default = "yes")]
    pub air_assist: bool,
    /// Parametry cięcia jak w `layer.params` (bez makr G-code, priorytetu i pauzy).
    #[serde(default)]
    pub params: LayerParams,
}

impl Settings {
    /// Ustawienia warstwy, z własnymi ustawieniami obiektu (`cut`), gdy są.
    pub fn from_layer(l: &Layer, cut: Option<&CutOverride>) -> Settings {
        let mut l = l.clone();
        if let Some(c) = cut {
            c.apply(&mut l);
        }
        let mut s = Settings {
            mode: l.mode,
            speed: l.speed,
            power_max: l.power_max,
            power_min: l.power_min,
            passes: l.passes,
            air_assist: l.air_assist,
            params: l.params,
        };
        s.strip();
        s
    }

    /// Usuwa pola, których biblioteka nie przechowuje. `true` = były makra G-code.
    pub fn strip(&mut self) -> bool {
        let p = &mut self.params;
        let had = !p.gcode_pre.is_empty() || !p.gcode_post.is_empty();
        p.gcode_pre.clear();
        p.gcode_post.clear();
        p.priority = 0;
        p.pause_message = None;
        had
    }

    /// Ustawia warstwę; nazwa, kolor, wyjście, makra, priorytet i pauza zostają.
    pub fn apply(&self, l: &mut Layer) {
        l.mode = self.mode;
        l.speed = self.speed;
        l.power_max = self.power_max;
        l.power_min = self.power_min;
        l.passes = self.passes;
        l.air_assist = self.air_assist;
        l.params = LayerParams {
            gcode_pre: std::mem::take(&mut l.params.gcode_pre),
            gcode_post: std::mem::take(&mut l.params.gcode_post),
            priority: l.params.priority,
            pause_message: l.params.pause_message.take(),
            ..self.params.clone()
        };
    }

    pub fn validate(&self) -> Result<(), String> {
        CutOverride {
            speed: Some(self.speed),
            power_max: Some(self.power_max),
            power_min: Some(self.power_min),
            passes: Some(self.passes),
            ..Default::default()
        }
        .validate()?;
        if self.power_min > self.power_max {
            return Err("power_min nie może przekraczać power_max".into());
        }
        self.params.validate()
    }
}

/// Wpis biblioteki: materiał → grubość → operacja.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    /// Nadaje program; nie zmienia się przy edycji.
    #[serde(default)]
    pub id: String,
    pub material: String,
    /// mm; brak = dowolna grubość (np. grawer).
    #[serde(default)]
    pub thickness: Option<f64>,
    pub operation: String,
    /// Nazwa profilu urządzenia; brak = dowolne.
    #[serde(default)]
    pub device: Option<String>,
    #[serde(default)]
    pub source: Option<Source>,
    /// Ogniskowa soczewki, mm.
    #[serde(default)]
    pub lens_focal: Option<f64>,
    #[serde(default)]
    pub note: String,
    /// Nazwy zdjęć (`material.photo`).
    #[serde(default)]
    pub photos: Vec<String>,
    pub settings: Settings,
    /// Czas ostatniej zmiany (ms od epoki).
    #[serde(default)]
    pub modified_ms: u64,
}

impl Entry {
    /// Porządkuje teksty i sprawdza zakresy.
    pub fn normalize(&mut self) -> Result<(), String> {
        self.material = self.material.trim().to_string();
        self.operation = self.operation.trim().to_string();
        self.device = self
            .device
            .take()
            .map(|d| d.trim().to_string())
            .filter(|d| !d.is_empty());
        for (n, v) in [("material", &self.material), ("operation", &self.operation)] {
            if v.is_empty() || v.chars().count() > 200 {
                return Err(format!("{n}: 1–200 znaków"));
            }
        }
        for (n, v) in [
            ("thickness", self.thickness),
            ("lens_focal", self.lens_focal),
        ] {
            if v.is_some_and(|v| !(v > 0.0 && v <= 10_000.0)) {
                return Err(format!("{n}: > 0 mm"));
            }
        }
        if self.note.chars().count() > 20_000 {
            return Err("note: najwyżej 20 000 znaków".into());
        }
        if let Some(p) = self.photos.iter().find(|p| !valid_photo_name(p)) {
            return Err(format!("photos: zła nazwa {p}"));
        }
        self.settings
            .validate()
            .map_err(|e| format!("settings: {e}"))
    }

    fn sort_key(&self) -> (String, i64, String, String, String) {
        (
            fold(&self.material),
            self.thickness.map_or(-1, |t| (t * 1000.0).round() as i64),
            fold(&self.operation),
            fold(self.device.as_deref().unwrap_or("")),
            self.id.clone(),
        )
    }

    /// Klucz łączenia wpisów z różnych komputerów.
    fn key(&self) -> (String, i64, String, String, Option<&'static str>, i64) {
        let mm = |v: Option<f64>| v.map_or(-1, |t| (t * 1000.0).round() as i64);
        (
            self.material.to_lowercase(),
            mm(self.thickness),
            self.operation.to_lowercase(),
            self.device.clone().unwrap_or_default().to_lowercase(),
            self.source.map(Source::as_str),
            mm(self.lens_focal),
        )
    }

    /// Ta sama treść (bez identyfikatora i czasu zmiany).
    fn same(&self, o: &Entry) -> bool {
        Entry {
            id: String::new(),
            modified_ms: 0,
            ..self.clone()
        } == Entry {
            id: String::new(),
            modified_ms: 0,
            ..o.clone()
        }
    }

    /// Wszystkie słowa zapytania pasują; liczba (też `3mm`, `0,5`) to grubość.
    pub fn matches(&self, query: &str) -> bool {
        let hay = fold(&format!(
            "{} {} {} {} {}",
            self.material,
            self.operation,
            self.device.as_deref().unwrap_or(""),
            self.source.map_or("", Source::as_str),
            self.note
        ));
        fold(query).split_whitespace().all(|w| {
            let n = w.trim_end_matches("mm").replace(',', ".");
            if w == "mm" {
                return true;
            }
            match n.parse::<f64>() {
                Ok(v) => {
                    self.thickness.is_some_and(|t| (t - v).abs() < 1e-6) || {
                        // liczba w nazwie, np. „6061” albo „10 W”
                        hay.split(|c: char| !c.is_alphanumeric()).any(|x| x == w)
                    }
                }
                Err(_) => hay.contains(w),
            }
        })
    }
}

/// Małe litery bez polskich znaków — do wyszukiwania.
pub fn fold(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| match c {
            'ą' => 'a',
            'ć' => 'c',
            'ę' => 'e',
            'ł' => 'l',
            'ń' => 'n',
            'ó' => 'o',
            'ś' => 's',
            'ź' | 'ż' => 'z',
            c => c,
        })
        .collect()
}

/// Nazwa zdjęcia: skrót treści i rozszerzenie.
pub fn valid_photo_name(n: &str) -> bool {
    bc_doc::valid_note_image_name(n)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Library {
    pub schema: u32,
    pub entries: Vec<Entry>,
}

impl Default for Library {
    fn default() -> Self {
        Library {
            schema: LIBRARY_SCHEMA,
            entries: Vec::new(),
        }
    }
}

/// Operacja w drzewie.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct TreeOperation {
    pub operation: String,
    pub id: String,
    pub device: Option<String>,
    pub source: Option<Source>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct TreeThickness {
    /// mm; brak = dowolna
    pub thickness: Option<f64>,
    pub operations: Vec<TreeOperation>,
}

/// Drzewo materiał → grubość → operacja (REQ-07-083).
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct TreeMaterial {
    pub material: String,
    pub thicknesses: Vec<TreeThickness>,
}

pub fn tree(entries: &[Entry]) -> Vec<TreeMaterial> {
    let mut sorted: Vec<&Entry> = entries.iter().collect();
    sorted.sort_by_key(|e| e.sort_key());
    let mut out: Vec<TreeMaterial> = Vec::new();
    for e in sorted {
        if out
            .last()
            .is_none_or(|m| fold(&m.material) != fold(&e.material))
        {
            out.push(TreeMaterial {
                material: e.material.clone(),
                thicknesses: Vec::new(),
            });
        }
        let th = &mut out.last_mut().expect("materiał").thicknesses;
        if th.last().is_none_or(|t| t.thickness != e.thickness) {
            th.push(TreeThickness {
                thickness: e.thickness,
                operations: Vec::new(),
            });
        }
        th.last_mut()
            .expect("grubość")
            .operations
            .push(TreeOperation {
                operation: e.operation.clone(),
                id: e.id.clone(),
                device: e.device.clone(),
                source: e.source,
            });
    }
    out
}

/// Co zrobić z wpisem różnym od mojego.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Conflict {
    /// Zostaw mój.
    #[default]
    Keep,
    /// Weź z pliku.
    Replace,
    /// Weź nowszy.
    Newer,
    /// Dodaj jako osobny wpis.
    Both,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, JsonSchema)]
pub struct ConflictInfo {
    /// Id mojego wpisu.
    pub id: String,
    pub material: String,
    pub thickness: Option<f64>,
    pub operation: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, JsonSchema)]
pub struct MergeReport {
    pub added: usize,
    pub updated: usize,
    /// Różne, ale zostawione bez zmian.
    pub kept: usize,
    /// Takie same jak w bibliotece.
    pub unchanged: usize,
    /// Wpisy różne w pliku i w bibliotece.
    pub conflicts: Vec<ConflictInfo>,
}

/// Wpis zmieniony po obu stronach od ostatniej synchronizacji.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SyncPolicy {
    /// Zostaje nowszy.
    #[default]
    Newer,
    /// Zostaje mój.
    Mine,
    /// Zostaje wspólny.
    Theirs,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, JsonSchema)]
pub struct SyncCount {
    pub added: usize,
    pub updated: usize,
    pub deleted: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, JsonSchema)]
pub struct SyncReport {
    /// Zmiany w mojej bibliotece.
    pub received: SyncCount,
    /// Zmiany we wspólnej bibliotece.
    pub sent: SyncCount,
    /// Wpisy zmienione po obu stronach.
    pub conflicts: Vec<ConflictInfo>,
}

fn count(from: &Library, to: &Library) -> SyncCount {
    let mut c = SyncCount::default();
    for e in &to.entries {
        match from.find(&e.id) {
            None => c.added += 1,
            Some(o) if !o.same(e) => c.updated += 1,
            _ => {}
        }
    }
    c.deleted = from
        .entries
        .iter()
        .filter(|e| to.find(&e.id).is_none())
        .count();
    c
}

impl Library {
    /// Łączy moją i wspólną bibliotekę, znając stan po ostatniej synchronizacji (`base`).
    /// Zmiana wygrywa z usunięciem, więc niczyja praca nie ginie.
    pub fn merge3(
        base: &Library,
        mine: &Library,
        theirs: &Library,
        policy: SyncPolicy,
    ) -> (Library, SyncReport) {
        let mut mine = mine.clone();
        // ten sam wpis dodany osobno na dwóch komputerach: zostaje wspólny identyfikator
        let known: Vec<String> = mine.entries.iter().map(|e| e.id.clone()).collect();
        let mut taken = std::collections::BTreeSet::new();
        for e in &mut mine.entries {
            if base.find(&e.id).is_some() || theirs.find(&e.id).is_some() {
                continue;
            }
            let twin = theirs.entries.iter().find(|t| {
                t.same(e)
                    && !known.contains(&t.id)
                    && base.find(&t.id).is_none()
                    && !taken.contains(&t.id)
            });
            if let Some(t) = twin {
                taken.insert(t.id.clone());
                *e = t.clone();
            }
        }
        let ids: std::collections::BTreeSet<&String> = mine
            .entries
            .iter()
            .chain(&theirs.entries)
            .map(|e| &e.id)
            .collect();
        let same = |a: Option<&Entry>, b: Option<&Entry>| match (a, b) {
            (Some(a), Some(b)) => a.same(b),
            (None, None) => true,
            _ => false,
        };
        let mut out = Library::default();
        let mut rep = SyncReport::default();
        for id in ids {
            let (b, m, t) = (base.find(id), mine.find(id), theirs.find(id));
            let keep = if same(m, t) || same(m, b) {
                t
            } else if same(t, b) {
                m
            } else {
                let e = m.or(t).expect("wpis po którejś stronie");
                rep.conflicts.push(ConflictInfo {
                    id: e.id.clone(),
                    material: e.material.clone(),
                    thickness: e.thickness,
                    operation: e.operation.clone(),
                });
                match (m, t) {
                    (Some(a), Some(c)) => Some(match policy {
                        SyncPolicy::Mine => a,
                        SyncPolicy::Theirs => c,
                        SyncPolicy::Newer if a.modified_ms > c.modified_ms => a,
                        SyncPolicy::Newer => c,
                    }),
                    _ => Some(e),
                }
            };
            out.entries.extend(keep.cloned());
        }
        out.sort();
        rep.received = count(&mine, &out);
        rep.sent = count(theirs, &out);
        (out, rep)
    }

    pub fn sort(&mut self) {
        self.entries.sort_by_key(|e| e.sort_key());
    }

    pub fn find(&self, id: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.id == id)
    }

    /// Dodaje wpis albo zastępuje wpis o tym samym id.
    pub fn put(&mut self, e: Entry) {
        match self.entries.iter_mut().find(|x| x.id == e.id) {
            Some(x) => *x = e,
            None => self.entries.push(e),
        }
        self.sort();
    }

    /// Łączy wpisy z pliku (REQ-07-089). `new_id` nadaje identyfikatory.
    pub fn merge(
        &mut self,
        entries: Vec<Entry>,
        conflict: Conflict,
        mut new_id: impl FnMut() -> String,
    ) -> MergeReport {
        let mut rep = MergeReport::default();
        for mut e in entries {
            // „oba”: ponowne wczytanie tego samego pliku nie mnoży kopii
            if conflict == Conflict::Both && self.entries.iter().any(|x| x.same(&e)) {
                rep.unchanged += 1;
                continue;
            }
            let at = self
                .entries
                .iter()
                .position(|x| !e.id.is_empty() && x.id == e.id)
                .or_else(|| {
                    let k = e.key();
                    // identyczny ma pierwszeństwo przed innym o tym samym kluczu
                    self.entries
                        .iter()
                        .position(|x| x.same(&e))
                        .or_else(|| self.entries.iter().position(|x| x.key() == k))
                });
            let Some(i) = at else {
                if e.id.is_empty() {
                    e.id = new_id();
                }
                self.entries.push(e);
                rep.added += 1;
                continue;
            };
            let mine = &mut self.entries[i];
            if mine.same(&e) {
                rep.unchanged += 1;
                continue;
            }
            rep.conflicts.push(ConflictInfo {
                id: mine.id.clone(),
                material: mine.material.clone(),
                thickness: mine.thickness,
                operation: mine.operation.clone(),
            });
            let take = match conflict {
                Conflict::Keep => false,
                Conflict::Replace => true,
                Conflict::Newer => e.modified_ms > mine.modified_ms,
                Conflict::Both => {
                    e.id = new_id();
                    self.entries.push(e);
                    rep.added += 1;
                    continue;
                }
            };
            if take {
                e.id = mine.id.clone();
                *mine = e;
                rep.updated += 1;
            } else {
                rep.kept += 1;
            }
        }
        self.sort();
        rep
    }

    /// Zdjęcia używane przez wpisy → liczba użyć.
    pub fn photo_uses(&self) -> BTreeMap<&str, usize> {
        let mut m = BTreeMap::new();
        for p in self.entries.iter().flat_map(|e| &e.photos) {
            *m.entry(p.as_str()).or_insert(0) += 1;
        }
        m
    }
}
