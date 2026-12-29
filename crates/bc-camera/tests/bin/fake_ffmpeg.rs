//! Zastępczy ffmpeg do testu kamery RTSP: sprawdza argumenty i w kółko wypisuje plik JPEG.
use std::io::Write;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let url = args
        .iter()
        .position(|a| a == "-i")
        .and_then(|i| args.get(i + 1))
        .cloned()
        .unwrap_or_default();
    if url.contains("/brak") {
        eprintln!("{url}: Connection refused");
        std::process::exit(1);
    }
    let file = std::env::var("FAKE_FFMPEG_JPEG").expect("FAKE_FFMPEG_JPEG");
    let data = std::fs::read(file).expect("jpeg");
    let mut out = std::io::stdout();
    while out.write_all(&data).and_then(|()| out.flush()).is_ok() {
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
}
