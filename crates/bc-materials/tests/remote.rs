//! Wspólna biblioteka materiałów (REQ-07-093, ADR 0021 §5): dwa komputery i folder,
//! serwer HTTP albo repozytorium Git.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use bc_materials::remote::{Remote, RemoteKind, SHARED_FILE};
use bc_materials::{Entry, Library, Store, SyncPolicy};

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("bc-remote-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn entry(id: &str, material: &str, speed: f64, ms: u64) -> Entry {
    serde_json::from_value(serde_json::json!({
        "id": id, "material": material, "thickness": 3, "operation": "Cięcie",
        "settings": {"mode": "line", "speed": speed}, "modified_ms": ms
    }))
    .unwrap()
}

/// Komputer z własną biblioteką.
struct Pc(Store);

impl Pc {
    fn new(dir: &Path, name: &str, remote: &Remote) -> Pc {
        let s = Store::new(dir.join(name));
        s.set_remote(Some(remote.clone())).unwrap();
        Pc(s)
    }

    fn put(&self, e: Entry) {
        let before = self.0.load().unwrap();
        let mut l = before.clone();
        l.put(e);
        self.0.save(&l, &before).unwrap();
    }

    fn delete(&self, id: &str) {
        let before = self.0.load().unwrap();
        let mut l = before.clone();
        l.entries.retain(|e| e.id != id);
        self.0.save(&l, &before).unwrap();
    }

    fn sync(&self) -> bc_materials::SyncReport {
        self.0.sync(SyncPolicy::Newer, false).unwrap().report
    }

    fn all(&self) -> Vec<(String, f64)> {
        let l = self.0.load().unwrap();
        l.entries
            .iter()
            .map(|e| (e.id.clone(), e.settings.speed))
            .collect()
    }
}

fn at(kind: RemoteKind, location: &str) -> Remote {
    let mut r = Remote {
        kind,
        location: location.into(),
        branch: None,
        auth_env: None,
    };
    r.normalize().unwrap();
    r
}

/// Te same kroki dla każdego miejsca: dodanie, zmiana, usunięcie, zmiana po obu stronach.
fn two_computers(dir: &Path, remote: &Remote) {
    let (a, b) = (Pc::new(dir, "a", remote), Pc::new(dir, "b", remote));
    a.put(entry("m1", "Akryl", 10.0, 1));
    b.put(entry("m2", "Buk", 20.0, 1));
    let r = a.sync();
    assert_eq!((r.sent.added, r.received.added), (1, 0));
    let r = b.sync();
    assert_eq!((r.sent.added, r.received.added), (1, 1));
    a.sync();
    let both = vec![("m1".to_string(), 10.0), ("m2".to_string(), 20.0)];
    assert_eq!((a.all(), b.all()), (both.clone(), both));
    // bez zmian: nic do przesłania
    let r = a.sync();
    assert_eq!(r, bc_materials::SyncReport::default());

    a.put(entry("m1", "Akryl", 11.0, 5));
    b.delete("m2");
    b.sync();
    let r = a.sync();
    assert_eq!((r.sent.updated, r.received.deleted), (1, 1));
    b.sync();
    assert_eq!(b.all(), [("m1".to_string(), 11.0)]);

    // zmiana po obu stronach: wygrywa nowsza, a wpis jest zgłoszony
    a.put(entry("m1", "Akryl", 12.0, 30));
    b.put(entry("m1", "Akryl", 13.0, 20));
    b.sync();
    let r = a.sync();
    assert_eq!(r.conflicts.len(), 1);
    b.sync();
    assert_eq!((a.all()[0].1, b.all()[0].1), (12.0, 12.0));
}

