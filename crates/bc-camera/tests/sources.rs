//! Źródła obrazu: strumień MJPEG, zdjęcie HTTP, RTSP przez zastępczy ffmpeg, plik i kamera
//! próbna USB.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Once};
use std::time::{Duration, Instant};

use bc_camera::config::{Camera, Setting, Source};
use bc_camera::frame::{Frame, Pixels, Raw};
use bc_camera::mjpeg::Splitter;
use bc_camera::rig::Rig;
use bc_camera::stream::prepare;
use bc_camera::usb;

const WAIT: Duration = Duration::from_secs(8);

fn dir() -> PathBuf {
    let d = std::env::temp_dir().join(format!("bc-camera-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn solid(v: u8) -> Frame {
    Frame {
        w: 64,
        h: 48,
        rgb: vec![v; 64 * 48 * 3],
    }
}

fn setup() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        std::fs::write(dir().join("fake.png"), solid(100).png().unwrap()).unwrap();
        std::fs::write(dir().join("rtsp.jpg"), solid(60).jpeg(90).unwrap()).unwrap();
        std::env::set_var("BURNCRAFT_FAKE_CAMERA", dir().join("fake.png"));
        std::env::set_var("FAKE_FFMPEG_JPEG", dir().join("rtsp.jpg"));
        std::env::set_var("BURNCRAFT_FFMPEG", env!("CARGO_BIN_EXE_bc-fake-ffmpeg"));
        std::env::set_var("CAMERA_TEST_LOGIN", "jan:ha:sło");
    });
}

fn camera(name: &str, source: Source) -> Camera {
    Camera {
        name: name.into(),
        source,
        device: None,
        in_overlay: true,
        settings: Default::default(),
        presets: Default::default(),
        lens: None,
        alignment: None,
        on_head: false,
        aligned_at: None,
    }
}

fn rig(source: Source) -> Rig {
    setup();
    let mut r = Rig::default();
    r.put(None, camera("k", source)).unwrap();
    r
}

fn shot(r: &mut Rig) -> Result<(u64, Frame), String> {
    let g = r.grab("k", None).map_err(|e| e.to_string())?;
    let (n, f) = g.wait(WAIT).map_err(|e| e.to_string())?;
    Ok((n, f.frame().map_err(|e| e.to_string())?))
}

fn level(f: &Frame) -> u8 {
    f.rgb[f.rgb.len() / 2]
}

/// Serwer jednej odpowiedzi na połączenie; `answer` dostaje nagłówki i numer żądania.
fn serve(
    answer: impl Fn(&str, usize, &mut TcpStream) + Send + Sync + 'static,
) -> (String, Arc<AtomicUsize>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/cam", l.local_addr().unwrap());
    let count = Arc::new(AtomicUsize::new(0));
    let c = count.clone();
    let answer = Arc::new(answer);
    std::thread::spawn(move || {
        for s in l.incoming() {
            let (mut s, n, a) = (s.unwrap(), c.fetch_add(1, Ordering::SeqCst), answer.clone());
            std::thread::spawn(move || {
                let mut head = String::new();
                let mut r = BufReader::new(s.try_clone().unwrap());
                while r.read_line(&mut head).unwrap_or(0) > 2 {}
                a(&head, n, &mut s);
            });
        }
    });
    (url, count)
}

