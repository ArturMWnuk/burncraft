# Źródła zewnętrzne i zależności

Wymaganie REQ-00-019: każde źródło wiedzy i każda biblioteka. Zasada clean-room (REQ-00-014): kod, ikony, teksty i zasoby innych programów do laserów nie są dekompilowane ani kopiowane. Interoperacyjność z plikami `.lbrn2/.clb/.lbart/.lbzip` powstaje wyłącznie z analizy plików użytkownika.

## Biblioteki (zależności bezpośrednie, M0)

| Biblioteka | Wersja | Licencja | Użycie |
|---|---|---|---|
| kurbo | 0.13 | MIT OR Apache-2.0 | krzywe Béziera, transformacje, bbox, długość (bc-geom) |
| clipper2-rust | 1.2 | BSL-1.0 | port Clipper2 (A. Johnson): booleany i offsety (bc-geom, ADR 0006) |
| usvg | 0.49 | Apache-2.0 OR MIT | parsowanie i normalizacja SVG (bc-io, ADR 0008) |
| roxmltree | 0.21 | MIT OR Apache-2.0 | XML: etykiety warstw SVG, .lbrn2 (bc-io) |
| dxf | 0.6 | MIT | odczyt/zapis DXF R12–2018 (bc-io) |
| libfuzzer-sys | 0.4 | (MIT OR Apache-2.0) + libFuzzer Apache-2.0 WITH LLVM-exception | fuzzing importerów (`fuzz/`, tylko CI) |
| serde, serde_json | 1 | MIT OR Apache-2.0 | serializacja |
| schemars | 1 | MIT | schematy JSON parametrów poleceń |
| jsonschema | 0.60 | MIT | walidacja `document.json` |
| zip | 9 | MIT | kontener `.bcraft` |
| tiny-skia | 0.12 | BSD-3-Clause | rasteryzacja podglądu |
| image | 0.25 | MIT OR Apache-2.0 | odczyt i zapis obrazów (bc-image, ADR 0017) |
| gif 0.14, image-webp 0.2, zune-jpeg i zune-core 0.5, half 2.7, weezl 0.1 | — | MIT OR Apache-2.0 (zune także Zlib) | dekodery używane przez `image` |
| tiff 0.11, fax 0.2, color_quant 1.1, quick-error 2.0 | — | MIT (quick-error także Apache-2.0) | dekodery używane przez `image` |
| base64 | 0.22 | MIT OR Apache-2.0 | obrazy w odpowiedziach MCP, zdjęcia w bibliotece materiałów (bc-materials) |
| rustybuzz | 0.20 | MIT | kształtowanie tekstu: kerning, ligatury, cechy OpenType (bc-text, ADR 0019); zgoda zleceniodawcy 2026-12-28 |
| ttf-parser | 0.25 | MIT OR Apache-2.0 | kontury i dane fontów TTF/OTF (bc-text) |
| fontdb | 0.24 | MIT | wykrywanie fontów systemowych (bc-text) |
| spellbook | 0.4 | MPL-2.0 | sprawdzanie pisowni ze słownikami Hunspell użytkownika (bc-text); biblioteka bez zmian, licencja plikowa |
| core_maths 0.1, libm 0.2, fontconfig-parser 0.5, memmap2 0.9, slotmap 1.1, tinyvec 1.13, unicode-bidi-mirroring 0.4, unicode-ccc 0.4, unicode-script 0.5, unicode-properties 0.1 | — | MIT albo MIT OR Apache-2.0 (slotmap: Zlib; tinyvec także Zlib; unicode-properties dodatkowo Unicode-3.0) | zależności powyższych |
| csv | 1.4 | Unlicense OR MIT | eksport i import biblioteki materiałów (bc-materials, ADR 0016), tabele danych zmiennych (bc-io, ADR 0020) |
| calamine | 0.38 | MIT | odczyt tabel XLSX (bc-io, ADR 0020); zgoda zleceniodawcy 2026-12-28 |
| chrono | 0.4 | MIT OR Apache-2.0 | data i czas w danych zmiennych (bc-doc, bc-commands) |
| encoding_rs | 0.8 | (Apache-2.0 OR MIT) AND BSD-3-Clause | kodowanie plików CSV: UTF-16, Windows-1250 (bc-io) |
| quick-xml 0.42, atoi_simd 0.18, codepage 0.1, debug_unsafe 0.1, fast-float2 0.2 | — | MIT albo MIT OR Apache-2.0 | zależności calamine |
| rxing | 0.9.4 | Apache-2.0 | tylko testy: niezależny dekoder kodów (bc-codes, ADR 0020); zgoda zleceniodawcy 2026-12-28 |
| codepage-437 0.1, unicode-segmentation 1 | — | MIT; MIT OR Apache-2.0 | zależności rxing, tylko testy |
| lopdf | 0.48 | MIT | odczyt struktury PDF (bc-io, ADR 0021); zgoda zleceniodawcy 2026-12-28 |
| aes 0.9, cbc 0.2, ecb 0.2, md-5 0.11, sha2 0.11, stringprep 0.1, nom 8, rangemap 1.10, time 0.3, weezl 0.2 i ich zależności | — | MIT albo MIT OR Apache-2.0 | zależności lopdf: szyfrowanie, składnia, daty, kompresja |
| unicode-normalization | 0.1 | (MIT OR Apache-2.0) AND Unicode-3.0 | zależność lopdf |
| pdf-writer | 0.16 | MIT OR Apache-2.0 | zapis PDF (bc-io, ADR 0021); zgoda zleceniodawcy 2026-12-28 |
| tract-onnx, tract-core, tract-hir, tract-nnef, tract-linalg, tract-data | 0.22 | MIT OR Apache-2.0 | uruchamianie modelu usuwania tła (bc-segment, ADR 0021); zgoda zleceniodawcy 2026-12-28 |
| ndarray 0.16, rustfft 6, liquid 0.26, pest 2.9, rand 0.8, tar 0.4, string-interner 0.15, scan_fmt 0.2, derive-new 0.5 i ich zależności | — | MIT albo MIT OR Apache-2.0 | zależności tract |
| prost 0.11, safetensors 0.6 | — | Apache-2.0 | zależności tract: odczyt plików modeli |
| anymap3 1.1 | — | BlueOak-1.0.0 OR MIT OR Apache-2.0 | zależność tract |
| walkdir 2.5, same-file 1, winapi-util 0.1 | — | Unlicense OR MIT | zależności tract |
| ar_archive_writer 0.5 | — | Apache-2.0 WITH LLVM-exception | tylko budowanie (zależność tract) |
| ureq 3.6, ureq-proto 0.7 | — | MIT OR Apache-2.0 | wspólna biblioteka materiałów przez HTTPS (bc-materials, ADR 0021 §5), kamery sieciowe (bc-camera, ADR 0022); zgoda zleceniodawcy 2026-12-28 |
| nokhwa 0.10, nokhwa-core 0.1, nokhwa-bindings-{windows,linux,macos} | — | Apache-2.0 | kamery USB (bc-camera, ADR 0022); zgoda zleceniodawcy 2026-12-29 |
| windows, windows-core i pozostałe windows-* | 0.62 | MIT OR Apache-2.0 | regulacje kamer przez Media Foundation (bc-camera); zależność nokhwa |
| v4l 0.14, v4l2-sys-mit 0.3 | — | MIT | kamery w Linuksie (zależności nokhwa) |
| cocoa-foundation, core-foundation, core-graphics, core-media-sys, core-video-sys, metal 0.18, objc, objc_exception, block, malloc_buf, foreign-types | — | MIT albo MIT OR Apache-2.0 | kamery w macOS (zależności nokhwa) |
| flume 0.11, spin 0.9, nanorand 0.7, paste 1 | — | MIT albo MIT OR Apache-2.0 (nanorand: Zlib) | zależności nokhwa |
| bindgen 0.65, clang-sys 1.9, libloading 0.8, cexpr, nom 7, which 4, prettyplease, rustix 0.38, linux-raw-sys 0.4, lazycell, peeking_take_while, rustc-hash 1, shlex, glob, home, minimal-lexical | — | BSD-3-Clause (bindgen), Apache-2.0 (clang-sys), ISC (libloading); pozostałe MIT, Apache-2.0 albo oba (rustix i linux-raw-sys także z LLVM-exception) | tylko budowanie w Linuksie: opis V4L2 z nagłówków systemu; wymaga libclang |
| native-tls 0.2, schannel 0.1, security-framework 3, openssl-sys 0.9 | — | MIT albo MIT OR Apache-2.0 | TLS systemu operacyjnego (zależności ureq) |
| openssl | 0.10 | Apache-2.0 | TLS w Linuksie; używa OpenSSL z systemu |
| webpki-root-certs | 1.0 | CDLA-Permissive-2.0 | zależność ureq; program ufa certyfikatom systemu |
| brotli-decompressor 5, alloc-stdlib 0.2, alloc-no-stdlib 2 | — | BSD-3-Clause (dekoder także MIT) | rozpakowanie danych (zależność przechodnia) |
| clap | 4 | MIT OR Apache-2.0 | CLI |
| tracing, tracing-subscriber | 0.1 / 0.3 | MIT | logi |
| thiserror | 2 | MIT OR Apache-2.0 | typy błędów |
| PyYAML (narzędzie req-check) | 6 | MIT | odczyt rejestru wymagań |
| tokio | 1 | MIT | środowisko asynchroniczne hosta GUI (bc-host, ADR 0007) i MCP Streamable HTTP (bc-mcp, ADR 0012) |
| axum | 0.8 | MIT | HTTP + WebSocket kanału sterowania (bc-host), MCP Streamable HTTP z SSE (bc-mcp, ADR 0012) |
| tungstenite | 0.30 | MIT OR Apache-2.0 | klient WebSocket `mcp --connect` (bc-cli), testy hosta, transport WebSocket FluidNC/ESP3D (bc-drivers, ADR 0010) |
| serialport | 4.10 | MPL-2.0 | transport serial / USB-CDC i lista portów z VID/PID (bc-drivers, ADR 0010); biblioteka bez zmian, licencja plikowa MPL zgodna z GPL aplikacji |
| grbl-sim, GRBL | — | GPL-3.0 | tylko CI na Linuksie: budowane ze źródeł w trakcie testu porównawczego z emulatorem (REQ-19-007); nie trafiają do repozytorium ani produktu |
| getrandom | 0.4 | MIT OR Apache-2.0 | losowy token sesji kanału (bc-host), identyfikator sesji MCP HTTP (bc-mcp), identyfikatory wpisów biblioteki materiałów (bc-materials) |
| futures-core | 0.3 | MIT OR Apache-2.0 | trait `Stream` strumienia SSE (bc-mcp, ADR 0012); zależność axum, bez nowego pobrania |
| nusb | 0.2.9 | MIT OR Apache-2.0 | transport USB bulk, lista urządzeń USB, sterownik urządzenia na Windows (bc-drivers, ADR 0013); czysty Rust, bez libusb; zgoda zleceniodawcy 2026-11-07 |

