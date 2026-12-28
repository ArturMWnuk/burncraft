# ADR 0017 — Obrazy: obiekt, przetwarzanie i droga do lasera

Status: przyjęty 2026-12-28 · Etap: M4 (M4.2) · Wymagania: REQ-01-024, REQ-02-017, 048, 067, 096…102, 104, REQ-06-001…009, 012, 017…019, 025…029, 041, 042, REQ-07-007, REQ-15-035, 088, REQ-16-002

## Kontekst

Zdjęcie trzeba zamienić na linie skanowania z włączaną wiązką (dither) albo ze zmienną mocą (Grayscale). Użytkownik musi przed wypaleniem zobaczyć dokładnie to, co wypali laser. Obrazy są duże: wymagania mówią o 50 MPix na obszarze roboczym i 20 000 × 20 000 px w podglądzie.

## Decyzje

### 1. Obiekt (schemat dokumentu 7)

- Nowy rodzaj obiektu `image`: `source` (nazwa danych), `w` i `h` w mm oraz `settings`. Lewy dolny róg leży w (0, 0) układu lokalnego, a położenie, skalę i obrót daje `transform`, jak w innych obiektach.
- Ustawienia są **przy obiekcie**, nie przy warstwie: tryb, próg, jasność, kontrast, gamma, negatyw, lustro, DPI, pass-through, przycięcie i maska. Warstwa daje moc, prędkość, odstęp linii, kąt, overscan i liczbę przejść. Dwa zdjęcia na jednej warstwie mogą więc mieć różne korekty.
- Wszystkie zmiany są nieniszczące. Przycięcie to prostokąt w pikselach oryginału, a maska to ścieżka w układzie lokalnym obiektu.
- `local_path` obrazu to jego prostokąt. Dzięki temu działają ramki, zaznaczanie, wyrównywanie i ostrzeżenia o obszarze roboczym. Polecenia zmieniające kształt ścieżki (booleany, offset, węzły, gumka) odmawiają pracy na obrazie.

### 2. Dane obrazu

- Dane leżą w `Document::images` jako `Arc<[u8]>`. Historia cofania, schowek i kopie obiektu współdzielą jeden bufor.
- Nazwa to skrót SHA-256 treści z rozszerzeniem. Ten sam plik wstawiony dwa razy zajmuje miejsce raz. Przy otwieraniu projektu skrót jest sprawdzany, a dane niezgodne z nazwą są odrzucane.
- W `.bcraft` obraz jest w `images/<nazwa>`: PNG dla 8 bitów, TIFF dla 16 bitów. PNG trafia do projektu bajt w bajt. Pozostałe formaty są przekodowane bezstratnie po zdekodowaniu; orientacja z EXIF jest wtedy uwzględniona.
- Zapisują się tylko obrazy, których używa jakiś obiekt.

### 3. Import

- PNG, JPG, BMP, GIF (pierwsza klatka), TIFF 8 i 16 bit, WebP oraz obrazy osadzone w SVG. O formacie decyduje zawartość pliku.
- Rozmiar w mm wynika z DPI w pliku, a gdy go brak — z 96 DPI. Obraz większy niż obszar roboczy jest zmniejszany do obszaru, z ostrzeżeniem.
- Limity: 500 MPix, bok 65 535 px, plik 1 GB. Importer jest w fuzzingu.
- Odnośniki SVG do plików na dysku i do sieci są pomijane z ostrzeżeniem. Cudzy SVG nie może wczytać pliku użytkownika.
- Obraz trafia na warstwę w trybie Image. Gdy takiej nie ma, importer przestawia na ten tryb pierwszą wolną warstwę i nie zmienia warstw, które są w użyciu.

### 4. Kolejność przetwarzania

przycięcie → lustro → szarość (przezroczystość na białym tle) → skalowanie do siatki lasera → jasność i kontrast → gamma → negatyw → tryb → maska

