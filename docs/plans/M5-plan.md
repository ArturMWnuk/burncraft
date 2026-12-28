# Plan etapu M5 — galvo, rotary, kamery, print & cut

Wymaganie procesowe REQ-20-001. W `requirements.yaml` jest 108 pozycji `ms: M5`: 107 MUST i 1 SHOULD (import STL i OBJ). Wszystkie mają status `todo`.

| Weryfikacja | Liczba |
|---|---|
| na emulatorze | 69 |
| procedurą ręczną (głównie kamery) | 23 |
| testem automatycznym | 14 |
| na sprzęcie (galvo LMCV4) | 2 |

**Wcześniejsze etapy.** M3 czeka na test K40, a M4 na pliki `.clb`, `.lbart` i `.lbzip`. M5 nie zależy od żadnego z nich. Start M5 przed ich zamknięciem wymaga zgody zleceniodawcy i wpisu w `DEVIATIONS.md` (tak jak DEV-009 dla M4).

## Przyrosty

Etap powstaje w sześciu przyrostach. W każdym najpierw idzie commit „testy (red)”, potem „implementacja (green)”; oba są pushowane razem (REQ-20-002).

Każda ze 108 pozycji jest w dokładnie jednym przyroście (sprawdzone skryptem na tabeli poniżej).

| Przyrost | Zakres | Wymagania | Weryfikacja |
|---|---|---|---|
| **M5.1 Sterownik galvo BJJCZ** | Protokół list poleceń przez USB, sterownik i emulator płyty; źródła Fiber, CO2, UV i MOPA; częstotliwość, impuls, moc, prędkość, liczba pętli, opóźnienia, TC, kompensacja końca, przyspieszenie, prędkość skoku; wejścia (pedał, czujniki); czerwona ramka ciągła; środek pola jako punkt zerowy | REQ-19-010; REQ-13-161…169, 171; REQ-07-053…057, 071…079; REQ-10-005, 009, 011 (28) | listy poleceń zdekodowane przez emulator i porównane z planem zadania; odłączenie USB, Stop i pełny bufor na emulatorze |
| **M5.2 Kreskowanie, korekcja pola i głębia** | Do 8 hatchy na warstwę z kątem, przyrostem kąta, trybami i konturem; wobble; tryb Split; skok Z i automatyczny krok Z; głębokie grawerowanie z mapy głębi; korekcja pola 9, 25 i 49 punktów, test korekcji, pliki `.cor`; mapa głębi z STL i OBJ | REQ-07-058…070, 080, 081, 082, 104; REQ-11-022, 023; REQ-13-172, 173; REQ-02-105 (22) | testy geometrii kreskowania; korekcja sprawdzona na polu ze znanym zniekształceniem; emulator ze skokami Z |
| **M5.3 Rotary i tryby specjalne** | Wałki i uchwyt na osi Y albo A, zapisane konfiguracje, sekcje, jog osi obrotowej; galvo: plastry, środek ustawiany na kanwie, znakowanie powtarzane i dzielone, walec bez rotary; stożki, podajnik, środek przedmiotu, dwa lasery, mapa wysokości powierzchni | REQ-11-001…011, 016…021, 024, 031; REQ-13-091, 170; REQ-03-036 (22) | G-code na emulatorze GRBL z osią Y i A; plastry na emulatorze galvo; geometria walca i stożka; procedura ręczna okna Przesuń |
| **M5.4 Kamery: obraz, kalibracja, nakładka** | Kamery USB, MJPEG, HTTP i RTSP; kamery wbudowane w maszyny; kilka kamer i zszywanie; kalibracja obiektywu z wynikiem jakości; wyrównanie do lasera ręczne i przez znaczniki; ekspozycja, presety, tło; okno Kamera i nakładka na kanwie; `camera_capture` i `camera_update_overlay` w MCP | REQ-12-001…009, 011…016, 018…023; REQ-03-005, 045; REQ-15-075, 076 (25) | kalibracja i wyrównanie na obrazach wygenerowanych ze znanym zniekształceniem; serwery testowe MJPEG, HTTP i RTSP; kamera USB procedurą ręczną ze zrzutami |
| **M5.5 Print & cut i rozpoznawanie materiału** | Rejestracja 2, 3 i 4 znacznikami, czerwonym punktem albo kamerą; rozpoznawanie znaczników; składanie obrazu stołu kamerą na głowicy; położenie i obrót materiału z dopasowaniem projektu; wykrywanie resztek; `detect_material_outline` w MCP | REQ-11-012…015; REQ-12-017, 024…026; REQ-15-077 (9) | transformacje porównane z zadanym obrotem, skalą i skosem; obrazy testowe ze znanym położeniem arkusza; procedura ręczna |
| **M5.6 Test sprzętowy galvo** | Checklista i test na płycie LMCV4: połączenie, czerwona ramka, znakowanie, Stop, kreskowanie, korekcja pola, oś Z i rotary | REQ-13-160; REQ-19-019 (2) | sprzęt użytkownika albo zewnętrznego testera |

