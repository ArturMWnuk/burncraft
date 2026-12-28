# Plan etapu M4 — materiały i testy, obrazy, tekst, kody

Wymaganie procesowe REQ-20-001. W `requirements.yaml` jest 170 pozycji `ms: M4`: 169 MUST i 1 SHOULD (HEIC). Wszystkie mają status `todo`. Trzy przyszły z wcześniejszych etapów: REQ-01-024 (DEV-003), REQ-02-072 (DEV-004), REQ-02-095 (DEV-006).

| Weryfikacja | Liczba |
|---|---|
| testem automatycznym | 166 |
| procedurą ręczną (okna: Biblioteka materiałów, Biblioteka grafik, Menedżer fontów) | 3 |
| na emulatorze | 1 |
| na sprzęcie | 0 |

Żadne wymaganie M4 nie jest w rejestrze przypisane do weryfikacji na sprzęcie. Testy nie ocenią jednak jakości wypalenia: ditheru, krzywych mocy ani płytek testowych. To sprawdza użytkownik próbą na materiale.

**Start przed zamknięciem M3 (DEV-009).** M3 czeka już tylko na test sprzętowy K40 (REQ-13-030, 040, 049, REQ-19-016). M4 od niego nie zależy. M3 zostaje otwarty i zamyka się osobno, po teście.

## Przyrosty

Etap powstaje w sześciu przyrostach. W każdym najpierw idzie commit „testy (red)”, potem „implementacja (green)”; oba są pushowane razem (REQ-20-002). Większy przyrost może mieć kilka takich par w jednym pushu.

Każda ze 170 pozycji jest w dokładnie jednym przyroście (sprawdzone skryptem na tabeli poniżej).

| Przyrost | Zakres | Wymagania | Weryfikacja |
|---|---|---|---|
| **M4.1 Biblioteka materiałów i testy materiałowe** | `bc-materials`: materiał → grubość → operacja, urządzenie i typ źródła, notatki, zdjęcia, ogniskowa; łączenie, CSV i JSON; okno Biblioteka materiałów i wybór materiału w ustawieniach warstwy. Generator testu: moc × prędkość albo dowolne dwa parametry, etykiety, rozmiar do 400 mm, wysyłka do lasera. Testy ogniskowej, interwału, scan offset i kerfu z kreatorem obliczeń. Font jednokreskowy Hershey, bo potrzebują go etykiety. Narzędzia, zasób i prompt MCP | REQ-07-083…091, 094…097, 099…103; REQ-03-043; REQ-05-003; REQ-15-048, 049, 050, 085, 090 (25) | testy geometrii i parametrów siatki, zapis i odczyt biblioteki; wysyłka na emulator GRBL; procedura ręczna okna ze zrzutami |
| **M4.2 Obraz: od importu do lasera** | Obiekt obrazu w dokumencie z oryginałem osadzonym w `.bcraft`; import PNG, JPG, BMP, GIF, TIFF 8/16 bit, WebP i obrazów z SVG; tryb warstwy Image w planerze; Threshold, Ordered, dithery z rozpraszaniem błędu, Newsprint, Grayscale; jasność, kontrast, gamma, negatyw, lustro, DPI, pass-through, przycinanie; podgląd ditheru 1:1; eksport przetworzonej bitmapy; wyświetlanie dużych obrazów. `place_image` i `engrave_photo` w MCP | REQ-02-017, 048, 067, 096…102, 104; REQ-06-001…009, 012, 017…019, 025…029, 041, 042; REQ-07-007; REQ-01-024; REQ-16-002; REQ-15-035, 088 (36) | obrazy wzorcowe dla każdego trybu; G-code i EGV z obrazu na emulatorach GRBL i K40; pomiary wydajności 50 MPix i 20 000 × 20 000 px |
| **M4.3 Obrazy zaawansowane i trasowanie** | Halftone, Sketch, cieniowanie CO2; ostrzenie, wyrównanie histogramu, krzywa mocy, krzywa tonalna, progi bieli i czerni; maska wektorowa, kalibracja po dwóch punktach; trasowanie konturu i linii centralnej, także wsadowo; zaznaczenie → bitmapa; przybliżona symulacja wypalenia w podglądzie i w `render_preview`; HEIC przez kodek systemowy | REQ-06-010, 011, 016, 020…024, 030, 032…040; REQ-09-007; REQ-15-024, 036; REQ-02-103 (22) | obrazy wzorcowe; trasowanie znanych kształtów z tolerancją odległości; symulacja porównana z wyliczoną dawką energii |
| **M4.4 Tekst i fonty** | `bc-text`: fonty systemowe i z folderu użytkownika, SHX, SVG-fonts, stick fonts; kształtowanie, kerning, ligatury, alternatywne glify; edytowalny tekst w dokumencie: wielowierszowy, rich text, w ramce, na ścieżce, pionowy, wypaczany; edycja na obszarze roboczym i w oknie; spawanie liter, rozbijanie na wiersze; Menedżer fontów; pisownia; osadzanie fontów; tekst z DXF; własna próbka w teście materiału. `add_text` w MCP | REQ-05-001, 002, 004…025; REQ-02-012, 013, 014, 049, 072; REQ-03-050; REQ-04-009, 049, 079; REQ-15-033; REQ-07-098 (35) | geometria glifów i układ na fontach testowych z wolną licencją; E2E edycji na kanwie, z polskimi znakami; procedura ręczna Menedżera fontów |
| **M4.5 Kody i tekst zmienny** | Kody 1D i 2D, AprilTag, ArUco; moduł, cicha strefa, inwersja, kompensacja wypalenia. Numeracja seryjna, data i czas, pola CSV i XLSX, wiele plików danych, łączenie rekordów, podgląd rekordu, przyrost po zadaniu, zmienne obrazy i zmienne w kodach. `add_barcode` i `batch_serial_numbers` w MCP | REQ-05-026…058; REQ-02-015, 016; REQ-04-010; REQ-15-034, 091 (38) | każdy kod odczytany niezależnym dekoderem z wyrenderowanego obrazu, także po inwersji i kompensacji; przyrost numeru po zadaniu na emulatorze |
| **M4.6 PDF, głębia, biblioteki i formaty zewnętrzne** | Import PDF i AI, eksport PDF; 3D Slice, mapy głębi 8 i 16 bit; usuwanie tła modelem lokalnym; okno Biblioteka grafik; biblioteka wspólna (folder sieciowy, HTTP, Git); import `.clb`, `.lbart`, `.lbzip` | REQ-02-022, 076, 077, 078, 093, 094, 095; REQ-03-044; REQ-06-013, 014, 015, 031; REQ-07-092, 093 (14) | pliki wzorcowe PDF, eksport i ponowny import; importery w fuzzingu; pliki przykładowe użytkownika dla formatów zewnętrznych |

