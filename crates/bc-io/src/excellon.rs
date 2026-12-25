//! Import plików wierceń Excellon (ADR 0015, REQ-02-083).

use bc_geom::Point;

use crate::{ImportOptions, Imported, IoError};

/// Otwór (`from` = `to`) albo frezowana szczelina; mm.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hole {
    pub from: Point,
    pub to: Point,
    pub diameter: f64,
}

#[derive(Debug, Clone, Default)]
pub struct Drill {
    pub holes: Vec<Hole>,
    pub warnings: Vec<String>,
}

/// Czy dane wyglądają na plik Excellon.
pub fn sniff(data: &[u8]) -> bool {
    let _ = data;
    false
}

pub fn read(data: &[u8]) -> Result<Drill, IoError> {
    let _ = data;
    Err(IoError::Unsupported("Excellon".into()))
}

pub fn import(data: &[u8], opt: &ImportOptions) -> Result<Imported, IoError> {
    let _ = opt;
    read(data).map(|_| Imported::default())
}
