//! Wspólna biblioteka materiałów: folder sieciowy, serwer HTTP albo repozytorium Git
//! (REQ-07-093, ADR 0021 §5). Po każdej stronie jest jeden plik JSON w formacie eksportu.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::library::{Library, SyncPolicy, SyncReport};
use crate::store::{read_json, Photos, Store};

/// Nazwa pliku w folderze i w repozytorium.
pub const SHARED_FILE: &str = "burncraft-materials.json";
const LOCK_FILE: &str = "burncraft-materials.lock";
const MAX_FILE: u64 = 256 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(30);
/// Blokada starsza niż to należy do przerwanego programu.
const STALE_LOCK: Duration = Duration::from_secs(120);
const ATTEMPTS: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum RemoteKind {
    /// Folder, np. udział sieciowy albo katalog synchronizowany przez inny program.
    Folder,
    /// Adres pliku na serwerze, który przyjmuje GET i PUT (np. WebDAV).
    Http,
    /// Repozytorium Git; wymaga zainstalowanego programu git.
    Git,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Remote {
    pub kind: RemoteKind,
    /// Ścieżka folderu, adres pliku https://… albo adres repozytorium.
    pub location: String,
    /// Git: gałąź; brak = domyślna gałąź repozytorium.
    #[serde(default)]
    pub branch: Option<String>,
    /// HTTP: nazwa zmiennej środowiskowej z wartością nagłówka Authorization. Samego hasła program nie zapisuje.
    #[serde(default)]
    pub auth_env: Option<String>,
}

fn is_local(url: &str) -> bool {
    let host = url.split("://").nth(1).unwrap_or("");
    let host = host.split(['/', '?', '#']).next().unwrap_or("");
    let name = if host.starts_with('[') {
        host.split(']').next().unwrap_or("").trim_start_matches('[')
    } else {
        host.split(':').next().unwrap_or("")
    };
    matches!(name, "localhost" | "127.0.0.1" | "::1")
}

impl Remote {
    pub fn normalize(&mut self) -> Result<(), String> {
        self.location = self.location.trim().to_string();
        for v in [&mut self.branch, &mut self.auth_env] {
            *v = v
                .take()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
        }
        let l = &self.location;
        if l.is_empty() || l.len() > 2000 || l.chars().any(char::is_control) {
            return Err("location: podaj folder albo adres".into());
        }
        if self.kind != RemoteKind::Http && self.auth_env.is_some() {
            return Err("auth_env dotyczy tylko HTTP".into());
        }
        if self.kind != RemoteKind::Git && self.branch.is_some() {
            return Err("branch dotyczy tylko Git".into());
        }
        // hasło w adresie trafiłoby do pliku ustawień i komunikatów
        if let Some((scheme, rest)) = l.split_once("://") {
            let user = rest.split(['/', '?']).next().unwrap_or("");
            let web = scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https");
            if user
                .rsplit_once('@')
                .is_some_and(|(u, _)| web || u.contains(':'))
            {
                return Err("location: adres nie może zawierać nazwy użytkownika ani hasła".into());
            }
        }
        match self.kind {
            RemoteKind::Folder => {
                if !Path::new(l).is_absolute() {
                    return Err("location: pełna ścieżka folderu".into());
                }
            }
            RemoteKind::Http => {
                if !(l.starts_with("https://") || l.starts_with("http://") && is_local(l)) {
                    return Err(
                        "location: adres https:// (http:// tylko dla tego komputera)".into(),
                    );
                }
                if self
                    .auth_env
                    .as_ref()
                    .is_some_and(|n| !n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
                {
                    return Err("auth_env: nazwa zmiennej środowiskowej".into());
                }
            }
            RemoteKind::Git => {
                let scp = l.split_once(':').is_some_and(|(h, p)| {
                    h.contains('@') && !h.contains(['/', '\\']) && !p.starts_with([':', '/'])
                });
                let ok = ["https://", "ssh://", "file://"]
                    .iter()
                    .any(|s| l.starts_with(s))
                    || scp
                    || Path::new(l).is_absolute();
                if !ok || l.starts_with('-') || l.contains("::") {
                    return Err(
                        "location: adres https://, ssh://, git@serwer:repo albo pełna ścieżka repozytorium"
                            .into(),
                    );
                }
                if self.branch.as_ref().is_some_and(|b| {
                    b.starts_with('-')
                        || b.contains("..")
                        || !b
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || "/._-".contains(c))
                }) {
                    return Err("branch: zła nazwa gałęzi".into());
                }
            }
        }
        Ok(())
    }
}

/// Zapamiętane miejsce i ostatnia synchronizacja.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Saved {
    remote: Option<Remote>,
    #[serde(default)]
    last_sync_ms: Option<u64>,
}

