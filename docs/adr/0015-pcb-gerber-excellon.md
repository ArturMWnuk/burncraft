# ADR 0015 — Gerber, Excellon i negatyw miedzi PCB

Status: przyjęty 2026-12-25 · Etap: M3 · Wymagania: REQ-02-082, 083, REQ-11-039…042 (DEV-008)

## Kontekst

Laminat jest pomalowany. Laser usuwa farbę tam, gdzie miedź ma zostać wytrawiona, a farba na ścieżkach chroni je w kąpieli. Obszar wypalania to więc **płytka minus miedź**. Błąd w odczycie pliku albo w szerokości wiązki niszczy płytkę: zbyt wąska ścieżka się przetrawi, a farba w odstępie zostawi zwarcie.

## Decyzje

### 1. Własne parsery bez nowych zależności

`bc_io::gerber` i `bc_io::excellon` powstały od zera na podstawie publicznych opisów formatów (`THIRD_PARTY.md`). Każdy plik jest rozpoznawany po treści, bo rozszerzenia (`.gbr`, `.gtl`, `.drl`, `.txt`) nie są ustalone.

- **Gerber**: obraz powstaje przez składanie kształtów w kolejności pliku. Ciemne dodają miedź, jasne ją usuwają. Wynik to spójne obszary z otworami.
- Polecenie, którego nie da się wykonać, jest **błędem z numerem wiersza**, a nie ostrzeżeniem. Obraz miedzi z brakami wyglądałby poprawnie.
- Brak `M02`/`M30` na końcu daje ostrzeżenie, że plik może być ucięty. Atrybut `FilePolarity Negative` też daje tylko ostrzeżenie: kształty nie są odwracane.
- **Excellon**: otwory, szczeliny G85 i proste frezowanie.

### 2. Obszar wypalania (`bc_geom::pcb::etch_mask`)

- Tor środka wiązki leży w odległości pół szerokości wiązki (plus `copper_margin`) od miedzi, więc ścieżki nie robią się węższe.
- Ten sam obszar jest cofnięty o pół wiązki od krawędzi płytki.
- Odstęp węższy od wiązki nie da się oczyścić bez naruszenia ścieżki. Farba w nim zostaje, a polecenie podaje miejsca i najmniejszy odstęp. Program nie zwęża ścieżek sam.
- `band` ogranicza wypalanie do pasa wokół miedzi: krócej trwa, ale między ścieżkami zostają wyspy miedzi.
- Punkty pod wiertło leżą w środkach otworów i nie są większe od otworu.

### 3. Polecenie `pcb.etch_mask`

- Jedno polecenie rejestru dla GUI, CLI (`burncraft-cli pcb`) i MCP. Cały wynik to jeden krok cofania.
- Wynik trafia na warstwę „PCB Top” albo „PCB Bottom” w trybie wypełnienie + linia. Linia czyści krawędź i odstępy węższe od kroku wypełnienia. Domyślny odstęp linii to połowa szerokości wiązki.
- Ponowne wywołanie zastępuje wynik tej samej strony, a moc i prędkość warstwy zostają.
- Dolna strona jest odbijana w poziomie, bo płytka leży miedzią do góry. Stronę podaje atrybut `FileFunction` albo nazwa pliku; gdy jej nie ma, program przyjmuje górę i ostrzega.
- Miedź i kółka w miejscach zbyt wąskich odstępów są obiektami pomocniczymi, które nigdy nie są wypalane.
- **Moc i prędkość nie są podpowiadane.** Zależą od farby i lasera; okno każe sprawdzić je na odpadzie.

### 4. Okno „Płytka PCB”

Import pliku Gerber w GUI otwiera okno PCB, które proponuje negatyw albo zwykłe wczytanie rysunku. Obrys i wiercenia tej samej płytki dopisują się z folderu pliku miedzi.

## Sprawdzenie

- Testy na własnych plikach wzorcowych (`crates/bc-io/tests/fixtures/pcb`): pola, polaryzacja, a w G-code każdy punkt z włączoną wiązką poza miedzią.
- Porównanie jednorazowe 2026-12-25 na 5 płytkach przykładowych KiCada 10 (pliki nie są w repozytorium): obraz miedzi zgodny z rysunkiem KiCada co do 1 piksela (0,06–0,08 mm). Na płytce `ecc83-pp` wypalony obszar z G-code nie wchodzi w miedź głębiej niż 0,025 mm (rozdzielczość porównania) i pokrywa całe tło.
- Czas na największej z nich (312 × 107 mm, 1720 otworów): 6 s na przygotowanie i 5,5 s na G-code.

**Nie sprawdzono na laserze**: szerokości wiązki w farbie, czystości miedzi po wypaleniu, mocy, prędkości, zgodności odbicia z płytką ani trawienia.