### Dlaczego ta kolejność

- **Materiały pierwsze**, bo nie zależą od obrazów ani pełnego silnika tekstu, a przydadzą się przy najbliższych próbach na laserze: teście K40 i doborze ustawień do farby na PCB.
- **Obrazy przed tekstem**, bo K40 M2 Nano nie reguluje mocy z programu i odcienie uzyskuje ditherem.
- **Tekst przed kodami**, bo tekst zmienny i podpisy pod kodami potrzebują silnika tekstu.
- **M4.6 na końcu**, bo ma najwięcej niewiadomych i zależy od plików przykładowych.

Kolejność M4.2–M4.3 i M4.4–M4.5 można zamienić. Wyjątkiem jest REQ-07-098 (tekst i obraz jako próbka): wymaga M4.2 i silnika tekstu.

## Punkt wyjścia w kodzie

- `bc-text`, `bc-image` i `bc-materials` to puste szkielety.
- `bc_plan::raster` ma już `Bitmap` i `bitmap_op` (moc dla każdego piksela). Planer pomija jednak warstwy `Image` z ostrzeżeniem, a dokument nie ma obiektu obrazu ani tekstu (`bc_doc::Kind`).
- `LayerParams` ma parametry testów: moc, prędkość, przejścia, interwał, częstotliwość PWM, tabelę scan offset, Z i kerf. Nie ma szerokości impulsu (Q-pulse).
- Importery SVG i DXF pomijają tekst z ostrzeżeniem.
- `.bcraft` przechowuje już obrazy notatek; ten sam sposób posłuży do osadzania obrazów i fontów.

## Zasady wspólne

- Każda operacja GUI to polecenie rejestru z `data-command` (REQ-01-029). Teksty są po polsku i angielsku, a każda kontrolka ma podpowiedź.
- Schemat dokumentu rośnie z migracją: obraz w M4.2, tekst w M4.4, dane zmienne w M4.5. Starsze pliki otwierają się bez zmian.
- Program nie podaje gotowych ustawień mocy i prędkości jako sprawdzonych. Biblioteka startuje pusta, a wpisy tworzy użytkownik, np. z wybranego pola płytki testowej.
- `create_material_test` w MCP tylko przygotowuje projekt. Uruchomienie lasera podlega zasadom z ADR 0005 i ADR 0012.
- Nowe importery (obrazy, fonty, PDF, `.clb`, `.lbart`, `.lbzip`) mają limity rozmiaru i trafiają do fuzzingu.

## ADR-y etapu

