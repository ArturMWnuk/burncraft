//! Obrotnica i podajnik (ADR 0024, schemat 12): ustawienia zapisywane w projekcie.
//!
//! Projekt jest zawsze rozwinięciem powierzchni w mm: X wzdłuż osi przedmiotu, Y po obwodzie.
//! Na ruch osi maszyny przelicza go dopiero kompilator.

use std::f64::consts::PI;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Największa liczba sekcji jednego zadania.
pub const MAX_SECTIONS: usize = 5000;

/// Rodzaj obrotnicy.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RotaryKind {
    /// Przedmiot leży na wałkach: silnik obraca wałek (REQ-11-001).
    #[default]
    Roller,
    /// Przedmiot jest w uchwycie: silnik obraca przedmiot (REQ-11-002).
    Chuck,
}

/// Oś, do której podłączony jest silnik (REQ-11-003).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RotaryAxis {
    /// Obrotnica podłączona zamiast silnika osi Y.
    #[default]
    Y,
    /// Osobna oś A (sterownik z czterema osiami).
    A,
}

/// Stożek (REQ-11-021): średnica przedmiotu w dwóch miejscach osi X.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Taper {
    /// Położenia X w projekcie, mm.
    pub x: [f64; 2],
    /// Średnice w tych miejscach, mm.
    pub diameter: [f64; 2],
}

impl Taper {
    /// Średnica w miejscu `x`; poza podanym zakresem stała.
    pub fn at(&self, x: f64) -> f64 {
        let t = ((x - self.x[0]) / (self.x[1] - self.x[0])).clamp(0.0, 1.0);
        self.diameter[0] + (self.diameter[1] - self.diameter[0]) * t
    }
}

/// Ustawienia obrotnicy.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RotarySettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub kind: RotaryKind,
    #[serde(default)]
    pub axis: RotaryAxis,
    /// Ruch osi (w jednostkach sterownika) na jeden obrót wałka albo uchwytu (REQ-11-004).
    #[serde(default = "d_per_rev")]
    pub mm_per_rev: f64,
    /// Średnica przedmiotu, mm. Przy stożku na wałkach: w miejscu, gdzie dotyka wałka.
    #[serde(default = "d_object")]
    pub object_diameter: f64,
    /// Średnica wałka, mm (tylko `roller`).
    #[serde(default = "d_roller")]
    pub roller_diameter: f64,
    /// Odwrotny kierunek obrotu.
    #[serde(default)]
    pub invert: bool,
    /// Wysokość sekcji po obwodzie, mm; 0 = bez podziału (REQ-11-007).
    #[serde(default)]
    pub section: f64,
    /// Przedmiot obraca się tylko przy wyłączonej wiązce (REQ-11-008).
    #[serde(default)]
    pub travel_only: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub taper: Option<Taper>,
}

fn d_per_rev() -> f64 {
    100.0
}
fn d_object() -> f64 {
    80.0
}
fn d_roller() -> f64 {
    20.0
}

impl Default for RotarySettings {
    fn default() -> Self {
        serde_json::from_value(serde_json::json!({})).expect("domyślna obrotnica")
    }
}

fn within(name: &str, v: f64, lo: f64, hi: f64) -> Result<(), String> {
    if (lo..=hi).contains(&v) {
        Ok(())
    } else {
        Err(format!("{name}: {lo}–{hi}"))
    }
}

impl RotarySettings {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn validate(&self) -> Result<(), String> {
        within("mm_per_rev", self.mm_per_rev, 0.01, 100_000.0)?;
        within("object_diameter", self.object_diameter, 0.5, 2000.0)?;
        within("roller_diameter", self.roller_diameter, 0.5, 2000.0)?;
        within("section", self.section, 0.0, 10_000.0)?;
        if let Some(t) = &self.taper {
            within("taper.diameter", t.diameter[0], 0.5, 2000.0)?;
            within("taper.diameter", t.diameter[1], 0.5, 2000.0)?;
            if !(t.x.iter().all(|v| v.is_finite()) && (t.x[1] - t.x[0]).abs() >= 0.1) {
                return Err("taper.x: dwa różne położenia".into());
            }
        }
        if self.travel_only && self.axis == RotaryAxis::A {
            if self.section <= 0.0 {
                return Err("travel_only z osią A wymaga podziału na sekcje (section)".into());
            }
            if self.section > self.object_diameter {
                return Err("section: przy travel_only najwyżej średnica przedmiotu".into());
            }
        }
        Ok(())
    }

    /// Obwód przedmiotu, mm.
    pub fn circumference(&self) -> f64 {
        PI * self.object_diameter
    }

    /// Ruch osi na milimetr powierzchni; ujemny przy odwróconym kierunku.
    pub fn axis_per_mm(&self) -> f64 {
        let d = match self.kind {
            RotaryKind::Roller => self.roller_diameter,
            RotaryKind::Chuck => self.object_diameter,
        };
        let k = self.mm_per_rev / (PI * d);
        if self.invert {
            -k
        } else {
            k
        }
    }

    /// Przedmiot stoi, gdy wiązka świeci, a w obrębie sekcji rusza się zwykła oś Y.
    pub fn indexed(&self) -> bool {
        self.enabled && self.travel_only && self.axis == RotaryAxis::A
    }
}

/// Czym przesuwany jest materiał w podajniku.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FeederAxis {
    /// Podajnik podłączony zamiast silnika osi Y.
    Y,
    /// Osobna oś A.
    A,
    /// Bez silnika: program zatrzymuje się i prosi o przesunięcie materiału.
    #[default]
    Manual,
}

/// Podajnik (REQ-11-018): projekt dłuższy niż stół wypalany sekcjami.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FeederSettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub axis: FeederAxis,
    /// Długość sekcji wzdłuż Y, mm.
    #[serde(default = "d_section")]
    pub section: f64,
    /// Ruch osi na milimetr materiału; ujemny = odwrotny kierunek.
    #[serde(default = "d_ratio")]
    pub axis_per_mm: f64,
}

fn d_section() -> f64 {
    200.0
}
fn d_ratio() -> f64 {
    1.0
}

impl Default for FeederSettings {
    fn default() -> Self {
        serde_json::from_value(serde_json::json!({})).expect("domyślny podajnik")
    }
}

impl FeederSettings {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn validate(&self) -> Result<(), String> {
        within("section", self.section, 1.0, 10_000.0)?;
        within("axis_per_mm", self.axis_per_mm.abs(), 0.001, 1000.0)
    }
}
