//! Czytanie kamer w osobnych wątkach (ADR 0022 §2).
//!
//! Każda używana kamera ma jeden wątek, który trzyma ostatnią klatkę. Wątek kończy pracę
//! sam, gdy przez [`IDLE`] nikt nie prosi o obraz, więc kamera nie świeci bez potrzeby.

use std::collections::{BTreeMap, VecDeque};
use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::config::{Control, Setting, Settings, Source};
use crate::frame::{Raw, MAX_BYTES};
use crate::mjpeg::Splitter;
use crate::CameraError;

/// Po tylu sekundach bez prośby o obraz kamera jest zamykana.
pub const IDLE: Duration = Duration::from_secs(10);
/// Ile czekać na pierwszą klatkę.
pub const FIRST_FRAME: Duration = Duration::from_secs(8);
const CONNECT: Duration = Duration::from_secs(5);
const RETRY: Duration = Duration::from_secs(1);
/// Tak długo ważny jest wynik zostawiony przez [`prepare`].
const READY: Duration = Duration::from_millis(1500);
/// Najkrótszy odstęp między pobraniami pojedynczych zdjęć.
const PULL_GAP: Duration = Duration::from_millis(100);
/// Strumień HTTP jest odnawiany co tyle: w ten sposób kończy się też połączenie, które ucichło.
const RENEW: Duration = Duration::from_secs(60);

/// Źródło klatek działające w wątku kamery.
pub(crate) trait Feed {
    fn next(&mut self) -> Result<Raw, String>;
    fn controls(&mut self) -> Vec<Control> {
        Vec::new()
    }
    /// Rozdzielczości, które podaje kamera.
    fn sizes(&mut self) -> Vec<[u32; 2]> {
        Vec::new()
    }
    fn set(&mut self, _name: &str, _s: Setting) -> Result<(), String> {
        Err("ta kamera nie ma regulacji dostępnych z programu — ustaw je w jej panelu".into())
    }
}

type Reply = Sender<Result<(), String>>;
/// Numer klatki i klatka albo błąd.
type Latest = Option<(u64, Result<Arc<Raw>, String>)>;
type Shot = Result<(u64, Arc<Raw>), String>;

struct State {
    latest: Latest,
    /// Wynik z [`prepare`] dla następnej prośby o obraz.
    ready: Option<(Instant, Shot)>,
    /// Numer ostatniego rozpoczętego pobrania.
    started: u64,
    /// Najwyższy numer klatki, na którą ktoś czeka.
    want: u64,
    used: Instant,
    closed: bool,
    opened: bool,
    controls: Vec<Control>,
    sizes: Vec<[u32; 2]>,
    jobs: VecDeque<(String, Setting, Reply)>,
}

struct Shared {
    state: Mutex<State>,
    cond: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn done(&self) -> bool {
        let s = self.lock();
        s.closed || s.used.elapsed() > IDLE
    }
}

/// Prośba o klatkę; czeka się na nią poza blokadami.
pub struct Grab {
    shared: Arc<Shared>,
    want: u64,
    ready: Option<Shot>,
}