### Frontend `web/` (tylko narzędzia budowania i testów — nic z nich nie trafia do kodu aplikacji poza wynikiem kompilacji TypeScript)

| Pakiet npm | Wersja | Licencja | Użycie |
|---|---|---|---|
| typescript | 5.6 | Apache-2.0 | kompilator TS |
| vite | 6.4 | MIT | budowanie frontendu |
| @playwright/test | 1.64 | Apache-2.0 | testy E2E GUI (REQ-19-013) |

Pełna lista zależności przechodnich: `cargo tree --workspace`. Przed wydaniem 1.0 trzeba wygenerować raport licencji (np. `cargo about`).

## Źródła wiedzy o protokołach (REQ-00-018, ADR 0013)

Otwarte projekty służą wyłącznie jako źródło wiedzy o zachowaniu protokołu; ich kod nie jest kopiowany. Każdy fakt ma w kodzie odnośnik do źródła, a niepotwierdzony na sprzęcie — `// UNVERIFIED:`. Licencję źródła sprawdza się przy jego pierwszym użyciu.

| Źródło | Licencja | Wiedza | Miejsce w kodzie |
|---|---|---|---|
| specyfikacja BurnCraft §13.3 | — | VID/PID CH341 K40 (`1a86:5512`) i galvo BJJCZ (`9588:9899`); porty UDP Ruidy 50200/40200 | `bc-drivers/src/usb.rs` (`USB_FAMILIES`), ADR 0013 |
| MeerK40t (github.com/meerk40t/meerk40t) | MIT | punkty końcowe bulk CH341 (0x02 OUT, 0x82 IN) — `UNVERIFIED` do testu K40 (M3.4) | `USB_FAMILIES` |
| opis protokołu Balor (galvo BJJCZ) | nieużywany (DEV-010) | punkty końcowe galvo (0x02 OUT, 0x88 IN) — `UNVERIFIED`, bez sterownika | `USB_FAMILIES` |
| MeerK40t — moduł `lihuiyu` (README; opis zachowania `laserspeed.py`, `parser.py`, `controller.py`, `driver.py`) | MIT | protokół EGV: pakiet 0x00 + 30 B + CRC-8 1-Wire, dopełnienie `F`, znaki `-` i `\|` w buforze; stany 206/238/207/236/204/239; litery kierunków `B T R L M D U`, kodowanie odległości; kody prędkości `CV`/`V` ze stałymi B, M dla grup płyt, poziomy przyspieszenia, człon przekątnej, sufiks `C`, krok rastra `G`; sekwencje `I`, `@NSE`, `N`, `S1E`, `FNSE-`, `S1P`, `IPP`, `IS2P`, `PN`; potwierdzenie ID `A` + MD5; moc M3 `AT1`; stół 310 × 210 mm, 1000 dpi — szczegóły zachowania płyty `UNVERIFIED` do testu K40 (M3.4) | `bc-drivers/src/lihuiyu/` (ADR 0014) |
| MeerK40t — moduł `moshi` (README; opis `builder.py`, `controller.py`) | MIT | stany 205/207/237/239; reguła permutacji bitów kodów poleceń i numery poleceń; budowa programu (prędkość, przesunięcie, ruchy int16 LE, 7 × zakończenie); wysyłka: READY, prolog adresem, dane po 32 B, epilog adresem; stół 330 × 210 mm | `bc-drivers/src/moshi/` |
| MeerK40t — moduł `ch341` (opis `libusb.py`, `windriver.py`) | MIT | polecenia CH341 0xA6 (dane), 0xA7 (adres), 0xA0 (stan), żądania sterujące 0xB1 (EPP 1.9), 0x52 (stan), 0x5F (wersja); stan 6 B z kodem w bajcie 1 — `UNVERIFIED` | `bc-drivers/src/ch341.rs` |
| nagłówek CH341DLL.H producenta (WCH, pakiet CH341PAR) | dokumentacja producenta | nazwy i prototypy funkcji CH341DLL (`CH341OpenDevice`, `CH341InitParallel`, `CH341EppWriteData`, `CH341EppWriteAddr`, `CH341GetStatus`, `CH341CloseDevice`); biblioteka ładowana w czasie działania, nie jest dołączana — `UNVERIFIED` do testu K40 | `ch341::Ch341Dll` |
| RFC 1321 (MD5), katalog CRC (CRC-8/MAXIM-DOW, wartość kontrolna 0xA1) | dokumenty publiczne | algorytmy MD5 i CRC-8 (własna implementacja) | `bc-drivers/src/md5.rs`, `lihuiyu::egv::crc8` |
| K40 Whisperer | GPL-3.0 | nieużywany w M3.3 — wszystkie fakty EGV pochodzą z MeerK40t | — |
| Zadig (zadig.akeo.ie) | GPL-3.0 | narzędzie zewnętrzne, do którego odsyła przewodnik sterownika na Windows; nie jest dołączane ani wywoływane | `usb::driver_guide`, tłumaczenia `usb-guide-*` |