fn respond(s: &mut TcpStream, status: &str, body: &[u8]) {
    let _ = write!(
        s,
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = s.write_all(body);
}

#[test]
fn req_12_003_splitter_finds_frames_in_any_chunks() {
    let (a, b) = (solid(10).jpeg(80).unwrap(), solid(200).jpeg(80).unwrap());
    // miniatura w nagłówku ma własne FF D9
    let mut c = vec![
        0xFF, 0xD8, 0xFF, 0xE1, 0x00, 0x08, 0xFF, 0xD8, 0xFF, 0xD9, 1, 2,
    ];
    c.extend(&a[2..]);
    let mut s = b"--b\r\nContent-Type: image/jpeg\r\nContent-Length: 5\r\n\r\n".to_vec();
    s.extend(&a);
    s.extend(b"\r\n--b\r\n\xFF\xD8\xFF\x00 smieci \r\n");
    s.extend(&b);
    s.extend(&c);
    for size in [1, 7, 1000, s.len()] {
        let mut p = Splitter::default();
        let mut out = Vec::new();
        for part in s.chunks(size) {
            p.push(part);
            while let Some(f) = p.next_image().unwrap() {
                out.push(f);
            }
        }
        assert_eq!(out, [a.clone(), b.clone(), c.clone()], "porcje po {size}");
    }
    assert_eq!(level(&Frame::decode(&c).unwrap()), 10);
}

#[test]
fn req_12_003_mjpeg_stream_gives_fresh_frames() {
    let (url, count) = serve(|head, _, s| {
        // „jan:ha:sło” w Base64
        if !head.contains("Basic amFuOmhhOnPFgm8=") {
            return respond(s, "401 Unauthorized", b"");
        }
        let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: multipart/x-mixed-replace; boundary=b\r\nConnection: close\r\n\r\n");
        for i in 0..2000u32 {
            let j = solid((i % 200) as u8 + 20).jpeg(95).unwrap();
            let head = format!(
                "--b\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\n\r\n",
                j.len()
            );
            if s.write_all(head.as_bytes())
                .and_then(|()| s.write_all(&j))
                .and_then(|()| s.write_all(b"\r\n"))
                .is_err()
            {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    });
    let with = |auth: Option<&str>| Source::Mjpeg {
        url: url.clone(),
        auth_env: auth.map(str::to_string),
    };
    let e = shot(&mut rig(with(None))).unwrap_err();
    assert!(e.contains("dane logowania"), "{e}");
    let e = shot(&mut rig(with(Some("CAMERA_TEST_NONE")))).unwrap_err();
    assert!(e.contains("CAMERA_TEST_NONE"), "{e}");
    let before = count.load(Ordering::SeqCst);
    let mut r = rig(with(Some("CAMERA_TEST_LOGIN")));
    let (n1, f1) = shot(&mut r).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    let (n2, f2) = shot(&mut r).unwrap();
    assert!(n2 > n1 + 3, "{n1} {n2}");
    assert_ne!(level(&f1), level(&f2));
    // jedno połączenie na wiele klatek
    assert_eq!(count.load(Ordering::SeqCst), before + 1);
    // podgląd: następna klatka po podanej
    let (n3, _) = r.grab("k", Some(n2)).unwrap().wait(WAIT).unwrap();
    assert!(n3 > n2);
}

#[test]
fn req_12_004_snapshot_is_taken_after_the_request() {
    let (url, count) = serve(|_, n, s| {
        if n == 2 {
            respond(s, "503 Busy", b"");
        } else {
            respond(s, "200 OK", &solid(20 + 40 * n as u8).png().unwrap());
        }
    });
    let mut r = rig(Source::Http {
        url,
        auth_env: None,
    });
    assert_eq!(level(&shot(&mut r).unwrap().1), 20);
    assert_eq!(level(&shot(&mut r).unwrap().1), 60);
    // bez prośby program nie pobiera zdjęć
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(count.load(Ordering::SeqCst), 2);
    let e = shot(&mut r).unwrap_err();
    assert!(e.contains("503"), "{e}");
    // po awarii kamera wraca sama
    assert_eq!(level(&shot(&mut r).unwrap().1), 140);
}

/// Host robi zdjęcie przed poleceniem: polecenie dostaje je od razu, a następne robi nowe.
#[test]
fn req_16_006_prepared_picture_is_used_once() {
    let (url, count) = serve(|_, n, s| {
        if n == 1 {
            respond(s, "503 Busy", b"");
        } else {
            respond(s, "200 OK", &solid(20 + 40 * n as u8).png().unwrap());
        }
    });
    let mut r = rig(Source::Http {
        url,
        auth_env: None,
    });
    let ready = |r: &mut Rig| prepare(&[r.grab("k", None).unwrap()], WAIT);
    ready(&mut r);
    assert_eq!(level(&shot(&mut r).unwrap().1), 20);
    ready(&mut r);
    let n = count.load(Ordering::SeqCst);
    assert!(shot(&mut r).unwrap_err().contains("503"));
    assert_eq!(count.load(Ordering::SeqCst), n);
    assert_eq!(level(&shot(&mut r).unwrap().1), 100);
}

#[test]
fn req_12_002_rtsp_goes_through_ffmpeg_and_hides_the_password() {
    let with = |url: &str| Source::Rtsp {
        url: url.into(),
        auth_env: Some("CAMERA_TEST_LOGIN".into()),
    };
    let mut r = rig(with("rtsp://10.0.0.9/strumien"));
    let (n, f) = shot(&mut r).unwrap();
    assert!(level(&f).abs_diff(60) < 3);
    assert!(shot(&mut r).unwrap().0 > n);
    let e = shot(&mut rig(with("rtsp://10.0.0.9/brak"))).unwrap_err();
    assert!(e.contains("Connection refused"), "{e}");
    assert!(!e.contains("jan") && !e.contains("ha%3A"), "{e}");
}

#[test]
fn req_12_001_usb_camera_is_listed_and_controlled() {
    setup();
    let d = usb::devices().unwrap();
    let fake = d.iter().find(|d| d.name == "Kamera próbna").unwrap();
    let mut r = rig(Source::Usb {
        device: fake.id.clone(),
        size: None,
    });
    assert_eq!(level(&shot(&mut r).unwrap().1), 100);
    let g = r.grab("k", None).unwrap();
    let (c, sizes) = g.controls(WAIT).unwrap();
    assert_eq!(sizes[0], [1920, 1080]);
    assert!(["exposure", "white_balance", "focus"]
        .iter()
        .all(|n| c.iter().any(|c| c.name == *n && c.auto == Some(true))));
    // REQ-12-018: ręczna ekspozycja o stopień mniejsza
    let half = Setting {
        value: -1,
        auto: false,
    };
    g.set("exposure", half, WAIT).unwrap();
    assert_eq!(level(&shot(&mut r).unwrap().1), 50);
    assert!(g
        .set(
            "exposure",
            Setting {
                value: 99,
                auto: false
            },
            WAIT
        )
        .is_err());
    assert!(g.set("zoom", half, WAIT).is_err());
    // odpowiedź przychodzi dopiero z nową listą regulacji
    for i in 0..300 {
        let v = Setting {
            value: i % 2 - 1,
            auto: false,
        };
        g.set("exposure", v, WAIT).unwrap();
        let (c, _) = g.controls(WAIT).unwrap();
        let e = c.iter().find(|c| c.name == "exposure").unwrap();
        assert_eq!((e.value, e.auto), (v.value, Some(false)), "{i}");
    }
    // zapisane ustawienia obowiązują po ponownym otwarciu
    r.camera_mut("k").unwrap().settings.insert(
        "exposure".into(),
        Setting {
            value: 1,
            auto: false,
        },
    );
    let c = r.camera("k").unwrap().clone();
    let mut r = Rig::default();
    r.put(None, c).unwrap();
    assert_eq!(level(&shot(&mut r).unwrap().1), 200);
}

#[test]
fn req_12_022_picture_from_disk_is_read_again_every_time() {
    let p = dir().join("zdjęcie.png");
    std::fs::write(&p, solid(30).png().unwrap()).unwrap();
    let mut r = rig(Source::File {
        path: p.to_string_lossy().into_owned(),
    });
    assert_eq!(level(&shot(&mut r).unwrap().1), 30);
    std::fs::write(&p, solid(90).png().unwrap()).unwrap();
    assert_eq!(level(&shot(&mut r).unwrap().1), 90);
    std::fs::write(&p, b"to nie obraz").unwrap();
    assert!(shot(&mut r).is_err());
    std::fs::remove_file(&p).unwrap();
    assert!(shot(&mut r).is_err());
}

#[test]
fn req_12_001_raw_pixel_formats_become_rgb() {
    let raw = |pixels, data: Vec<u8>| {
        Raw {
            w: 2,
            h: 2,
            pixels,
            data,
        }
        .frame()
    };
    // biały i czarny w zakresie 16–235
    let f = raw(Pixels::Yuyv, vec![235, 128, 16, 128, 235, 128, 16, 128]).unwrap();
    assert!(f.rgb[0] > 252 && f.rgb[3] < 3, "{f:?}");
    let f = raw(Pixels::Nv12, vec![235, 16, 235, 16, 128, 128]).unwrap();
    assert!(f.rgb[0] > 252 && f.rgb[3] < 3, "{f:?}");
    // czerwony
    let f = raw(Pixels::Yuyv, vec![81, 90, 81, 240, 81, 90, 81, 240]).unwrap();
    assert!(f.rgb[0] > 245 && f.rgb[1] < 10 && f.rgb[2] < 10, "{f:?}");
    let f = raw(Pixels::Bgr, vec![1, 2, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0]).unwrap();
    assert_eq!(f.rgb[..3], [3, 2, 1]);
    assert_eq!(raw(Pixels::Gray, vec![5; 4]).unwrap().rgb, [5; 12]);
    assert!(raw(Pixels::Rgb, vec![0; 11]).is_err());
}

#[test]
fn req_12_003_dead_camera_answers_in_time() {
    // serwer przyjmuje połączenie i milczy
    let (url, _) = serve(|_, _, _| std::thread::sleep(Duration::from_secs(20)));
    let mut r = rig(Source::Mjpeg {
        url,
        auth_env: None,
    });
    let t = Instant::now();
    assert!(shot(&mut r).is_err());
    assert!(t.elapsed() < Duration::from_secs(9), "{:?}", t.elapsed());
}

#[test]
fn req_12_003_addresses_with_passwords_are_refused() {
    let bad = [
        Source::Mjpeg {
            url: "http://jan:haslo@10.0.0.9/".into(),
            auth_env: None,
        },
        Source::Http {
            url: "file:///etc/passwd".into(),
            auth_env: None,
        },
        Source::Http {
            url: "http://10.0.0.9/a b".into(),
            auth_env: None,
        },
        Source::Http {
            url: "http://10.0.0.9/".into(),
            auth_env: Some("jan:haslo".into()),
        },
        Source::Rtsp {
            url: "http://10.0.0.9/".into(),
            auth_env: None,
        },
        Source::Rtsp {
            url: "-i".into(),
            auth_env: None,
        },
        Source::File {
            path: "zdjecie.png".into(),
        },
        Source::Usb {
            device: " ".into(),
            size: None,
        },
    ];
    for s in bad {
        assert!(s.validate().is_err(), "{s:?}");
    }
}

#[test]
fn req_12_019_settings_survive_a_restart_and_a_broken_file_is_kept() {
    setup();
    let d = dir().join("prefs");
    let _ = std::fs::remove_dir_all(&d);
    let mut r = Rig::default();
    r.open(&d);
    r.put(
        None,
        camera(
            "góra",
            Source::File {
                path: dir().join("fake.png").to_string_lossy().into_owned(),
            },
        ),
    )
    .unwrap();
    assert!(r.put(None, r.camera("góra").unwrap().clone()).is_err());
    r.store().unwrap();
    let mut again = Rig::default();
    again.open(&d);
    assert_eq!(again.config(), r.config());
    std::fs::write(d.join("cameras.json"), b"{zepsuty").unwrap();
    let mut broken = Rig::default();
    broken.open(&d);
    assert!(broken.config().cameras.is_empty());
    assert_eq!(
        std::fs::read(d.join("cameras.json.bad")).unwrap(),
        b"{zepsuty"
    );
}