#[test]
fn req_07_093_shared_folder() {
    let d = tmp("folder");
    let share = d.join("udział");
    std::fs::create_dir_all(&share).unwrap();
    let r = at(RemoteKind::Folder, share.to_str().unwrap());
    two_computers(&d, &r);
    // zdjęcie wędruje razem z wpisem
    let (a, b) = (Pc::new(&d, "a", &r), Pc::new(&d, "b", &r));
    let png = b"\x89PNG\r\n\x1a\nfoto".to_vec();
    let name = a.0.add_photo(&png).unwrap();
    let mut e = entry("m1", "Akryl", 14.0, 40);
    e.photos.push(name.clone());
    a.put(e);
    a.sync();
    b.sync();
    assert_eq!(b.0.photo(&name).unwrap(), png);
    // blokady i pliki tymczasowe znikają
    let left: Vec<_> = std::fs::read_dir(&share)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(left, [SHARED_FILE]);
    // zniknięcie wspólnego pliku nie usuwa wpisów
    std::fs::remove_file(share.join(SHARED_FILE)).unwrap();
    let n = a.all().len();
    a.sync();
    assert_eq!(a.all().len(), n);
    // niedostępny folder i uszkodzony plik: błąd bez zmian w bibliotece
    std::fs::write(share.join(SHARED_FILE), b"{").unwrap();
    assert!(a.0.sync(SyncPolicy::Newer, false).is_err());
    std::fs::remove_dir_all(&share).unwrap();
    let e = a.0.sync(SyncPolicy::Newer, false).unwrap_err();
    assert!(e.contains("niedostępny"), "{e}");
    assert_eq!(a.all().len(), n);
    std::fs::remove_dir_all(&d).unwrap();
}

/// Najprostszy serwer pliku z ETag; `Authorization` musi się zgadzać.
fn server(auth: Option<&'static str>) -> (String, Arc<Mutex<Option<Vec<u8>>>>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/materials.json", l.local_addr().unwrap());
    let file: Arc<Mutex<Option<Vec<u8>>>> = Default::default();
    let f = file.clone();
    std::thread::spawn(move || {
        let mut version = 0;
        for c in l.incoming() {
            let mut c = BufReader::new(c.unwrap());
            let mut line = String::new();
            c.read_line(&mut line).unwrap();
            let method = line.split(' ').next().unwrap_or("").to_string();
            let mut head = std::collections::HashMap::new();
            loop {
                let mut h = String::new();
                c.read_line(&mut h).unwrap();
                match h.trim().split_once(": ") {
                    Some((k, v)) => head.insert(k.to_lowercase(), v.to_string()),
                    None => break,
                };
            }
            let n = head.get("content-length").map_or(0, |v| v.parse().unwrap());
            let mut body = vec![0; n];
            c.read_exact(&mut body).unwrap();
            let mut file = f.lock().unwrap();
            let tag = format!("\"v{version}\"");
            let (code, out) = if head.get("authorization").map(String::as_str) != auth {
                (401, Vec::new())
            } else if method == "PUT" {
                let ok = match head.get("if-match") {
                    Some(m) => *m == tag && file.is_some(),
                    None => file.is_none(),
                };
                if ok {
                    version += 1;
                    *file = Some(body);
                    (204, Vec::new())
                } else {
                    (412, Vec::new())
                }
            } else {
                match &*file {
                    Some(b) => (200, b.clone()),
                    None => (404, Vec::new()),
                }
            };
            let c = c.get_mut();
            write!(c, "HTTP/1.1 {code} X\r\nETag: {tag}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", out.len()).unwrap();
            c.write_all(&out).unwrap();
        }
    });
    (url, file)
}

