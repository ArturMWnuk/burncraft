//! bc-camera — kamery, kalibracja obiektywu, wyrównanie, AprilTag/ArUco (ADR 0022).
//!
//! * [`stream`], [`usb`], [`mjpeg`] — źródła obrazu w osobnych wątkach,
//! * [`frame`] — klatki i kodeki,
//! * [`detect`] — wzorce kalibracji i znaczniki,
//! * [`lens`], [`align`] — obiektyw, wyrównanie do stołu, obraz stołu i zszywanie,
//! * [`marks`], [`stock`] — znaczniki Print & Cut i arkusz materiału na obrazie stołu,
//! * [`rig`] — kamery z ustawieniami, współdzielone przez zakładki programu.

pub mod align;
pub mod config;
pub mod detect;
pub mod frame;
pub mod lens;
pub mod marks;
pub mod math;
pub mod mjpeg;
pub mod rig;
pub mod stock;
pub mod stream;
pub mod usb;

/// Nazwa modulu, uzywana przez `burncraft-cli version`.
pub const MODULE: &str = "bc-camera";

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CameraError {
    /// Złe parametry polecenia albo ustawienia.
    #[error("{0}")]
    Invalid(String),
    /// Nie ma takiej kamery albo wzorca na zdjęciu.
    #[error("{0}")]
    NotFound(String),
    /// Kamera nie działa.
    #[error("{0}")]
    Source(String),
    /// Nieczytelny obraz.
    #[error("obraz z kamery: {0}")]
    Image(String),
}