## Źródła wiedzy o formatach PCB (ADR 0015)

| Źródło | Licencja | Wiedza | Miejsce w kodzie |
|---|---|---|---|
| Ucamco, „The Gerber Layer Format Specification” | dokument publiczny | format Gerber RS-274X i X2 (własna implementacja) | `bc-io/src/gerber.rs` |
| publiczne opisy Excellon Format 2 i XNC | dokumenty publiczne | format plików wierceń (własna implementacja) | `bc-io/src/excellon.rs` |
| `crates/bc-io/tests/fixtures/pcb/*` | własne | pliki wzorcowe testów | testy REQ-02-082/083, REQ-11-039…042 |

## Dane fontów (REQ-05-003, ADR 0016)

| Dane | Pochodzenie i warunki | Miejsce |
|---|---|---|
| fonty jednokreskowe Hershey (Sans, Serif, Script, Gothic) | A. V. Hershey, U.S. National Bureau of Standards; format danych: James Hurt, Cognition, Inc. Wolno używać w dowolnym celu, także komercyjnym, pod warunkiem dołączenia tych podziękowań i niekonwertowania do formatu NTIS. Pełna nota jest w nagłówku każdego pliku. Polskie litery złożono w programie z liter bazowych i własnych znaków diakrytycznych | `crates/bc-text/data/hershey-*.txt` |

