//! Ustawienia kamer zapisywane w `cameras.json` (ADR 0022 §2).

use std::collections::BTreeMap;
use std::path::Path;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::align::Alignment;
use crate::lens::Lens;
use crate::math::P2;
use crate::CameraError;

pub const MAX_CAMERAS: usize = 16;

/// Skąd bierze się obraz.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub enum Source {
    /// Kamera USB (UVC) tego komputera.
    Usb {
        /// Identyfikator albo nazwa z listy camera.devices.
        device: String,
        /// Rozdzielczość [szerokość, wysokość]; brak = największa.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<[u32; 2]>,
    },
    /// Kamera sieciowa ze strumieniem MJPEG.
    Mjpeg {
        /// Adres http:// albo https:// bez nazwy użytkownika i hasła.
        url: String,
        /// Nazwa zmiennej środowiskowej z danymi logowania w postaci użytkownik:hasło.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        auth_env: Option<String>,
    },
    /// Kamera sieciowa, która pod adresem oddaje pojedyncze zdjęcie.
    Http {
        /// Adres http:// albo https:// bez nazwy użytkownika i hasła.
        url: String,
        /// Nazwa zmiennej środowiskowej z danymi logowania w postaci użytkownik:hasło.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        auth_env: Option<String>,
    },
    /// Kamera sieciowa RTSP; wymaga zainstalowanego programu ffmpeg.
    Rtsp {
        /// Adres rtsp:// albo rtsps:// bez nazwy użytkownika i hasła.
        url: String,
        /// Nazwa zmiennej środowiskowej z danymi logowania w postaci użytkownik:hasło.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        auth_env: Option<String>,
    },
    /// Zdjęcie z pliku, np. zrobione telefonem.
    File {
        /// Pełna ścieżka pliku JPEG, PNG, BMP, TIFF albo WebP.
        path: String,
    },
}

fn check_url(url: &str, schemes: &[&str]) -> Result<(), CameraError> {
    let bad = |m: String| Err(CameraError::Invalid(m));
    let rest = schemes
        .iter()
        .find_map(|s| url.strip_prefix(s).and_then(|r| r.strip_prefix("://")));
    let Some(rest) = rest else {
        return bad(format!("url: adres musi zaczynać się od {}://", schemes[0]));
    };
    if url.len() > 2000 || url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return bad("url: niedozwolone znaki w adresie".into());
    }
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    if host.is_empty() {
        return bad("url: brak nazwy serwera".into());
    }
    // hasło w adresie trafiłoby do pliku ustawień i komunikatów
    if host.contains('@') {
        return bad(
            "url: adres nie może zawierać nazwy użytkownika ani hasła — podaj je w zmiennej środowiskowej (auth_env)"
                .into(),
        );
    }
    Ok(())
}

impl Source {
    pub fn validate(&self) -> Result<(), CameraError> {
        let env = match self {
            Source::Usb { device, size } => {
                if device.trim().is_empty() || device.len() > 1000 {
                    return Err(CameraError::Invalid(
                        "device: wybierz kamerę z listy".into(),
                    ));
                }
                if size.is_some_and(|s| s.iter().any(|v| !(16..=16_384).contains(v))) {
                    return Err(CameraError::Invalid("size: 16–16384".into()));
                }
                None
            }
            Source::Mjpeg { url, auth_env } | Source::Http { url, auth_env } => {
                check_url(url, &["http", "https"])?;
                auth_env.as_ref()
            }
            Source::Rtsp { url, auth_env } => {
                check_url(url, &["rtsp", "rtsps"])?;
                auth_env.as_ref()
            }
            Source::File { path } => {
                if !Path::new(path).is_absolute() {
                    return Err(CameraError::Invalid("path: pełna ścieżka pliku".into()));
                }
                None
            }
        };
        if env.is_some_and(|n| {
            n.is_empty() || !n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        }) {
            return Err(CameraError::Invalid(
                "auth_env: nazwa zmiennej środowiskowej, a nie samo hasło".into(),
            ));
        }
        Ok(())
    }
}

/// Wartość ustawienia kamery (ekspozycja, balans bieli, ostrość…).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Setting {
    #[serde(default)]
    pub value: i64,
    /// Kamera dobiera wartość sama.
    #[serde(default)]
    pub auto: bool,
}

pub type Settings = BTreeMap<String, Setting>;

/// Regulacja dostępna w kamerze.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Control {
    pub name: String,
    pub value: i64,
    pub min: i64,
    pub max: i64,
    pub step: i64,
    pub default: i64,
    /// null = kamera nie ma trybu automatycznego dla tej regulacji.
    pub auto: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Camera {
    pub name: String,
    pub source: Source,
    /// Profil urządzenia, przy którym stoi kamera; brak = każdy.
    #[serde(default)]
    pub device: Option<String>,
    /// Czy kamera wchodzi do nakładki.
    #[serde(default = "yes")]
    pub in_overlay: bool,
    #[serde(default)]
    pub settings: Settings,
    #[serde(default)]
    pub presets: BTreeMap<String, Settings>,
    #[serde(default)]
    pub lens: Option<Lens>,
    #[serde(default)]
    pub alignment: Option<Alignment>,
    /// Kamera jest przymocowana do głowicy i jeździ razem z nią.
    #[serde(default)]
    pub on_head: bool,
    /// Pozycja głowicy podczas wyrównania, mm (tylko kamera na głowicy).
    #[serde(default)]
    pub aligned_at: Option<P2>,
}

fn yes() -> bool {
    true
}

/// Znacznik wypalony na arkuszu wyrównania; rogi na stole w mm, od lewego górnego zgodnie z
/// zegarem.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Marker {
    pub family: String,
    pub id: usize,
    pub corners: [P2; 4],
}

/// Arkusz wyrównania: krzyżyki do klikania i znaczniki.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Targets {
    pub marks: Vec<P2>,
    pub markers: Vec<Marker>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OverlayLook {
    pub visible: bool,
    /// Krycie 0–1.
    pub opacity: f64,
    /// Rozmycie, mm.
    pub blur: f64,
}

impl Default for OverlayLook {
    fn default() -> Self {
        OverlayLook {
            visible: true,
            opacity: 1.0,
            blur: 0.0,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub cameras: Vec<Camera>,
    pub targets: Option<Targets>,
    pub overlay: OverlayLook,
}

impl Camera {
    pub fn validate(&self) -> Result<(), CameraError> {
        let n = self.name.trim();
        if n.is_empty() || n != self.name || n.chars().count() > 60 || n.contains(char::is_control)
        {
            return Err(CameraError::Invalid(
                "name: 1–60 znaków, bez spacji na końcach".into(),
            ));
        }
        self.source.validate()?;
        if let Some(l) = &self.lens {
            l.validate().map_err(CameraError::Invalid)?;
        }
        Ok(())
    }
}
