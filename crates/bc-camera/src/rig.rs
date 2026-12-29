//! Kamery z ustawieniami, zebrane zdjęcia wzorca i nakładka na obszar roboczy.
//!
//! Zakładki współdzielą jeden [`RigHandle`]. Ustawienia trafiają do `cameras.json` obok
//! preferencji; obrazy zostają tylko w pamięci.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use crate::align::{bed_image, Bed, Look, Mosaic, Rgba};
use crate::config::{Camera, Config, OverlayLook, MAX_CAMERAS};
use crate::detect::Pattern;
use crate::frame::Frame;
use crate::lens::{View, MAX_VIEWS};
use crate::math::P2;
use crate::stream::{Grab, Hub};
use crate::CameraError;

pub type RigHandle = Arc<Mutex<Rig>>;

const FILE: &str = "cameras.json";
/// Dłuższy bok obrazu stołu, piksele.
pub const BED_SIDE: u32 = 2048;

/// Zdjęcia wzorca zebrane do kalibracji.
#[derive(Debug, Clone)]
pub struct Views {
    pub pattern: Pattern,
    pub size: [u32; 2],
    pub views: Vec<View>,
}

/// Obraz stołu pokazywany pod projektem.
#[derive(Debug, Clone)]
pub struct Overlay {
    /// Bez rozmycia.
    image: Arc<Rgba>,
    pub png: Arc<Vec<u8>>,
    pub bed: Bed,
    /// Rośnie przy każdej zmianie obrazu.
    pub version: u64,
    pub cameras: Vec<String>,
}

impl Overlay {
    /// Obraz bez rozmycia.
    pub fn image(&self) -> Arc<Rgba> {
        self.image.clone()
    }
}

#[derive(Default)]
pub struct Rig {
    cfg: Config,
    dir: Option<PathBuf>,
    changed: bool,
    hub: Hub,
    views: BTreeMap<String, Views>,
    overlay: Option<Overlay>,
    version: u64,
    /// Trwające skanowanie stołu kamerą na głowicy.
    pub scan: Option<Scan>,
    /// Pusty stół do porównania przy szukaniu materiału: obszar i obraz.
    pub empty: Option<([f64; 4], Arc<Rgba>)>,
}

/// Skanowanie stołu: zdjęcia z kolejnych położeń głowicy składane w jeden obraz.
pub struct Scan {
    pub camera: String,
    pub mosaic: Mosaic,
    pub shots: usize,
}

/// Blokada odporna na przerwane polecenie.
pub fn lock(h: &RigHandle) -> MutexGuard<'_, Rig> {
    h.lock().unwrap_or_else(|e| e.into_inner())
}

impl Rig {
    pub fn config(&self) -> &Config {
        &self.cfg
    }

    /// Ustawienia do zmiany; zostaną zapisane po poleceniu.
    pub fn edit(&mut self) -> &mut Config {
        self.changed = true;
        &mut self.cfg
    }

    /// Wczytuje ustawienia z katalogu preferencji (raz dla danego katalogu). Nieczytelny plik
    /// zostaje pod nazwą `cameras.json.bad`, żeby zapis nie skasował kalibracji.
    pub fn open(&mut self, dir: &Path) {
        if self.dir.as_deref() == Some(dir) {
            return;
        }
        *self = Rig {
            dir: Some(dir.to_path_buf()),
            ..Rig::default()
        };
        let f = dir.join(FILE);
        if let Ok(b) = std::fs::read(&f) {
            match serde_json::from_slice(&b) {
                Ok(c) => self.cfg = c,
                Err(_) => {
                    let _ = std::fs::rename(&f, dir.join(format!("{FILE}.bad")));
                }
            }
        }
    }

    /// Zapisuje zmienione ustawienia.
    pub fn store(&mut self) -> std::io::Result<()> {
        let (true, Some(dir)) = (self.changed, &self.dir) else {
            return Ok(());
        };
        std::fs::create_dir_all(dir)?;
        let tmp = dir.join(format!("{FILE}.tmp"));
        std::fs::write(&tmp, serde_json::to_vec_pretty(&self.cfg)?)?;
        std::fs::rename(&tmp, dir.join(FILE))?;
        self.changed = false;
        Ok(())
    }