- **ADR 0016** (M4.1) — biblioteka materiałów: format pliku, identyfikatory wpisów, łączenie i konflikty, generator testów. Biblioteka wspólna dopisana w M4.6.
- **ADR 0017** (M4.2) — obrazy: obiekt, osadzanie oryginału, kolejność przetwarzania, dithery, kafelki, droga do planera.
- **ADR 0018** (M4.3) — trasowanie i model symulacji wypalenia wraz z jego ograniczeniami.
- **ADR 0019** (M4.4) — tekst: kształtowanie, model rich text, brakujące fonty, osadzanie i licencje fontów.
- **ADR 0020** (M4.5) — kody i dane zmienne.
- **ADR 0021** (M4.6) — PDF, model usuwania tła, formaty zewnętrzne.

## Nowe zależności

Kandydaci sprawdzeni 2026-12-28 w crates.io (licencja i minimalna wersja Rusta; projekt ma 1.88). Wybór zapisuje ADR przyrostu. Pobranie wymaga zgody zleceniodawcy.

| Przyrost | Biblioteka | Licencja | Uwagi |
|---|---|---|---|
| M4.1, M4.5 | `csv` 1.4 | Unlicense/MIT | eksport i import CSV |
| M4.2 | `image` 0.25 | MIT OR Apache-2.0 | już pośrednio w `Cargo.lock`; dojdą dekodery formatów |
| M4.4 | `rustybuzz` 0.20, `ttf-parser` 0.25, `fontdb` 0.24 | MIT; MIT OR Apache-2.0; MIT | wskazane w specyfikacji §1.2 |
| M4.4 | `spellbook` 0.4 | MPL-2.0 | pisownia ze słownikami Hunspell; licencja plikowa jak przy `serialport` |
| M4.5 | `rxing` 0.9 | Apache-2.0 | tylko testy: niezależny dekoder; które kody odczytuje, potwierdzi M4.5 |
| M4.5 | `calamine` | MIT | XLSX; wersja 0.41 wymaga Rusta 1.89, więc potrzebna starsza |
| M4.6 | `lopdf` 0.48, `pdf-writer` 0.16 | MIT; MIT OR Apache-2.0 | odczyt i zapis PDF; interpretacja stron własna; `hayro` odpada (wymaga Rusta 1.92) |
| M4.6 | `tract-onnx` 0.22 | MIT OR Apache-2.0 | uruchamianie modelu segmentacji offline |
| M4.6 | `ureq` 3 | MIT OR Apache-2.0 | wspólna biblioteka materiałów przez HTTPS; TLS z systemu |

Bez nowych bibliotek: dithery, filtry obrazu, trasowanie, generatory kodów i parser SHX (kod własny z publicznych opisów). Programy na licencji GPL, np. Potrace, nie są źródłem kodu, bo rdzeń ma licencję MIT/Apache-2.0. Dane fontów Hershey i słowniki AprilTag/ArUco wejdą dopiero po sprawdzeniu licencji i wpisaniu do `THIRD_PARTY.md`.

## Decyzje zleceniodawcy

- **Start M4 przed zamknięciem M3** — 2026-12-28, „Przygotuj plan M4” (DEV-009).

Do podjęcia przed danym przyrostem, żadna nie blokuje M4.1 poza zgodą na `csv`:

1. **M4.1** — pobranie `csv`. Zgoda: 2026-12-28, „Zacznij M4.1”.
2. **M4.4** — słowniki pisowni. Decyzja 2026-12-28: „Od użytkownika” — program nie dołącza słowników. Zgoda na pobranie bibliotek z tabeli wyżej: 2026-12-28.
3. **M4.6** — model usuwania tła. Decyzja 2026-12-28: „Mały w programie” — U²-Net „p” (4,4 MB, Apache-2.0) jest częścią programu, a większy plik użytkownik wskazuje sam. Zgoda na `lopdf`, `pdf-writer`, `tract-onnx` i `ureq`: 2026-12-28; Git obsługuje program zainstalowany przez użytkownika.
4. **M4.6** — pliki przykładowe `.clb`, `.lbart` i `.lbzip`. Decyzja 2026-12-28: „Dostarczę później”. REQ-02-093, 094, 095 i REQ-07-092 zostają otwarte, a etap M4 zamknie się dopiero z nimi.

## Ryzyka

- **Jakość na materiale.** Dither, krzywe i symulacja wypalenia są przybliżeniem. Podgląd ma to wyraźnie mówić.
- **Wydajność.** Podgląd ditheru 20 000 × 20 000 px w mniej niż 3 s i płynne 60 fps przy 50 MPix wymagają kafelków od początku M4.2, nie na końcu. Rozpraszanie błędu zależy od sąsiednich pikseli, więc podgląd kafelkowy musi dawać ten sam wynik co zadanie; rozwiązanie opisze ADR 0017.
- **Rozmiar projektów.** Oryginały obrazów w `.bcraft` i w historii cofania muszą być współdzielone, nie kopiowane.
- **Funkcje dla galvo.** Q-pulse w generatorze testów (REQ-07-095) i mapa głębi 16 bit (REQ-06-015) dostaną model i podgląd w M4. Wysyłka do lasera galvo powstanie ze sterownikiem w M5.
- **Import PDF i AI.** Pliki z tych programów są bardzo różne. Zakres obsługi opisze ADR 0021, a pominięte elementy dadzą ostrzeżenie.
- **Kody 2D.** MaxiCode i Aztec są najbardziej złożone. Kod, którego dekoder testowy nie obsłuży, potrzebuje innego niezależnego źródła wzorców.

