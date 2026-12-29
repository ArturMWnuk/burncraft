# Plan etapu M5 — kamery, print & cut, rotary

Wymaganie procesowe REQ-20-001. W `requirements.yaml` jest 108 pozycji `ms: M5`. Do zrobienia jest 47: 46 MUST i 1 SHOULD (import STL i OBJ). Pominięte są 56 pozycji o laserach galvo (DEV-010, 2026-12-28) i 5 o kamerach wbudowanych w maszyny (DEV-012, 2026-12-29).

| Weryfikacja | Liczba |
|---|---|
| procedurą ręczną (głównie kamery) | 18 |
| na emulatorze | 18 |
| testem automatycznym | 11 |

**Wcześniejsze etapy.** M3 czeka na test K40, a M4 na pliki `.clb`, `.lbart` i `.lbzip`. M5 nie zależy od żadnego z nich, a zleceniodawca zgodził się na start przed ich zamknięciem (DEV-011).

**Numeracja.** Po pominięciu galvo przyrosty mają nowe numery. Poprzednia wersja planu (commit c141cca) miała sześć przyrostów, a kamery były w niej jako M5.4.

## Przyrosty

W każdym przyroście najpierw idzie commit „testy (red)”, potem „implementacja (green)”; oba są pushowane razem (REQ-20-002). Każda z 47 pozycji jest w dokładnie jednym przyroście (sprawdzone skryptem na tabeli poniżej).

| Przyrost | Zakres | Wymagania | Weryfikacja |
|---|---|---|---|
| **M5.1 Kamery: obraz, kalibracja, nakładka** | Kamery USB, MJPEG, HTTP i RTSP; kilka kamer i zszywanie; kalibracja obiektywu z wynikiem jakości; wyrównanie do lasera ręczne i przez znaczniki; ekspozycja, presety, tło; okno Kamera i nakładka na kanwie; `camera_capture` i `camera_update_overlay` w MCP | REQ-12-001…004, 011…016, 018…023; REQ-03-005, 045; REQ-15-075, 076 (20) | kalibracja i wyrównanie na obrazach wygenerowanych ze znanym zniekształceniem; serwery testowe MJPEG, HTTP i RTSP; kamera USB procedurą ręczną ze zrzutami |
| **M5.2 Print & cut i rozpoznawanie materiału** | Rejestracja 2, 3 i 4 znacznikami, czerwonym punktem albo kamerą; rozpoznawanie znaczników; składanie obrazu stołu kamerą na głowicy; położenie i obrót materiału z dopasowaniem projektu; wykrywanie resztek; `detect_material_outline` w MCP | REQ-11-012…015; REQ-12-017, 024…026; REQ-15-077 (9) | transformacje porównane z zadanym obrotem, skalą i skosem; obrazy testowe ze znanym położeniem arkusza; procedura ręczna |
| **M5.3 Rotary i tryby specjalne** | Wałki i uchwyt na osi Y albo A, zapisane konfiguracje, sekcje, jog osi obrotowej; stożki, podajnik, środek przedmiotu, dwa lasery, mapa wysokości powierzchni; naprzemienna ramka; mapa głębi z STL i OBJ | REQ-11-001…008, 011, 018, 019, 021, 024, 031; REQ-13-091; REQ-03-036; REQ-10-011; REQ-02-105 (18) | G-code na emulatorze GRBL z osią Y i A; geometria walca i stożka; siatki 3D ze znaną wysokością; procedura ręczna okna Przesuń |

### Kolejność

- **Kamery pierwsze**, bo działają z laserem GRBL i z K40, więc zleceniodawca może je od razu wypróbować.
- **Print & cut po kamerach**, bo rejestracja kamerą potrzebuje kalibracji i wyrównania.
- **Rotary na końcu**, ale nie zależy od kamer, więc można zamienić kolejność.

## Punkt wyjścia w kodzie

- `Caps` ma pola `rotary`, `camera`, `z` i `dual_laser`. Żaden sterownik nie zgłasza dziś `rotary` ani `camera`.
- Dwa lasery z offsetem działają w GRBL (`Laser2Settings`). REQ-11-024 wymaga nazw źródeł i obsługi w całym programie.
- `bc-codes` ma tablice znaczników AprilTag i ArUco. Detektor powstał w M5.1 (`bc-camera::detect`).
- Stan maszyny ma trzy osie. Oś A wymaga czwartej.

## Zasady wspólne

- Każda operacja GUI to polecenie rejestru z `data-command` (REQ-01-029). Teksty są po polsku i angielsku, a każda kontrolka ma podpowiedź.
- Schemat dokumentu rośnie z migracją: rotary i podajnik w M5.3. Kalibracja kamery należy do profilu urządzenia, nie do projektu.
- **Prywatność kamer.** Obraz nie opuszcza komputera, poza klientem, który sam o niego poprosi. Hasła do kamer sieciowych nie trafiają do projektu ani do dziennika.
- Program nie podaje gotowych ustawień mocy i prędkości jako sprawdzonych.
- Nowe importery (STL, OBJ) i dekoder odpowiedzi kamer mają limity rozmiaru i trafiają do fuzzingu.