## Tablice kodów (ADR 0020)

Kodery w `bc-codes` są własne. Z zewnątrz pochodzą tylko tablice liczb, wyciągnięte skryptem `tools/codes/gen_tables.py`.

| Dane | Pochodzenie | Licencja | Miejsce |
|---|---|---|---|
| wzory słów kodowych PDF417, siatka modułów MaxiCode | rxing 0.9.4 (port ZXing) | Apache-2.0 | `crates/bc-codes/data/pdf417.txt`, `maxicode.txt` |
| znaczniki AprilTag (16h5, 25h9, 36h10, 36h11) i ArUco (4x4…7x7, original) | OpenCV, moduł objdetect | Apache-2.0 | `crates/bc-codes/data/markers.txt` |

Słownik ArUco MIP 36h12 jest pominięty: pochodzi z biblioteki na licencji GPL.

## Model usuwania tła (ADR 0021)

| Dane | Pochodzenie | Licencja | Miejsce |
|---|---|---|---|
| sieć U²-Net „p” (`u2netp.onnx`, 4,4 MB) | wagi: Xuebin Qin i in., projekt U-2-Net; zapis ONNX: projekt rembg | Apache-2.0; MIT | `crates/bc-segment/data/` razem z tekstami obu licencji |

## PDF (ADR 0021)