enum PutError {
    /// Ktoś zapisał w międzyczasie: trzeba połączyć jeszcze raz.
    Changed,
    Failed(String),
}

impl From<String> for PutError {
    fn from(m: String) -> Self {
        PutError::Failed(m)
    }
}

/// Treść pliku wspólnego i znacznik jego wersji.
type Fetched = (Option<Vec<u8>>, Option<String>);

fn digest(b: &[u8]) -> String {
    Sha256::digest(b)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn read_file(f: &Path) -> Result<Option<Vec<u8>>, String> {
    let err = |e: std::io::Error| format!("{}: {e}", f.display());
    match std::fs::File::open(f) {
        Ok(h) => {
            let mut v = Vec::new();
            h.take(MAX_FILE + 1).read_to_end(&mut v).map_err(err)?;
            if v.len() as u64 > MAX_FILE {
                return Err(format!("{}: plik większy niż 256 MB", f.display()));
            }
            Ok(Some(v))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(err(e)),
    }
}

// ---------- folder ----------

fn folder_get(dir: &Path) -> Result<Fetched, String> {
    if !dir.is_dir() {
        return Err(format!("{}: folder jest niedostępny", dir.display()));
    }
    let b = read_file(&dir.join(SHARED_FILE))?;
    let v = b.as_deref().map(digest);
    Ok((b, v))
}

struct Lock(PathBuf);

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn lock(dir: &Path) -> Result<Lock, String> {
    let f = dir.join(LOCK_FILE);
    let start = Instant::now();
    loop {
        match std::fs::File::create_new(&f) {
            Ok(_) => return Ok(Lock(f)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let old = std::fs::metadata(&f)
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.elapsed().ok())
                    .is_some_and(|a| a > STALE_LOCK);
                if old {
                    let _ = std::fs::remove_file(&f);
                } else if start.elapsed() > Duration::from_secs(5) {
                    return Err(format!(
                        "{}: bibliotekę zapisuje teraz inny komputer — spróbuj za chwilę",
                        dir.display()
                    ));
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(e) => return Err(format!("{}: {e}", f.display())),
        }
    }
}

fn folder_put(dir: &Path, data: &[u8], version: Option<&str>) -> Result<(), PutError> {
    let _lock = lock(dir)?;
    if folder_get(dir)?.1.as_deref() != version {
        return Err(PutError::Changed);
    }
    let f = dir.join(SHARED_FILE);
    let tmp = dir.join(format!("{SHARED_FILE}.{}.tmp", std::process::id()));
    std::fs::write(&tmp, data)
        .and_then(|()| std::fs::rename(&tmp, &f))
        .map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            PutError::Failed(format!("{}: {e}", f.display()))
        })
}

// ---------- HTTP ----------

fn agent() -> ureq::Agent {
    use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
    ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        .timeout_connect(Some(Duration::from_secs(10)))
        .http_status_as_error(false)
        .max_redirects(3)
        .user_agent("BurnCraft")
        .tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::NativeTls)
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .build()
        .new_agent()
}

fn auth(r: &Remote) -> Result<Option<String>, String> {
    r.auth_env
        .as_ref()
        .map(|n| {
            std::env::var(n)
                .ok()
                .filter(|v| !v.trim().is_empty())
                .ok_or_else(|| format!("brak zmiennej środowiskowej {n} z danymi logowania"))
        })
        .transpose()
}

fn http_status(code: u16) -> String {
    match code {
        401 | 403 => format!("serwer odmówił dostępu ({code}) — sprawdź dane logowania"),
        405 | 501 => format!("serwer nie przyjmuje zapisu pliku metodą PUT ({code})"),
        _ => format!("serwer odpowiedział kodem {code}"),
    }
}

