//! bc-text — fonty, układ tekstu i pisownia (ADR 0019).

pub mod hershey;
mod layout;
mod library;
pub mod shx;
pub mod spell;
pub mod stroke;
pub mod svg_font;

pub use layout::{layout, Caret, Laid, Line};
pub use library::{DirReport, FaceInfo, FontKind, FontSource, Library};

/// Nazwa modulu, uzywana przez `burncraft-cli version`.
pub const MODULE: &str = "bc-text";

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum TextError {
    #[error("brak fontu „{0}” na tym komputerze; wybierz inny (font.list) albo dodaj jego folder")]
    MissingFont(String),
    #[error("niepoprawny font: {0}")]
    BadFont(String),
    #[error("font „{0}” nie pozwala na osadzanie w plikach")]
    Embedding(String),
    #[error("słownik: {0}")]
    Dictionary(String),
    #[error("{0}")]
    Invalid(String),
}