    pub fn camera(&self, name: &str) -> Result<&Camera, CameraError> {
        self.cfg
            .cameras
            .iter()
            .find(|c| c.name == name)
            .ok_or_else(|| CameraError::NotFound(format!("nie ma kamery „{name}”")))
    }

    pub fn camera_mut(&mut self, name: &str) -> Result<&mut Camera, CameraError> {
        self.camera(name)?;
        let c = self.edit().cameras.iter_mut().find(|c| c.name == name);
        Ok(c.expect("sprawdzone"))
    }

    /// Kamery urządzenia `device`.
    pub fn of_device(&self, device: Option<&str>) -> Vec<&Camera> {
        self.cfg
            .cameras
            .iter()
            .filter(|c| c.device.is_none() || c.device.as_deref() == device)
            .collect()
    }

    /// Wskazana kamera albo jedyna kamera urządzenia.
    pub fn choose(&self, name: Option<&str>, device: Option<&str>) -> Result<&Camera, CameraError> {
        if let Some(n) = name {
            return self.camera(n);
        }
        let all = self.of_device(device);
        match all[..] {
            [c] => Ok(c),
            [] => Err(CameraError::NotFound(
                "nie ma żadnej kamery — dodaj ją w oknie Kamera".into(),
            )),
            _ => Err(CameraError::Invalid(format!(
                "camera: wybierz jedną z kamer: {}",
                all.iter()
                    .map(|c| c.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ))),
        }
    }

    /// Dodaje kamerę albo zmienia istniejącą. `old` = dotychczasowa nazwa.
    pub fn put(&mut self, old: Option<&str>, c: Camera) -> Result<(), CameraError> {
        c.validate()?;
        let at = match old {
            Some(o) => {
                self.camera(o)?;
                self.cfg.cameras.iter().position(|k| k.name == o)
            }
            None => None,
        };
        if self
            .cfg
            .cameras
            .iter()
            .enumerate()
            .any(|(i, k)| k.name == c.name && Some(i) != at)
        {
            return Err(CameraError::Invalid(format!(
                "kamera „{}” już istnieje",
                c.name
            )));
        }
        match at {
            Some(i) => {
                let before = std::mem::replace(&mut self.edit().cameras[i], c.clone());
                if before.source != c.source || before.name != c.name {
                    self.hub.close(&before.name);
                    self.views.remove(&before.name);
                }
            }
            None if self.cfg.cameras.len() >= MAX_CAMERAS => {
                return Err(CameraError::Invalid(format!(
                    "można zapisać najwyżej {MAX_CAMERAS} kamer"
                )))
            }
            None => self.edit().cameras.push(c),
        }
        Ok(())
    }

    pub fn remove(&mut self, name: &str) -> Result<(), CameraError> {
        self.camera(name)?;
        self.hub.close(name);
        self.views.remove(name);
        self.edit().cameras.retain(|c| c.name != name);
        Ok(())
    }

    /// Prośba o klatkę; czekaj na nią po zwolnieniu blokady.
    pub fn grab(&mut self, name: &str, after: Option<u64>) -> Result<Grab, CameraError> {
        let c = self.camera(name)?;
        let (source, settings) = (c.source.clone(), c.settings.clone());
        Ok(self.hub.grab(name, &source, &settings, after))
    }

    pub fn is_open(&self, name: &str) -> bool {
        self.hub.is_open(name)
    }

    pub fn views(&self, name: &str) -> Option<&Views> {
        self.views.get(name)
    }

    /// Dodaje zdjęcie wzorca; zmiana wzorca albo rozdzielczości zaczyna zbieranie od nowa.
    pub fn add_view(
        &mut self,
        name: &str,
        pattern: Pattern,
        size: [u32; 2],
        view: View,
    ) -> Result<&Views, CameraError> {
        let v = self.views.entry(name.to_string()).or_insert(Views {
            pattern,
            size,
            views: Vec::new(),
        });
        if v.pattern != pattern || v.size != size {
            *v = Views {
                pattern,
                size,
                views: Vec::new(),
            };
        }
        if v.views.len() >= MAX_VIEWS {
            return Err(CameraError::Invalid(format!(
                "wystarczy {MAX_VIEWS} zdjęć — policz kalibrację albo wyczyść listę"
            )));
        }
        v.views.push(view);
        Ok(v)
    }

    pub fn clear_views(&mut self, name: &str) {
        self.views.remove(name);
    }

    pub fn overlay(&self) -> Option<&Overlay> {
        self.overlay.as_ref()
    }

    /// Klatka kamery z jej obiektywem i położeniem. `head` = bieżąca pozycja głowicy, potrzebna
    /// tylko kamerze na głowicy.
    pub fn look<'a>(
        &'a self,
        name: &str,
        frame: &'a Frame,
        head: Option<P2>,
    ) -> Result<Look<'a>, CameraError> {
        let c = self.camera(name)?;
        let alignment = c.alignment.as_ref().ok_or_else(|| {
            CameraError::Invalid(format!("kamera „{name}” nie jest wyrównana do stołu"))
        })?;
        let offset = if c.on_head {
            let (Some(now), Some(then)) = (head, c.aligned_at) else {
                return Err(CameraError::Invalid(format!(
                    "kamera „{name}” jest na głowicy: potrzebna jest pozycja głowicy — podłącz laser i wyrównaj kamerę ponownie"
                )));
            };
            [now[0] - then[0], now[1] - then[1]]
        } else {
            [0.0; 2]
        };
        Ok(Look {
            frame,
            lens: c.lens.as_ref(),
            alignment,
            offset,
        })
    }

    /// Obraz stołu z klatek wyrównanych kamer.
    pub fn table(
        &self,
        frames: &[(String, Frame)],
        bbox: [f64; 4],
        height: f64,
        head: Option<P2>,
    ) -> Result<(Rgba, Bed), CameraError> {
        let looks = frames
            .iter()
            .map(|(n, f)| self.look(n, f, head))
            .collect::<Result<Vec<_>, _>>()?;
        let bed = Bed::fit(bbox, BED_SIDE)?;
        Ok((bed_image(&looks, bed, height)?, bed))
    }

    /// Pokazuje obraz stołu pod projektem.
    pub fn show(
        &mut self,
        image: Rgba,
        bed: Bed,
        cameras: Vec<String>,
    ) -> Result<&Overlay, CameraError> {
        let image = Arc::new(image);
        let png = Arc::new(blurred(&image, bed, self.cfg.overlay.blur)?);
        self.version += 1;
        Ok(self.overlay.insert(Overlay {
            image,
            png,
            bed,
            version: self.version,
            cameras,
        }))
    }

    /// Zmienia wygląd nakładki; rozmycie liczy się od obrazu pierwotnego.
    pub fn set_look(&mut self, look: OverlayLook) -> Result<(), CameraError> {
        if !(0.0..=1.0).contains(&look.opacity) {
            return Err(CameraError::Invalid("opacity: 0–1".into()));
        }
        if !(0.0..=50.0).contains(&look.blur) {
            return Err(CameraError::Invalid("blur: 0–50 mm".into()));
        }
        if let Some(o) = &mut self.overlay {
            if look.blur != self.cfg.overlay.blur {
                o.png = Arc::new(blurred(&o.image, o.bed, look.blur)?);
                self.version += 1;
                o.version = self.version;
            }
        }
        if look != self.cfg.overlay {
            self.edit().overlay = look;
        }
        Ok(())
    }

    pub fn clear_overlay(&mut self) {
        self.overlay = None;
        self.version += 1;
    }

    /// Numer stanu nakładki: zmienia się razem z obrazem.
    pub fn overlay_version(&self) -> u64 {
        self.version
    }
}

fn blurred(image: &Rgba, bed: Bed, mm: f64) -> Result<Vec<u8>, CameraError> {
    if mm <= 0.0 {
        return image.png();
    }
    let mut i = image.clone();
    // trzy przebiegi średniej o promieniu r mają odchylenie około r
    i.blur((mm * bed.px_per_mm).round().max(1.0) as usize);
    i.png()
}