## Koniec etapu

Przegląd według §21.3 w `docs/reviews/M4-review.md`, pełna macierz CI z fuzzingiem uruchomiona raz na kodzie końcowym, `req-check` bez błędów.

## Stan przyrostów

- **M4.1** — gotowy 2026-12-28: 25 wymagań zweryfikowanych (24 testami, w tym REQ-07-099 na emulatorze GRBL; okno Biblioteka materiałów procedurą `docs/procedures/M4-gui-checks.md`). Zgoda na `csv` z „Zacznij M4.1”. Schemat dokumentu 6: własne ustawienia cięcia obiektu. Jakości wypalenia płytek na materiale nikt jeszcze nie sprawdził.
- **M4.2** — gotowy 2026-12-28: 36 wymagań zweryfikowanych testami. Zdjęcie przechodzi drogę od pliku do G-code i EGV na emulatorach GRBL i K40, a DEV-003 (płynność przy 50 MPix) jest domknięte. Podgląd ditheru 20 000 × 20 000 px na Ryzen 5 7530U: od 0,8 do 1,4 s zależnie od trybu. Zgoda na dekodery GIF, TIFF i WebP: 2026-12-28. Schemat dokumentu 7. Jakości wypalenia zdjęć na materiale nikt jeszcze nie sprawdził.
- **M4.3** — gotowy 2026-12-28: 22 wymagania zweryfikowane testami. Tryby Halftone, Sketch i Pulse, krzywe, ostrzenie, trasowanie, bitmapa z zaznaczenia, symulacja wypalenia i HEIC (kodekiem systemu, bez nowej zależności). Schemat dokumentu 8. Na Ryzen 5 7530U trasowanie obrazu 12 MPix trwa od 0,6 do 1,2 s, a symulacja zdjęcia 200 × 150 mm około 2 s. Podgląd z ostrzeniem albo szkicem liczy się około 0,2 s na 2 MPix siatki lasera. Symulacja jest przybliżeniem: jej domyślnych wartości nikt nie zmierzył na materiale.
- **M4.4** — gotowy 2026-12-28: 35 wymagań zweryfikowanych (34 testami, Menedżer fontów procedurą `docs/procedures/M4-gui-checks.md`). Edytowalny tekst na kanwie i w oknie, fonty systemowe, z folderów, SHX, SVG i jednokreskowe, tekst na ścieżce i wypaczany, pisownia, osadzanie, tekst z DXF (DEV-004 domknięte) i własna próbka w teście materiału. Schemat dokumentu 9. Ograniczenia: pliki SHX typu bigfont (pisma wschodnioazjatyckie) dają błąd, a formatowanie wewnątrz MTEXT jest upraszczane.
- **M4.5** — gotowy 2026-12-28: 38 wymagań zweryfikowanych testami. 18 rodzajów kodów odczytanych niezależnym dekoderem z wyrenderowanych konturów, także po inwersji i kompensacji; 7996 znaczników AprilTag i ArUco odczytanych detektorem OpenCV (skrypt `tools/codes/check_markers.py`, poza CI). Numeracja, daty, tabele CSV i XLSX, scalanie na arkuszu, zmienne obrazy i przyrost po zadaniu sprawdzony na emulatorze GRBL. Schemat dokumentu 10. Zgoda na `calamine`, `rxing` i tablice OpenCV: 2026-12-28. Ograniczenia: MaxiCode tylko w trybach 4 i 5, bez słownika ArUco MIP 36h12 (GPL). Kodu wypalonego na materiale nikt jeszcze nie odczytał.
- **M4.6** — część bez plików przykładowych gotowa 2026-12-28: 10 wymagań zweryfikowanych (9 testami, okno Biblioteka grafik procedurą `docs/procedures/M4-gui-checks.md`). Import PDF porównano z plikami z programów Cairo, Inkscape, Ghostscript i matplotlib. Wspólna biblioteka sprawdzona na dwóch „komputerach” przez folder, HTTP i Git. Schemat dokumentu 11. **Otwarte:** REQ-02-093, 094, 095 i REQ-07-092 (import `.clb`, `.lbart`, `.lbzip`) czekają na pliki użytkownika. Reliefu na materiale nikt jeszcze nie wypalił.