impl Grab {
    /// Czeka na klatkę. Zwraca jej numer i dane.
    pub fn wait(&self, timeout: Duration) -> Result<(u64, Arc<Raw>), CameraError> {
        if let Some(r) = &self.ready {
            return r.clone().map_err(CameraError::Source);
        }
        let end = Instant::now() + timeout;
        let mut s = self.shared.lock();
        loop {
            if let Some((n, r)) = &s.latest {
                if *n >= self.want {
                    return r.clone().map(|f| (*n, f)).map_err(CameraError::Source);
                }
            }
            let left = end.saturating_duration_since(Instant::now());
            if s.closed || left.is_zero() {
                return Err(CameraError::Source("kamera nie przysłała obrazu".into()));
            }
            s = self
                .shared
                .cond
                .wait_timeout(s, left)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }

    /// Regulacje i rozdzielczości; najpierw czeka, aż kamera się otworzy.
    pub fn controls(
        &self,
        timeout: Duration,
    ) -> Result<(Vec<Control>, Vec<[u32; 2]>), CameraError> {
        if matches!(self.ready, Some(Err(_))) || !self.shared.lock().opened {
            self.wait(timeout)?;
        }
        let s = self.shared.lock();
        Ok((s.controls.clone(), s.sizes.clone()))
    }

    /// Ustawia regulację w otwartej kamerze.
    pub fn set(&self, name: &str, v: Setting, timeout: Duration) -> Result<(), CameraError> {
        let (tx, rx) = channel();
        self.shared.lock().jobs.push_back((name.to_string(), v, tx));
        self.shared.cond.notify_all();
        rx.recv_timeout(timeout)
            .map_err(|_| CameraError::Source("kamera nie odpowiada".into()))?
            .map_err(CameraError::Source)
    }
}

/// Czeka na zdjęcia przed poleceniem i zostawia wynik dla następnej prośby o obraz.
///
/// Host robi to przed zajęciem rdzenia: polecenie dostaje gotowe zdjęcie albo błąd, więc nawet
/// kamera, która nagle ucichła, nie wstrzymuje innych okien.
pub fn prepare(grabs: &[Grab], timeout: Duration) {
    let end = Instant::now() + timeout;
    let shots: Vec<Shot> = grabs
        .iter()
        .map(|g| {
            g.wait(end.saturating_duration_since(Instant::now()))
                .map_err(|e| match e {
                    CameraError::Source(e) => e,
                    e => e.to_string(),
                })
        })
        .collect();
    // wszystkie naraz, żeby zdjęcie z szybkiej kamery nie straciło ważności przy wolnej
    for (g, r) in grabs.iter().zip(shots) {
        g.shared.lock().ready = Some((Instant::now(), r));
    }
}

struct Stream {
    source: Source,
    shared: Arc<Shared>,
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.shared.lock().closed = true;
        self.shared.cond.notify_all();
    }
}

/// Otwarte kamery.
#[derive(Default)]
pub struct Hub {
    streams: BTreeMap<String, Stream>,
}

impl Hub {
    /// Prosi o klatkę zrobioną po tej chwili (`after: None`) albo nowszą niż `after`.
    pub fn grab(
        &mut self,
        name: &str,
        source: &Source,
        settings: &Settings,
        after: Option<u64>,
    ) -> Grab {
        self.streams
            .retain(|n, s| (n != name || s.source == *source) && !s.shared.lock().closed);
        let s = self
            .streams
            .entry(name.to_string())
            .or_insert_with(|| Stream {
                source: source.clone(),
                shared: start(source.clone(), settings.clone()),
            });
        let shared = s.shared.clone();
        let mut st = shared.lock();
        st.used = Instant::now();
        let newest = st.started;
        let ready = if after.is_none() {
            st.ready.take()
        } else {
            None
        };
        if let Some((_, r)) = ready.filter(|r| r.0.elapsed() < READY) {
            drop(st);
            return Grab {
                shared,
                want: 0,
                ready: Some(r),
            };
        }
        let want = match after {
            // numer z poprzedniego otwarcia kamery nic nie znaczy
            Some(n) if n <= newest => n + 1,
            _ => newest + 1,
        };
        st.want = st.want.max(want);
        if st.closed {
            // wątek skończył się w tej chwili: otwórz kamerę od nowa
            drop(st);
            self.streams.remove(name);
            return self.grab(name, source, settings, after);
        }
        drop(st);
        shared.cond.notify_all();
        Grab {
            shared,
            want,
            ready: None,
        }
    }

    pub fn close(&mut self, name: &str) {
        self.streams.remove(name);
    }

    /// Czy kamera jest otwarta i ostatnio dawała obraz.
    pub fn is_open(&self, name: &str) -> bool {
        self.streams.get(name).is_some_and(|s| {
            let s = s.shared.lock();
            s.opened && !s.closed && matches!(s.latest, Some((_, Ok(_))))
        })
    }
}