- Liczenie odbywa się na 16 bitach, więc TIFF 16-bit nie traci odcieni przed ditherem.
- Czarny piksel to pełna moc, biały to brak wiązki.
- Piksele poza obrazem i poza maską są puste i nie przyjmują ani nie oddają błędu ditheru.
- **Siatka lasera** ma piksel równy odstępowi linii warstwy albo `25,4 / DPI`, gdy obraz ma własne DPI. Siatka jest obrócona o kąt skanowania, a obraz jest w niej próbkowany, więc obrócone zdjęcie nie wymaga osobnej ścieżki.
- **Pass-through** nie skaluje, nie koryguje i nie ditheruje: jeden piksel pliku to jeden piksel lasera, a jego szarość to moc. Obraz obrócony względem linii skanowania daje ostrzeżenie, bo wtedy odpowiedniości 1:1 nie ma.

### 5. Tryby

| Tryb | Metoda |
|---|---|
| Threshold | jeden próg 0–255 |
| Ordered | macierz Bayera 8 × 8 |
| Atkinson, Dither (Floyd–Steinberg), Stucki, Jarvis, Sierra, Burkes | rozpraszanie błędu, wagi z publikacji, zawsze od lewej do prawej |
| Newsprint | skupiona kropka pod kątem 45°, komórka 8 × 8 pikseli |
| Grayscale | 256 poziomów mocy od `power_min` do `power_max` |

### 6. Podgląd kafelkowy równy zadaniu

Rozpraszanie błędu zależy od wszystkich wcześniejszych pikseli. Kafelek policzony osobno różniłby się od zadania.

- Threshold, Ordered, Newsprint i Grayscale nie zależą od sąsiadów. Kafelek liczy się na żądanie.
- Tryby z rozpraszaniem liczą **cały** obraz raz i trzymają wynik po jednym bicie na piksel (20 000 × 20 000 px to 50 MB). Kafelki są z niego wycinane.
- Podgląd, eksport bitmapy i planer używają tej samej klasy `Raster` i tej samej pamięci podręcznej. Zgodność wynika z konstrukcji i jest sprawdzana testem.

Podgląd 1:1 rysuje plamkę o zadanej średnicy na każdym wypalonym pikselu. Wiązka świeci na całej długości piksela, więc ślad wystaje poza niego o promień plamki. Domyślnie okno pokazuje same punkty (plamka 0). Ślad pokazuje, czy linie się zlewają; nie jest symulacją wypalenia materiału (M4.3).

### 7. Wyświetlanie na obszarze roboczym

- Dekoder buduje piramidę: każdy poziom ma połowę boku poprzedniego. Okno pobiera kafelki 512 × 512 px potrzebnego poziomu metodą kanału `gui.image_tile` i trzyma je w teksturach z limitem.
- Korekty tonalne, negatyw, lustro i maska działają na GPU (tablica 256 wartości z rdzenia, maska w buforze szablonu). Przesunięcie suwaka nie wymaga nowych kafelków.
- Obszar roboczy pokazuje obraz przed ditherem. Wynik ditheru jest w oknie Obraz.

### 8. Planer

- Warstwa w trybie Image wypala tylko obrazy, a pozostałe tryby tylko kształty. Obiekt na niewłaściwej warstwie daje ostrzeżenie (`image_on_vector_layer`, `shape_on_image_layer`) i jest pomijany.
- Piksele o tej samej mocy w wierszu są łączone w jeden ruch. Działają overscan, scan offset, dwa kierunki, cross-hatch, pod-warstwy, przejścia i strefy zakazane.
- Limit to 20 mln ruchów na obraz. Powyżej planer zwraca błąd z radą, żeby zwiększyć odstęp linii.
- `plan.preview` scala piksele wiersza w jeden odcinek i dołącza miniaturę przetworzonego obrazu, żeby okno Podgląd nie dostawało milionów odcinków.

### 9. Granice

Halftone, Sketch, ostrzenie, krzywe, kalibracja, trasowanie i symulacja wypalenia należą do M4.3, mapy głębi do M4.6. Dobór mocy do materiału to test materiałowy (ADR 0016); program nie podaje gotowych ustawień.