### Kolejność

**M5.4 → M5.5 → M5.3 → M5.1 → M5.2 → M5.6.** Numery przyrostów zostają bez zmian. Zleceniodawca nie ma galvo (2026-12-28), a kamery i print & cut działają z laserem GRBL i z K40, więc można je od razu wypróbować.

- **M5.4 przed M5.5**, bo print & cut z kamerą potrzebuje kalibracji i wyrównania.
- **M5.3 przed galvo**, bo rotary na laserze GRBL nie zależy od galvo. Tryby galvo z M5.3 (REQ-11-009, 010, 016, 017, 020 i REQ-13-170) dostaną wtedy geometrię, a zweryfikowane będą dopiero po M5.1, na emulatorze galvo.
- **M5.1 przed M5.2**, bo kreskowanie i korekcja pola trafiają do sterownika galvo.
- **M5.6 na końcu**, bo jeden test sprzętowy ma objąć wszystkie funkcje galvo.

## Punkt wyjścia w kodzie

- `bc-camera` to pusty szkielet.
- Rodzina USB `9588:9899` jest już rozpoznawana (`USB_FAMILIES`), a transport USB bulk i kreator sterownika WinUSB działają. Punkty końcowe 0x02 i 0x88 mają znacznik `UNVERIFIED`.
- `Caps` ma pola `rotary`, `camera`, `z` i `dual_laser`. Żaden sterownik nie zgłasza dziś `rotary` ani `camera`.
- `OpSettings` ma `pwm_hz` i `pulse_ns`. Brakuje opóźnień galvo, prędkości skoku, pętli i wobble.
- Planer ma jeden kąt linii i `cross_hatch`, a operacje mają pozycję Z. Mapy głębi 16-bit są w planie od M4.6.
- Dwa lasery z offsetem działają w GRBL (`Laser2Settings`). REQ-11-024 wymaga nazw źródeł i obsługi w całym programie.
- `bc-codes` ma tablice znaczników AprilTag i ArUco. Generowanie działa, a detektora w Ruście nie ma.
- Stan maszyny ma trzy osie. Oś A wymaga czwartej.

## Zasady wspólne

- Każda operacja GUI to polecenie rejestru z `data-command` (REQ-01-029). Teksty są po polsku i angielsku, a każda kontrolka ma podpowiedź.
- Schemat dokumentu rośnie z migracją: ustawienia galvo i kreskowanie w M5.1–M5.2, rotary w M5.3. Kalibracja kamery i korekcja pola należą do profilu urządzenia, nie do projektu.
- **Bezpieczeństwo galvo.** Ramka świeci wyłącznie czerwonym laserem. Start i Stop podlegają zasadom z ADR 0005 i ADR 0012. Zerwanie USB w trakcie zadania daje alarm, a program nie wznawia pracy sam. Stop w programie nie zastępuje wyłącznika awaryjnego.
- **Pedał** uruchamia zadanie tylko wtedy, gdy użytkownik wcześniej uzbroił je w oknie.
- **Prywatność kamer.** Obraz nie opuszcza komputera, poza klientem, który sam o niego poprosi. Hasła do kamer sieciowych nie trafiają do projektu ani do dziennika.
- Program nie podaje gotowych ustawień mocy i prędkości jako sprawdzonych.
- Nowe importery (`.cor`, STL, OBJ) i dekoder odpowiedzi kamer mają limity rozmiaru i trafiają do fuzzingu.

## Źródła wiedzy o protokole galvo

| Źródło | Licencja | Sprawdzono |
|---|---|---|
| MeerK40t, moduł `balormk` | MIT | 2026-12-28 |
| galvoplotter (projekt autorów MeerK40t) | MIT | 2026-12-28 |
| Balor | GPL-3.0 według `THIRD_PARTY.md` | tylko jako źródło wiedzy, bez kopiowania kodu |

Zasady z ADR 0013: własna implementacja, każde źródło w `THIRD_PARTY.md`, niepewne szczegóły ze znacznikiem `UNVERIFIED` i punktem w checkliście M5.6. Oprogramowania producenta nikt nie dekompiluje. Format `.cor` powstaje z publicznych opisów i plików użytkownika.

