//! HEIC przez kodek systemu (ADR 0018 §6): program nie zawiera dekodera HEVC. Dekoduje
//! osobny proces, więc uszkodzony plik nie zagraża programowi.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use crate::ImageError;

const MISSING: &str = "HEIC: brak kodeka w systemie. Windows: zainstaluj ze sklepu Microsoft „Rozszerzenia obrazów HEIF” i „Rozszerzenia wideo HEVC”. Linux: pakiet z programem heif-dec (libheif). Możesz też zapisać zdjęcie jako JPG";
const TIMEOUT: Duration = Duration::from_secs(60);

/// Czy to plik HEIC/HEIF (kontener ISO z marką obrazu HEVC).
pub(crate) fn is_heic(b: &[u8]) -> bool {
    if b.get(4..8) != Some(b"ftyp") {
        return false;
    }
    let len = u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize;
    let end = len.clamp(16, 256).min(b.len());
    let brand = |i: usize| b.get(i..i + 4);
    // marka główna i zgodne (numer wersji pomiędzy nimi nie jest marką)
    std::iter::once(8)
        .chain((16..end.saturating_sub(3)).step_by(4))
        .any(|i| {
            matches!(
                brand(i),
                Some(b"heic" | b"heix" | b"heim" | b"heis" | b"hevc" | b"hevx")
            )
        })
}

#[cfg(windows)]
fn commands(input: &std::path::Path, output: &std::path::Path) -> Vec<Command> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    // WIC przez .NET: ścieżki w zmiennych środowiska, więc nie są częścią skryptu
    const SCRIPT: &str = "$ErrorActionPreference='Stop'; try { \
        Add-Type -AssemblyName PresentationCore,WindowsBase; \
        $s=[IO.File]::OpenRead($env:BC_HEIC_IN); \
        $d=[Windows.Media.Imaging.BitmapDecoder]::Create($s,'PreservePixelFormat','OnLoad'); \
        $f=New-Object Windows.Media.Imaging.FormatConvertedBitmap($d.Frames[0],[Windows.Media.PixelFormats]::Bgr24,$null,0); \
        $e=New-Object Windows.Media.Imaging.PngBitmapEncoder; \
        $e.Frames.Add([Windows.Media.Imaging.BitmapFrame]::Create($f)); \
        $o=[IO.File]::Create($env:BC_HEIC_OUT); $e.Save($o); $o.Close() \
        } catch { $x=$_.Exception; while($x.InnerException){$x=$x.InnerException}; \
        if($x -is [NotSupportedException] -or $x.HResult -eq -2003292336){exit 3}; exit 4 }";
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    let exe = std::path::Path::new(&root).join("System32\\WindowsPowerShell\\v1.0\\powershell.exe");
    let mut c = Command::new(exe);
    c.args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT])
        .env("BC_HEIC_IN", input)
        .env("BC_HEIC_OUT", output)
        .creation_flags(CREATE_NO_WINDOW);
    vec![c]
}

#[cfg(target_os = "macos")]
fn commands(input: &std::path::Path, output: &std::path::Path) -> Vec<Command> {
    let mut c = Command::new("/usr/bin/sips");
    c.args(["-s", "format", "png"])
        .arg(input)
        .arg("--out")
        .arg(output);
    vec![c]
}

#[cfg(not(any(windows, target_os = "macos")))]
fn commands(input: &std::path::Path, output: &std::path::Path) -> Vec<Command> {
    ["heif-dec", "heif-convert"]
        .iter()
        .map(|p| {
            let mut c = Command::new(p);
            c.arg(input).arg(output);
            c
        })
        .collect()
}

/// Własny folder tymczasowy, usuwany razem z zawartością.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> std::io::Result<TempDir> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut b = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
        let mut tries = 0;
        loop {
            let time = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let p = std::env::temp_dir().join(format!("bc-heic-{}-{time}-{n}", std::process::id()));
            // istniejący folder to błąd: nie wchodzimy do cudzego
            match b.create(&p) {
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && tries < 16 => tries += 1,
                r => return r.map(|()| TempDir(p)),
            }
        }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Zamienia HEIC na PNG kodekiem systemu.
pub(crate) fn to_png(bytes: &[u8]) -> Result<Vec<u8>, ImageError> {
    let io = |e: std::io::Error| ImageError::Broken(format!("HEIC: plik tymczasowy: {e}"));
    let dir = TempDir::new().map_err(io)?;
    let (input, output) = (dir.0.join("a.heic"), dir.0.join("a.png"));
    std::fs::write(&input, bytes).map_err(io)?;
    for mut c in commands(&input, &output) {
        let child = c
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        let mut child = match child {
            Ok(c) => c,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(ImageError::Unsupported(format!("HEIC: {e}"))),
        };
        let start = Instant::now();
        let status = loop {
            if let Some(s) = child.try_wait().map_err(io)? {
                break s;
            }
            if start.elapsed() > TIMEOUT {
                let _ = child.kill();
                let _ = child.wait();
                return Err(ImageError::Broken(
                    "HEIC: kodek systemu nie odpowiedział w ciągu minuty".into(),
                ));
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        if status.code() == Some(3) {
            return Err(ImageError::Unsupported(MISSING.into()));
        }
        return match std::fs::read(&output) {
            Ok(png) if status.success() => Ok(png),
            _ => Err(ImageError::Broken(
                "HEIC: kodek systemu nie odczytał tego pliku".into(),
            )),
        };
    }
    Err(ImageError::Unsupported(MISSING.into()))
}