fn start(source: Source, settings: Settings) -> Arc<Shared> {
    let shared = Arc::new(Shared {
        state: Mutex::new(State {
            latest: None,
            ready: None,
            started: 0,
            want: 0,
            used: Instant::now(),
            closed: false,
            opened: false,
            controls: Vec::new(),
            sizes: Vec::new(),
            jobs: VecDeque::new(),
        }),
        cond: Condvar::new(),
    });
    let s = shared.clone();
    let r = std::thread::Builder::new()
        .name("kamera".into())
        .spawn(move || work(&s, &source, settings));
    if let Err(e) = r {
        let mut s = shared.lock();
        s.latest = Some((u64::MAX, Err(e.to_string())));
    }
    shared
}

/// Zamyka strumień także wtedy, gdy biblioteka kamery spanikuje.
struct Closer<'a>(&'a Shared);

impl Drop for Closer<'_> {
    fn drop(&mut self) {
        self.0.lock().closed = true;
        self.0.cond.notify_all();
    }
}

fn work(sh: &Arc<Shared>, source: &Source, mut settings: Settings) {
    let _closer = Closer(sh);
    let pull = match source {
        Source::Http { .. } | Source::File { .. } => true,
        Source::Usb { device, .. } => crate::usb::is_fake(device),
        _ => false,
    };
    let mut feed: Option<Box<dyn Feed>> = None;
    loop {
        // oddziela kolejne pobrania; prośba o zdjęcie i zamknięcie budzą wątek
        let (n, jobs) = {
            let mut s = sh.lock();
            loop {
                if s.closed || s.used.elapsed() > IDLE {
                    s.closed = true;
                    return;
                }
                if !pull || s.want > s.started || !s.jobs.is_empty() {
                    break;
                }
                s = sh
                    .cond
                    .wait_timeout(s, Duration::from_millis(250))
                    .unwrap_or_else(|e| e.into_inner())
                    .0;
            }
            let n = (pull && s.want > s.started).then(|| {
                s.started += 1;
                s.started
            });
            (n, std::mem::take(&mut s.jobs))
        };
        let publish = |r: Result<Raw, String>| {
            let mut s = sh.lock();
            let n = n.unwrap_or_else(|| {
                s.started += 1;
                s.started
            });
            s.latest = Some((n, r.map(Arc::new)));
            drop(s);
            sh.cond.notify_all();
        };
        let f = match &mut feed {
            Some(f) => f,
            None => match open(source, sh) {
                Ok(mut f) => {
                    for (name, v) in &settings {
                        // ustawienie zapisane dla innego egzemplarza kamery nie blokuje obrazu
                        let _ = f.set(name, *v);
                    }
                    let (c, z) = (f.controls(), f.sizes());
                    let mut s = sh.lock();
                    (s.controls, s.sizes, s.opened) = (c, z, true);
                    drop(s);
                    feed.insert(f)
                }
                Err(e) => {
                    for (_, _, tx) in jobs {
                        let _ = tx.send(Err(e.clone()));
                    }
                    publish(Err(e));
                    pause(sh, RETRY);
                    continue;
                }
            },
        };
        if !jobs.is_empty() {
            let mut replies = Vec::new();
            for (name, v, tx) in jobs {
                let r = f.set(&name, v);
                if r.is_ok() {
                    settings.insert(name, v);
                }
                replies.push((tx, r));
            }
            // najpierw nowe wartości, potem odpowiedź: polecenie od razu je czyta
            sh.lock().controls = f.controls();
            for (tx, r) in replies {
                let _ = tx.send(r);
            }
        }
        if pull && n.is_none() {
            continue;
        }
        let r = f.next();
        let failed = r.is_err();
        if failed && sh.done() {
            return;
        }
        if failed {
            sh.lock().opened = false;
        }
        publish(r);
        if failed {
            feed = None;
            pause(sh, RETRY);
        } else if pull {
            pause(sh, PULL_GAP);
        }
    }
}

/// Czeka, ale kończy od razu po zamknięciu kamery.
fn pause(sh: &Shared, t: Duration) {
    let end = Instant::now() + t;
    let mut s = sh.lock();
    while !s.closed {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return;
        }
        s = sh
            .cond
            .wait_timeout(s, left)
            .unwrap_or_else(|e| e.into_inner())
            .0;
    }
}