## ADR-y etapu

- **ADR 0022** (M5.1) — galvo BJJCZ: listy poleceń, układ współrzędnych pola, opóźnienia, bufor, Stop, model emulatora.
- **ADR 0023** (M5.2) — kreskowanie, wobble, korekcja pola i format `.cor`, automatyczny krok Z.
- **ADR 0024** (M5.3) — oś obrotowa, plastry, walec i stożek, mapa wysokości.
- **ADR 0025** (M5.4) — kamery: źródła obrazu, model obiektywu, wyrównanie, prywatność.
- **ADR 0026** (M5.5) — print & cut i rozpoznawanie materiału.

## Nowe zależności

Kandydaci sprawdzeni 2026-12-28 w crates.io. Projekt ma minimalną wersję Rusta 1.88. Pobranie wymaga zgody zleceniodawcy.

| Przyrost | Biblioteka | Licencja | Uwagi |
|---|---|---|---|
| M5.4 | `nokhwa` 0.10 | Apache-2.0 | kamery USB przez system: Media Foundation, V4L2, AVFoundation. Przed wyborem trzeba sprawdzić budowanie na Linuksie i na komputerze deweloperskim |
| M5.4 | program `ffmpeg` użytkownika | LGPL albo GPL (osobny program) | tylko RTSP. Program go nie dołącza, tak jak Gita w M4.6 |

Inne sprawdzone drogi do RTSP są gorsze. `retina` w obecnej wersji wymaga Rusta 1.96 i nie dekoduje obrazu, a `openh264` buduje kod C++, z czym na komputerze deweloperskim był już problem (DEV-002).

Bez nowych bibliotek: protokół galvo, kreskowanie, korekcja pola, STL i OBJ, MJPEG i HTTP, model obiektywu, wykrywanie szachownicy, kropek i znaczników. `kornia-apriltag` wymaga Rusta 1.89, a `apriltag` to nakładka na bibliotekę C.

## Decyzje zleceniodawcy

Do podjęcia przed danym przyrostem:

1. **Przed startem** — zgoda na rozpoczęcie M5 przy otwartych M3 i M4.
2. **Galvo LMCV4.** Odpowiedź 2026-12-28: „Nie mam galvo”. Kamery i print & cut idą pierwsze. Do ustalenia przed M5.6: test na sprzęcie (REQ-13-160, REQ-19-019) przenieść do M7 albo znaleźć testera.
3. **M5.3** — jaki rotary ma zleceniodawca i do którego lasera.
4. **M5.4** — zgoda na `nokhwa` i sposób obsługi RTSP.
5. **M5.4** — jaka kamera jest dostępna. Procedury ręczne wymagają prawdziwego obrazu.
6. **M5.4** — kamery wbudowane xTool, Thunder, WeCreat, Gweike i Omtech (REQ-12-005…009). Wymaganie xTool obowiązuje tylko wtedy, gdy interfejs jest publiczny. Przyrost zacznie się od sprawdzenia, co jest udokumentowane; marka bez publicznego opisu wróci jako pytanie o odstępstwo.

## Ryzyka

- **Brak sprzętu.** Emulator potwierdza zgodność z opisem protokołu, nie z prawdziwą płytą. Do testu M5.6 galvo pozostaje niesprawdzone na sprzęcie.
- **Czas w galvo.** Opóźnienia decydują o jakości narożników i końców linii. Program daje ich ustawienie i test, ale wartości dobiera się próbą.
- **Duże zadania.** Mapa głębi z wieloma przejściami daje miliony poleceń. Listy muszą powstawać w trakcie wysyłki, a nie w całości w pamięci.
- **Dokładność kamery.** Zależy od wysokości materiału i jakości wyrównania. Program pokazuje błąd kalibracji i wyrównania w mm.
- **Kamery w systemach.** Kodu dla macOS i Linuksa nie da się wypróbować na tym komputerze z prawdziwą kamerą.
- **Oś A.** Klasyczny GRBL ma trzy osie, więc rotary działa tam przez podmianę osi Y. Osobna oś A wymaga sterownika, który ją obsługuje, np. grblHAL.
- **K40 i rotary.** Krok płyty jest stały, więc rotary na osi Y wymaga przeliczenia skali. Sterownik ma już korekcję skali osi, z której można skorzystać.

## Koniec etapu

Przegląd według §21.3 w `docs/reviews/M5-review.md`, pełna macierz CI z fuzzingiem uruchomiona raz na kodzie końcowym, `req-check` bez błędów.

## Stan przyrostów

Wszystkie nierozpoczęte.