fn http_get(r: &Remote) -> Result<Fetched, String> {
    let mut q = agent().get(&r.location);
    if let Some(a) = auth(r)? {
        q = q.header("Authorization", a);
    }
    let mut res = q.call().map_err(|e| format!("HTTP: {e}"))?;
    match res.status().as_u16() {
        200 => {
            let tag = res
                .headers()
                .get("etag")
                .and_then(|v| v.to_str().ok())
                .map(str::to_string);
            let b = res
                .body_mut()
                .with_config()
                .limit(MAX_FILE)
                .read_to_vec()
                .map_err(|e| format!("HTTP: {e}"))?;
            Ok((Some(b), tag))
        }
        404 => Ok((None, None)),
        c => Err(http_status(c)),
    }
}

fn http_put(r: &Remote, data: &[u8], version: Option<&str>, exists: bool) -> Result<(), PutError> {
    let mut q = agent()
        .put(&r.location)
        .header("Content-Type", "application/json");
    if let Some(a) = auth(r)? {
        q = q.header("Authorization", a);
    }
    // serwer sam odrzuca zapis, gdy plik zmienił się od pobrania
    q = match version {
        Some(v) => q.header("If-Match", v),
        None if !exists => q.header("If-None-Match", "*"),
        None => q,
    };
    let res = q.send(data).map_err(|e| format!("HTTP: {e}"))?;
    match res.status().as_u16() {
        200..=299 => Ok(()),
        409 | 412 => Err(PutError::Changed),
        c => Err(PutError::Failed(http_status(c))),
    }
}

// ---------- Git ----------

/// Wynik programu git; `Err` także przy kodzie wyjścia różnym od zera.
fn git(dir: Option<&Path>, args: &[&str]) -> Result<String, String> {
    let mut c = Command::new("git");
    if let Some(d) = dir {
        c.arg("-C").arg(d);
    }
    c.args([
        "-c",
        "core.autocrlf=false",
        "-c",
        "commit.gpgsign=false",
        "-c",
        "user.name=BurnCraft",
        "-c",
        "user.email=burncraft@localhost",
    ])
    .args(args)
    // żadnych pytań w niewidocznym oknie i tylko znane protokoły
    .env("GIT_TERMINAL_PROMPT", "0")
    .env("GCM_INTERACTIVE", "never")
    .env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes")
    .env("GIT_ALLOW_PROTOCOL", "https:ssh:file")
    .env("LC_ALL", "C")
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = c.spawn().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            "nie znaleziono programu git — zainstaluj go albo wybierz folder lub HTTP".to_string()
        } else {
            format!("git: {e}")
        }
    })?;
    fn drain(r: Option<impl Read + Send + 'static>) -> std::sync::mpsc::Receiver<String> {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut b = Vec::new();
            if let Some(r) = r {
                let _ = r.take(1 << 20).read_to_end(&mut b);
            }
            let _ = tx.send(String::from_utf8_lossy(&b).into_owned());
        });
        rx
    }
    let (out, err) = (drain(child.stdout.take()), drain(child.stderr.take()));
    let start = Instant::now();
    let status = loop {
        match child.try_wait().map_err(|e| format!("git: {e}"))? {
            Some(s) => break s,
            None if start.elapsed() > TIMEOUT => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("git: repozytorium nie odpowiada (30 s)".into());
            }
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    };
    // proces potomny gita może jeszcze trzymać potok
    let read = |rx: std::sync::mpsc::Receiver<String>| {
        rx.recv_timeout(Duration::from_secs(2)).unwrap_or_default()
    };
    let (out, err) = (read(out), read(err));
    if status.success() {
        return Ok(out.trim().to_string());
    }
    let err = err.trim();
    let tail: String = err
        .lines()
        .rev()
        .take(3)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect::<Vec<_>>()
        .join(" ");
    Err(format!("git {}: {tail}", args.first().unwrap_or(&"")))
}