fn open(source: &Source, sh: &Arc<Shared>) -> Result<Box<dyn Feed>, String> {
    Ok(match source {
        Source::Usb { device, size } => crate::usb::open(device, *size)?,
        Source::Mjpeg { url, auth_env } => {
            let auth = login(auth_env.as_deref())?;
            let mut f = Mjpeg {
                url: url.clone(),
                auth,
                body: None,
                split: Splitter::default(),
                since: Instant::now(),
            };
            f.connect()?;
            Box::new(f)
        }
        Source::Http { url, auth_env } => Box::new(Snapshot {
            agent: agent(Some(CONNECT)),
            url: url.clone(),
            auth: login(auth_env.as_deref())?,
        }),
        Source::Rtsp { url, auth_env } => {
            Box::new(Rtsp::start(url, login(auth_env.as_deref())?, sh)?)
        }
        Source::File { path } => Box::new(Picture(path.clone())),
    })
}

/// `użytkownik:hasło` ze zmiennej środowiskowej.
fn login(env: Option<&str>) -> Result<Option<String>, String> {
    env.map(|n| {
        std::env::var(n)
            .ok()
            .filter(|v| v.contains(':'))
            .ok_or_else(|| {
                format!(
                    "brak zmiennej środowiskowej {n} z danymi logowania w postaci użytkownik:hasło"
                )
            })
    })
    .transpose()
}

// ---------- plik ----------

pub(crate) fn read_picture(path: &str) -> Result<Raw, String> {
    let e = |e: std::io::Error| format!("{path}: {e}");
    let mut b = Vec::new();
    std::fs::File::open(path)
        .map_err(e)?
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut b)
        .map_err(e)?;
    if b.len() > MAX_BYTES {
        return Err(format!("{path}: plik większy niż 64 MB"));
    }
    Ok(Raw::encoded(b))
}

struct Picture(String);

impl Feed for Picture {
    fn next(&mut self) -> Result<Raw, String> {
        read_picture(&self.0)
    }
}

// ---------- HTTP ----------