#[test]
fn req_07_093_http_server() {
    let d = tmp("http");
    let (url, _) = server(None);
    two_computers(&d, &at(RemoteKind::Http, &url));
    // dane logowania tylko ze zmiennej środowiskowej
    let (url, _) = server(Some("Bearer sekret"));
    let mut r = at(RemoteKind::Http, &url);
    let e = Pc::new(&d, "c", &r).0.sync(SyncPolicy::Newer, false);
    assert!(e.unwrap_err().contains("401"));
    r.auth_env = Some("BC_TEST_REMOTE_AUTH".into());
    let c = Pc::new(&d, "c", &r);
    let e = c.0.sync(SyncPolicy::Newer, false).unwrap_err();
    assert!(e.contains("BC_TEST_REMOTE_AUTH"), "{e}");
    std::env::set_var("BC_TEST_REMOTE_AUTH", "Bearer sekret");
    c.put(entry("m9", "Dąb", 5.0, 1));
    assert_eq!(c.sync().sent.added, 1);
    let saved = std::fs::read_to_string(d.join("c/materials-remote.json")).unwrap();
    assert!(!saved.contains("sekret"));
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn req_07_093_git_repository() {
    let d = tmp("git");
    let repo = d.join("wspolne.git");
    let ok = std::process::Command::new("git")
        .args(["init", "-q", "--bare"])
        .arg(&repo)
        .status()
        .expect("program git");
    assert!(ok.success());
    let r = at(RemoteKind::Git, repo.to_str().unwrap());
    two_computers(&d, &r);
    let log = std::process::Command::new("git")
        .arg("-C")
        .arg(&repo)
        .args(["log", "--all", "--format=%an <%ae>"])
        .output()
        .unwrap();
    let log = String::from_utf8(log.stdout).unwrap();
    // bez nazwiska i adresu z ustawień użytkownika
    assert!(!log.is_empty() && log.lines().all(|l| l == "BurnCraft <burncraft@localhost>"));
}

#[test]
fn req_07_093_merge_rules() {
    let lib = |v: &[Entry]| {
        let mut l = Library {
            entries: v.to_vec(),
            ..Library::default()
        };
        l.sort();
        l
    };
    let e = |id: &str, s: f64, ms: u64| entry(id, "Akryl", s, ms);
    let go = |b: &[Entry], m: &[Entry], t: &[Entry], p| {
        let (l, r) = Library::merge3(&lib(b), &lib(m), &lib(t), p);
        let v: Vec<f64> = l.entries.iter().map(|e| e.settings.speed).collect();
        (v, r)
    };
    let (old, a, b) = (e("x", 1.0, 1), e("x", 2.0, 2), e("x", 3.0, 3));
    let one = std::slice::from_ref;
    for (p, want) in [
        (SyncPolicy::Newer, 3.0),
        (SyncPolicy::Mine, 2.0),
        (SyncPolicy::Theirs, 3.0),
    ] {
        let (v, r) = go(one(&old), one(&a), one(&b), p);
        assert_eq!((v, r.conflicts.len()), (vec![want], 1));
    }
    // usunięcie nie kasuje cudzej zmiany
    let (v, r) = go(one(&old), &[], one(&b), SyncPolicy::Mine);
    assert_eq!((v, r.conflicts.len()), (vec![3.0], 1));
    let (v, _) = go(one(&old), one(&a), &[], SyncPolicy::Theirs);
    assert_eq!(v, [2.0]);
    // ten sam wpis dodany osobno na dwóch komputerach zostaje jeden
    let (v, r) = go(&[], &[e("p", 7.0, 1)], &[e("q", 7.0, 2)], SyncPolicy::Newer);
    assert_eq!((v, r.conflicts.len()), (vec![7.0], 0));
    // podobny, ale inny: oba zostają
    let (v, _) = go(&[], &[e("p", 7.0, 1)], &[e("q", 8.0, 2)], SyncPolicy::Newer);
    assert_eq!(v.len(), 2);
}

#[test]
fn req_07_093_unsafe_locations_are_refused() {
    let bad = |kind, l: &str| {
        let mut r = Remote {
            kind,
            location: l.into(),
            branch: None,
            auth_env: None,
        };
        r.normalize().is_err()
    };
    for l in [
        "http://serwer.example/m.json",
        "https://ala:haslo@serwer.example/m.json",
        "ftp://x/m.json",
        "",
    ] {
        assert!(bad(RemoteKind::Http, l), "{l}");
    }
    for l in [
        "ext::sh -c id",
        "--upload-pack=x",
        "http://x/r.git",
        "https://u:p@x/r.git",
        "repo",
    ] {
        assert!(bad(RemoteKind::Git, l), "{l}");
    }
    assert!(bad(RemoteKind::Folder, "folder"));
    at(RemoteKind::Git, "git@serwer.example:zespol/materialy.git");
    at(RemoteKind::Git, "ssh://git@serwer.example/materialy.git");
    at(RemoteKind::Http, "https://serwer.example/m.json");
}