| Źródło | Licencja | Wiedza | Miejsce w kodzie |
|---|---|---|---|
| ISO 32000 / Adobe PDF Reference 1.7 | dokument publiczny | składnia strony, kolory, fonty, obrazy (własna interpretacja) | `bc-io/src/pdf/` |

## Kamery (ADR 0022)

| Źródło | Licencja | Wiedza | Miejsce w kodzie |
|---|---|---|---|
| Z. Zhang, „A Flexible New Technique for Camera Calibration” (2000); J. Kannala, S. Brandt, model obiektywu rybie oko (2006) | publikacje | kalibracja obiektywu (własna implementacja) | `bc-camera/src/lens.rs` |
| ffmpeg (ffmpeg.org) | LGPL-2.1 albo GPL, osobny program | odbiór RTSP; instaluje go użytkownik, BurnCraft go nie dołącza | `bc-camera/src/stream.rs` |

## Formaty fontów i słowników (ADR 0019)

| Źródło | Licencja | Wiedza | Miejsce w kodzie |
|---|---|---|---|
| publiczny opis plików kształtów SHX (kody 0–14, odmiany shapes i unifont) | dokument publiczny | odczyt fontów SHX (własna implementacja) | `bc-text/src/shx.rs` |
| W3C, SVG 1.1, rozdział Fonts | dokument publiczny | odczyt SVG-fonts (własna implementacja) | `bc-text/src/svg_font.rs` |
| `crates/bc-text/tests/fonts/*` | własne | fonty testowe ze skryptu w `tools/fixtures` | testy M4.4 |

## Pliki użytkownika (interoperacyjność, clean-room)

| Plik | Pochodzenie | Użycie |
|---|---|---|
| pliki `.lbrn`/`.lbrn2` dostarczone przez użytkownika (2026-10-28 i 2026-10-29) | prywatne, poza repozytorium | analiza formatu: CutSetting, Shape (Rect, Ellipse, Polygon, Path z VertList/PrimList i V/P, Text z BackupPath, Group), XForm; FormatVersion 0 i 1 |
| `crates/bc-io/tests/fixtures/{plik_przykladowy,elipsa,hex,krzywe,text,grupa}.lbrn*`, `fuzz/corpus/lbrn2_import/seed-rects.lbrn2` | własne, generowane przez `tools/fixtures/gen_lbrn_samples.py` (2026-11-07) | tylko elementy czytane przez importer; wymiary i położenia kształtów z prób użytkownika, kontury napisu własnym krojem blokowym; testy REQ-02-091/092 |

## Źródła wiedzy o protokołach (do wykorzystania od M2/M3)

| Źródło | Licencja | Zakres | Sposób użycia |
|---|---|---|---|
| MeerK40t | MIT | Lihuiyu (EGV), Moshi, Ruida, Balor/BJJCZ, GRBL | wiedza + ew. przeniesienie fragmentów z zachowaniem noty MIT |
| K40 Whisperer | GPL-3.0 | Lihuiyu M2 Nano | **tylko** jako źródło wiedzy; bez kopiowania do rdzenia MIT/Apache (ADR 0001) |
| Balor (BJJCZ LMC) | GPL-3.0 | protokół list galvo | tylko jako źródło wiedzy |
| Opracowania protokołu Ruida (wiki EduTech, `ruida-laser`, `thunderlaser`) | wg projektu | swizzling, UDP, polecenia | wiedza |
| Dokumentacja GRBL / grblHAL / FluidNC / Smoothieware / Marlin / RepRapFirmware | GPL/MIT (dokumentacja) | G-code, `$$`, realtime | wiedza |
| Specyfikacja Model Context Protocol | MIT | protokół MCP | implementacja serwera |

Niepewne szczegóły protokołów oznacza się w kodzie `// UNVERIFIED:` z odnośnikiem do źródła (REQ-20-004).
