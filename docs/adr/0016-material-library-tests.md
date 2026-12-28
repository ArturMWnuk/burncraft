# ADR 0016 — Biblioteka materiałów i testy materiałowe

Status: przyjęty 2026-12-28 · Etap: M4 (M4.1) · Wymagania: REQ-07-083…091, 094…097, 099…103, REQ-03-043, REQ-05-003, REQ-15-048…050, 085, 090

## Kontekst

Dobre ustawienia zależą od materiału, grubości, lasera i soczewki. Użytkownik dochodzi do nich próbami, więc program ma ułatwić dwie rzeczy: zrobienie płytki testowej i zapisanie wyniku. Błędna moc niszczy materiał albo wywołuje pożar, dlatego program **nie podaje żadnych ustawień jako sprawdzonych**, a biblioteka zaczyna pusta.

## Decyzje

### 1. Wpis i hierarchia

- Wpis to `materiał → grubość → operacja` i komplet ustawień warstwy. Grubość może być pusta (np. grawer niezależny od grubości).
- Pola dodatkowe: urządzenie (nazwa profilu), typ źródła (`co2`, `diode`, `fiber`, `uv`, `ir`, `other`), ogniskowa w mm, notatka i zdjęcia.
- Plik trzyma płaską listę wpisów. Drzewo buduje się przy odczycie, więc zmiana nazwy materiału nie wymaga przenoszenia gałęzi.
- Identyfikator wpisu jest losowy (`m` i 16 cyfr szesnastkowych) i nie zmienia się przy edycji.
- Wpis **nie zawiera** makr G-code, priorytetu ani komunikatu pauzy. Zastosowanie wpisu zostawia te pola warstwy bez zmian. Dzięki temu cudza biblioteka nie może wstawić do zadania własnych poleceń maszyny.

### 2. Miejsce i zapis

- `materials.json` i folder `material-photos/` w katalogu preferencji. Poprzednia wersja pliku zostaje jako `materials.json.bak`.
- Każde polecenie czyta plik, zmienia go i zapisuje przez plik tymczasowy, bo okno i serwer MCP mogą działać jednocześnie.
- Uszkodzony plik jest błędem z nazwą pliku. Program go nie nadpisuje.
- Zdjęcie (PNG, JPEG, do 8 MB) ma nazwę ze skrótu treści. Usuwa się je, gdy nie wskazuje na nie żaden wpis.

### 3. Łączenie, JSON i CSV

- Import JSON i CSV to łączenie z biblioteką. Wpis z pliku pasuje do istniejącego po identyfikatorze, a gdy go brak, po kluczu: materiał, grubość, operacja, urządzenie, źródło i ogniskowa.
- Wpis bez różnic jest pomijany. Przy różnicy decyduje `conflict`: `keep` (zostaw mój, domyślnie), `replace` (weź z pliku), `newer` (nowszy) albo `both` (dodaj jako osobny).
- `dry_run` podaje wynik bez zapisu; okno pokazuje go przed łączeniem.
- JSON zawiera wszystko razem ze zdjęciami (base64). CSV nie zawiera zdjęć.
- CSV ma osobne kolumny dla pól, które ludzie zmieniają w arkuszu, i kolumnę `params_json` z resztą ustawień. Separator `;` oznacza przecinek dziesiętny, bo tak czyta liczby polski arkusz. Import rozpoznaje separator, przecinek i BOM sam.
- Tekst zaczynający się od `=`, `+`, `-` lub `@` dostaje przy eksporcie apostrof, żeby arkusz nie wykonał go jako formuły. Import go usuwa.
- Błędny wiersz CSV przerywa import z numerem wiersza. Nic nie jest zapisywane częściowo.

### 4. Własne ustawienia cięcia obiektu (schemat dokumentu 6)

Siatka 10 × 10 to sto różnych zestawów ustawień, a dokument ma 30 warstw. Obiekt dostaje więc opcjonalne pole `cut`: moc, prędkość, przejścia, interwał, częstotliwość, szerokość impulsu, Z, scan offset i kerf.

- Brak pola oznacza ustawienie warstwy. Grupa przekazuje swoje `cut` dzieciom, a pole dziecka ma pierwszeństwo.
- Planer dzieli warstwę na przebiegi: najpierw obiekty bez `cut`, potem kolejne zestawy w kolejności obiektów. Zadania bez `cut` mają ten sam plan i skrót co wcześniej.
- Ustawienia podane w pod-warstwie mają pierwszeństwo przed `cut`.
- `pulse_ns` (Q-pulse) jest w parametrach warstwy i w planie. Zmieniają go tylko lasery galvo, które pominięto (DEV-010), więc generator ostrzega, że urządzenie nie zmienia tego parametru.

### 5. Generator testów (`test.create`)

| Rodzaj | Płytka |
|---|---|
| `grid` | siatka dwóch dowolnych parametrów, domyślnie moc × prędkość |
| `interval` | pola wypełnione z różnym odstępem linii |
| `scan_offset` | grupy pionowych pasków; przy złej wartości krawędzie są poszarpane |
| `focus` | linie na różnych wysokościach Z albo (`tilt`) jedna linia na pochylonym materiale z podziałką wysokości |
| `kerf` | prostokąt pocięty na paski do zmierzenia suwmiarką |

- Płytka z etykietami mieści się w zadanym rozmiarze, najwyżej 400 × 400 mm.
- Domyślnie generator bierze pierwsze dwie wolne warstwy, żeby nie zmieniać ustawień rysunku użytkownika.
- Wynik to jedna grupa z tagiem `material-test`. Pola można odczytać także po ponownym otwarciu projektu (`test.list`), a wybrane pole zapisać w bibliotece (`material.from_layer` z `object`).
- Generator ostrzega, gdy wybrane urządzenie nie zmienia badanego parametru: moc na K40 z pokrętłem, częstotliwość i impuls poza galvo, Z przy wyłączonej osi.

### 6. Kerf

Kerf to szerokość szczeliny. Pasków jest `n`, a szczelin razem z obrysem w przeliczeniu też `n`, więc `kerf = (wymiar nominalny − suma pasków) / n`. Dla pojedynczej części kerf to różnica wymiaru nominalnego i zmierzonego, dla otworu odwrotnie. Do warstwy trafia **połowa kerfu**, bo o tyle przesuwa się środek wiązki.

### 7. Font jednokreskowy

`bc-text` zawiera cztery kroje Hershey (prosty, szeryfowy, pisanka, gotyk): znaki ASCII z danych Hershey oraz polskie litery i kilka symboli złożone z tych znaków i własnych kresek. Licencja i podziękowania są w `THIRD_PARTY.md` i w plikach danych.

### 8. Bezpieczeństwo

`test.create` i `material.apply` tylko zmieniają projekt (poziom `design`). Wypalanie to zawsze osobne `job.start` poziomu `fire`: w oknie wymaga drugiego kliknięcia, a przez MCP podlega ADR 0005 i 0012.

### 9. Biblioteka wspólna (M4.6)

Synchronizację przez folder, HTTP i Git opisuje [ADR 0021](0021-pdf-depth-libraries.md) §5.