## ADR-y etapu

- **ADR 0022** (M5.1) — kamery: źródła obrazu, model obiektywu, wyrównanie, prywatność.
- **ADR 0023** (M5.2) — print & cut i rozpoznawanie materiału.
- **ADR 0024** (M5.3) — oś obrotowa, sekcje, stożek, mapa wysokości.

## Nowe zależności

Kandydaci sprawdzeni 2026-12-28 w crates.io. Projekt ma minimalną wersję Rusta 1.88. Pobranie wymaga zgody zleceniodawcy.

| Przyrost | Biblioteka | Licencja | Uwagi |
|---|---|---|---|
| M5.1 | `nokhwa` 0.10 | Apache-2.0 | kamery USB przez system: Media Foundation, V4L2, AVFoundation. Przed wyborem trzeba sprawdzić budowanie na Linuksie i na komputerze deweloperskim |
| M5.1 | program `ffmpeg` użytkownika | LGPL albo GPL (osobny program) | tylko RTSP. Program go nie dołącza, tak jak Gita w M4.6 |

Inne sprawdzone drogi do RTSP są gorsze. `retina` w obecnej wersji wymaga Rusta 1.96 i nie dekoduje obrazu, a `openh264` buduje kod C++, z czym na komputerze deweloperskim był już problem (DEV-002).

Bez nowych bibliotek: STL i OBJ, MJPEG i HTTP, model obiektywu, wykrywanie szachownicy, kropek i znaczników. `kornia-apriltag` wymaga Rusta 1.89, a `apriltag` to nakładka na bibliotekę C.

## Decyzje zleceniodawcy

Do podjęcia przed danym przyrostem:

1. **Do domknięcia M5.1** — jaka kamera jest dostępna. REQ-12-001, 002, 015, 018 oraz z M5.2 REQ-12-017, 024 i 026 mają status `done`: kod i testy są, ale nie sprawdzono ich na prawdziwej kamerze.
2. **Do sprawdzenia M5.3 na sprzęcie** — zleceniodawca nie ma obrotnicy, więc sprawdzenie czeka, aż jakaś będzie dostępna.

Podjęte:

- pominięcie galvo (DEV-010, 2026-12-28),
- start M5 przy otwartych M3 i M4 (DEV-011, 2026-12-29),
- `nokhwa` do kamer USB: „Pobierz (Recommended)” (2026-12-29),
- RTSP przez program `ffmpeg` użytkownika: „Przez ffmpeg (Recommended)” (2026-12-29),
- pominięcie kamer wbudowanych w maszyny (DEV-012, 2026-12-29),
- M5.3 tylko na emulatorze: „Nie mam obrotnicy” (2026-12-29).

## Ryzyka

- **Dokładność kamery.** Zależy od wysokości materiału i jakości wyrównania. Program pokazuje błąd kalibracji i wyrównania w mm.
- **Kamery w systemach.** Kodu dla macOS i Linuksa nie da się wypróbować na tym komputerze z prawdziwą kamerą.
- **Oś A.** Klasyczny GRBL ma trzy osie, więc rotary działa tam przez podmianę osi Y. Osobna oś A wymaga sterownika, który ją obsługuje, np. grblHAL.
- **K40 i rotary.** Krok płyty jest stały, więc rotary na osi Y wymaga przeliczenia skali. Sterownik ma już korekcję skali osi, z której można skorzystać.

## Koniec etapu

Przegląd według §21.3 w `docs/reviews/M5-review.md`, pełna macierz CI z fuzzingiem uruchomiona raz na kodzie końcowym, `req-check` bez błędów.

## Stan przyrostów

- **M5.1 Kamery** — gotowe 2026-12-29 ([ADR 0022](../adr/0022-cameras.md), [procedury](../procedures/M5-gui-checks.md)). Do sprawdzenia na sprzęcie: kamera USB i jej regulacje, RTSP, wyrównanie na wypalonym arkuszu.
- **M5.2 Print & cut i rozpoznawanie materiału** — gotowe 2026-12-29 ([ADR 0023](../adr/0023-print-and-cut.md), [procedury](../procedures/M5-gui-checks.md)). Do sprawdzenia na sprzęcie: dokładność cięcia po wydruku, rozpoznawanie prawdziwych resztek, kamera na głowicy.
- **M5.3 Rotary i tryby specjalne** — gotowe 2026-12-29 ([ADR 0024](../adr/0024-rotary-and-special-modes.md), [procedury](../procedures/M5-gui-checks.md)). Sprawdzone tylko na emulatorach. Do sprawdzenia na sprzęcie: obrotnica na osi Y i A, stożek, podajnik, sonda wysokości, dwa lasery.