fn agent(whole: Option<Duration>) -> ureq::Agent {
    use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
    ureq::Agent::config_builder()
        .timeout_global(whole)
        .timeout_connect(Some(CONNECT))
        .timeout_recv_response(Some(CONNECT))
        .timeout_recv_body(Some(RENEW))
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

fn get(a: &ureq::Agent, url: &str, auth: Option<&str>) -> Result<ureq::Body, String> {
    use base64::Engine;
    let mut q = a.get(url);
    if let Some(l) = auth {
        let l = base64::engine::general_purpose::STANDARD.encode(l);
        q = q.header("Authorization", format!("Basic {l}"));
    }
    let r = q.call().map_err(|e| format!("kamera HTTP: {e}"))?;
    match r.status().as_u16() {
        200 => Ok(r.into_body()),
        401 | 403 => Err("kamera odmówiła dostępu — sprawdź dane logowania".into()),
        c => Err(format!("kamera odpowiedziała kodem {c}")),
    }
}

struct Snapshot {
    agent: ureq::Agent,
    url: String,
    auth: Option<String>,
}

impl Feed for Snapshot {
    fn next(&mut self) -> Result<Raw, String> {
        let b = get(&self.agent, &self.url, self.auth.as_deref())?
            .with_config()
            .limit(MAX_BYTES as u64)
            .read_to_vec()
            .map_err(|e| format!("kamera HTTP: {e}"))?;
        Ok(Raw::encoded(b))
    }
}

struct Mjpeg {
    url: String,
    auth: Option<String>,
    body: Option<ureq::BodyReader<'static>>,
    split: Splitter,
    since: Instant,
}

impl Mjpeg {
    fn connect(&mut self) -> Result<(), String> {
        let b = get(&agent(None), &self.url, self.auth.as_deref())?;
        self.body = Some(b.into_reader());
        self.split = Splitter::default();
        self.since = Instant::now();
        Ok(())
    }
}

impl Feed for Mjpeg {
    fn next(&mut self) -> Result<Raw, String> {
        let mut buf = vec![0; 64 * 1024];
        loop {
            if let Some(b) = self.split.next_image()? {
                return Ok(Raw::encoded(b));
            }
            let Some(body) = &mut self.body else {
                return Err("kamera nie jest połączona".into());
            };
            match body.read(&mut buf) {
                Ok(0) => return Err("kamera zakończyła strumień".into()),
                Ok(n) => self.split.push(&buf[..n]),
                // minął czas jednego połączenia, a nie awaria
                Err(_) if self.since.elapsed() + CONNECT >= RENEW => self.connect()?,
                Err(e) => return Err(format!("kamera HTTP: {e}")),
            }
        }
    }
}

// ---------- RTSP przez ffmpeg ----------

struct Rtsp {
    child: Arc<Mutex<Child>>,
    out: std::process::ChildStdout,
    split: Splitter,
    /// Koniec komunikatów programu, bez danych logowania.
    log: Arc<Mutex<String>>,
}

impl Rtsp {
    fn start(url: &str, auth: Option<String>, sh: &Arc<Shared>) -> Result<Rtsp, String> {
        let program = std::env::var("BURNCRAFT_FFMPEG").unwrap_or_else(|_| "ffmpeg".into());
        let full = match &auth {
            None => url.to_string(),
            Some(l) => {
                let (scheme, rest) = url.split_once("://").unwrap_or(("rtsp", url));
                let (user, pass) = l.split_once(':').unwrap_or((l, ""));
                format!("{scheme}://{}:{}@{rest}", escape(user), escape(pass))
            }
        };
        let mut c = Command::new(&program);
        c.args(["-hide_banner", "-loglevel", "error", "-nostdin"])
            .args(["-rtsp_transport", "tcp", "-i", &full])
            .args(["-an", "-r", "10", "-c:v", "mjpeg", "-q:v", "3"])
            .args(["-f", "image2pipe", "pipe:1"])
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
                "nie znaleziono programu ffmpeg — kamera RTSP go wymaga; zainstaluj go i uruchom BurnCraft ponownie"
                    .to_string()
            } else {
                format!("ffmpeg: {e}")
            }
        })?;
        let (Some(out), Some(mut err)) = (child.stdout.take(), child.stderr.take()) else {
            return Err("ffmpeg: brak wyjścia".into());
        };
        let child = Arc::new(Mutex::new(child));
        let log = Arc::new(Mutex::new(String::new()));
        let (l, shown) = (log.clone(), url.to_string());
        std::thread::spawn(move || {
            let mut b = [0; 1024];
            while let Ok(n @ 1..) = err.read(&mut b) {
                let mut t = l.lock().unwrap_or_else(|e| e.into_inner());
                if t.len() < 4000 {
                    t.push_str(&String::from_utf8_lossy(&b[..n]));
                    // ffmpeg powtarza adres w komunikacie błędu
                    *t = t.replace(&full, &shown);
                }
            }
        });
        // odczyt klatki blokuje, więc program zatrzymuje osobny wątek
        let (c, s) = (child.clone(), sh.clone());
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(250));
            let mut c = c.lock().unwrap_or_else(|e| e.into_inner());
            if s.done() {
                let _ = c.kill();
            }
            if !matches!(c.try_wait(), Ok(None)) {
                return;
            }
        });
        Ok(Rtsp {
            child,
            out,
            split: Splitter::default(),
            log,
        })
    }
}

fn escape(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

impl Feed for Rtsp {
    fn next(&mut self) -> Result<Raw, String> {
        let mut buf = vec![0; 64 * 1024];
        loop {
            if let Some(b) = self.split.next_image()? {
                return Ok(Raw::encoded(b));
            }
            match self.out.read(&mut buf) {
                Ok(n @ 1..) => self.split.push(&buf[..n]),
                _ => {
                    std::thread::sleep(Duration::from_millis(100));
                    let t = self.log.lock().unwrap_or_else(|e| e.into_inner());
                    let last = t.trim().lines().last().unwrap_or("koniec strumienia");
                    return Err(format!("kamera RTSP: {last}"));
                }
            }
        }
    }
}

impl Drop for Rtsp {
    fn drop(&mut self) {
        let mut c = self.child.lock().unwrap_or_else(|e| e.into_inner());
        let _ = c.kill();
        let _ = c.wait();
    }
}