/// Kopia robocza w katalogu preferencji, ustawiona na stan z serwera.
fn git_get(r: &Remote, dir: &Path) -> Result<(Fetched, String), String> {
    let same = dir.join(".git").is_dir()
        && git(Some(dir), &["config", "--get", "remote.origin.url"]).as_deref()
            == Ok(r.location.as_str());
    if !same {
        // katalog należy tylko do programu: to kopia robocza poprzedniego adresu
        if dir.exists() {
            remove_tree(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        git(Some(dir), &["init", "-q"])?;
        git(Some(dir), &["remote", "add", "origin", &r.location])?;
    }
    let heads = git(
        Some(dir),
        &["ls-remote", "--symref", "origin", "HEAD", "refs/heads/*"],
    )?;
    let branch = r.branch.clone().unwrap_or_else(|| {
        heads
            .lines()
            .find_map(|l| l.strip_prefix("ref: refs/heads/")?.split('\t').next())
            .unwrap_or("main")
            .to_string()
    });
    let name = format!("refs/heads/{branch}");
    let exists = heads
        .lines()
        .any(|l| l.split('\t').nth(1) == Some(name.as_str()));
    if exists {
        git(Some(dir), &["fetch", "-q", "--depth", "1", "origin", &name])?;
        git(
            Some(dir),
            &["checkout", "-q", "-f", "-B", "burncraft-sync", "FETCH_HEAD"],
        )?;
    } else {
        // puste repozytorium albo nowa gałąź: pierwszy zapis ją utworzy
        let _ = git(
            Some(dir),
            &["update-ref", "-d", "refs/heads/burncraft-sync"],
        );
        git(
            Some(dir),
            &["symbolic-ref", "HEAD", "refs/heads/burncraft-sync"],
        )?;
        let _ = git(
            Some(dir),
            &["rm", "-q", "-r", "-f", "--ignore-unmatch", "."],
        );
    }
    let f = dir.join(SHARED_FILE);
    if f.is_symlink() {
        return Err(format!("{SHARED_FILE}: dowiązanie zamiast pliku"));
    }
    let b = read_file(&f)?;
    Ok(((b, None), branch))
}

fn git_put(dir: &Path, branch: &str, data: &[u8]) -> Result<(), PutError> {
    let f = dir.join(SHARED_FILE);
    std::fs::write(&f, data).map_err(|e| format!("{}: {e}", f.display()))?;
    git(Some(dir), &["add", "-f", "--", SHARED_FILE])?;
    if git(Some(dir), &["status", "--porcelain", "--", SHARED_FILE])?.is_empty() {
        return Ok(());
    }
    git(Some(dir), &["commit", "-q", "-m", "BurnCraft: materials"])?;
    let to = format!("HEAD:refs/heads/{branch}");
    git(Some(dir), &["push", "-q", "origin", &to])
        .map(|_| ())
        .map_err(|e| {
            let changed = [
                "fetch first",
                "non-fast-forward",
                "[rejected]",
                "cannot lock ref",
            ];
            if changed.iter().any(|c| e.contains(c)) {
                PutError::Changed
            } else {
                PutError::Failed(e)
            }
        })
}

/// Usuwa katalog razem z plikami tylko do odczytu (tak zapisuje je git w Windows).
fn remove_tree(dir: &Path) -> std::io::Result<()> {
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        let t = e.file_type()?;
        if t.is_dir() {
            remove_tree(&e.path())?;
        } else {
            #[cfg(windows)]
            if !t.is_symlink() {
                let mut p = e.metadata()?.permissions();
                if p.readonly() {
                    #[allow(clippy::permissions_set_readonly_false)]
                    p.set_readonly(false);
                    std::fs::set_permissions(e.path(), p)?;
                }
            }
            std::fs::remove_file(e.path())?;
        }
    }
    std::fs::remove_dir(dir)
}

// ---------- synchronizacja ----------

#[derive(Debug, Clone, Default, PartialEq, Serialize, JsonSchema)]
pub struct SyncResult {
    #[serde(flatten)]
    pub report: SyncReport,
    pub warnings: Vec<String>,
}

impl Store {
    fn remote_file(&self) -> PathBuf {
        self.dir().join("materials-remote.json")
    }

    fn base_file(&self) -> PathBuf {
        self.dir().join("materials-remote-base.json")
    }

    fn saved(&self) -> Result<Saved, String> {
        match read_file(&self.remote_file())? {
            Some(b) => serde_json::from_slice(&b)
                .map_err(|e| format!("{}: {e}", self.remote_file().display())),
            None => Ok(Saved::default()),
        }
    }

    fn write(&self, f: &Path, v: &impl Serialize) -> Result<(), String> {
        let err = |e: std::io::Error| format!("{}: {e}", f.display());
        std::fs::create_dir_all(self.dir()).map_err(err)?;
        let tmp = f.with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(v).unwrap_or_default()).map_err(err)?;
        std::fs::rename(&tmp, f).map_err(err)
    }

    /// Ustawione miejsce wspólnej biblioteki i czas ostatniej synchronizacji (ms od epoki).
    pub fn remote(&self) -> Result<(Option<Remote>, Option<u64>), String> {
        let s = self.saved()?;
        Ok((s.remote, s.last_sync_ms))
    }

    /// Zmiana miejsca zaczyna łączenie od nowa: nic nie jest usuwane po żadnej stronie.
    pub fn set_remote(&self, remote: Option<Remote>) -> Result<(), String> {
        let old = self.saved().unwrap_or_default();
        if old.remote == remote {
            return Ok(());
        }
        match std::fs::remove_file(self.base_file()) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                return Err(format!("{}: {e}", self.base_file().display()))
            }
            _ => {}
        }
        self.write(
            &self.remote_file(),
            &Saved {
                remote,
                last_sync_ms: None,
            },
        )
    }

    /// Łączy bibliotekę ze wspólnym plikiem w obie strony.
    pub fn sync(&self, policy: SyncPolicy, dry_run: bool) -> Result<SyncResult, String> {
        let mut saved = self.saved()?;
        let Some(r) = saved.remote.clone() else {
            return Err("nie ustawiono miejsca wspólnej biblioteki".into());
        };
        let clone = self.dir().join("materials-remote-git");
        let folder = PathBuf::from(&r.location);
        let mine = self.load()?;
        let base: Library = match read_file(&self.base_file())? {
            // uszkodzony zapis: łączenie jak za pierwszym razem, bez usuwania
            Some(b) => serde_json::from_slice(&b).unwrap_or_default(),
            None => Library::default(),
        };
        for _ in 0..ATTEMPTS {
            let (data, version, branch) = match r.kind {
                RemoteKind::Folder => {
                    let (d, v) = folder_get(&folder)?;
                    (d, v, String::new())
                }
                RemoteKind::Http => {
                    let (d, v) = http_get(&r)?;
                    (d, v, String::new())
                }
                RemoteKind::Git => {
                    let ((d, v), b) = git_get(&r, &clone)?;
                    (d, v, b)
                }
            };
            let exists = data.is_some();
            let mut warnings = Vec::new();
            let (mut theirs, photos) = match &data {
                Some(b) => {
                    let (entries, photos, w) =
                        read_json(b).map_err(|e| format!("plik wspólnej biblioteki: {e}"))?;
                    warnings.extend(w);
                    let mut l = Library {
                        entries,
                        ..Library::default()
                    };
                    l.sort();
                    (l, photos)
                }
                None => (Library::default(), Photos::new()),
            };
            let macros = theirs
                .entries
                .iter_mut()
                .filter_map(|e| e.settings.strip().then_some(()))
                .count();
            if macros > 0 {
                warnings.push(format!(
                    "usunięte makra G-code z {macros} wpisów — biblioteka ich nie przechowuje"
                ));
            }
            // wspólny plik zniknął: nie znaczy to, że ktoś usunął wpisy
            let known = if exists { &base } else { &Library::default() };
            let (mut merged, report) = Library::merge3(known, &mine, &theirs, policy);
            let mut lost = 0;
            for e in &mut merged.entries {
                let n = e.photos.len();
                e.photos
                    .retain(|p| photos.contains_key(p) || self.photo(p).is_ok());
                lost += n - e.photos.len();
            }
            if lost > 0 {
                warnings.push(format!("pominięte zdjęcia, których nie ma w pliku: {lost}"));
            }
            let result = SyncResult { report, warnings };
            if dry_run {
                return Ok(result);
            }
            let used = merged.photo_uses();
            for (n, d) in &photos {
                if used.contains_key(n.as_str()) {
                    self.add_photo(d)?;
                }
            }
            if merged != theirs || !exists {
                let out = self.export_json(merged.entries.clone())?;
                let put = match r.kind {
                    RemoteKind::Folder => folder_put(&folder, &out, version.as_deref()),
                    RemoteKind::Http => http_put(&r, &out, version.as_deref(), exists),
                    RemoteKind::Git => git_put(&clone, &branch, &out),
                };
                match put {
                    Ok(()) => {}
                    Err(PutError::Changed) => continue,
                    Err(PutError::Failed(m)) => return Err(m),
                }
            }
            if merged != mine {
                self.save(&merged, &mine)?;
            }
            self.write(&self.base_file(), &merged)?;
            saved.last_sync_ms = Some(crate::now_ms());
            self.write(&self.remote_file(), &saved)?;
            return Ok(result);
        }
        Err("wspólny plik ciągle się zmienia — spróbuj za chwilę".into())
    }
}
