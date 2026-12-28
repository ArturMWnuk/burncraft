//! bc-materials — biblioteka materiałów i testy materiałowe (ADR 0016).

mod csv_io;
pub mod library;
pub mod plate;
pub mod remote;
mod store;

pub use csv_io::{read as read_csv, write as write_csv};
pub use library::{
    Conflict, Entry, Library, MergeReport, Settings, Source, SyncCount, SyncPolicy, SyncReport,
};
pub use remote::{Remote, RemoteKind, SyncResult};
pub use store::{new_id, now_ms, read_json, Photos, Store, MAX_PHOTO};

/// Nazwa modulu, uzywana przez `burncraft-cli version`.
pub const MODULE: &str = "bc-materials";
