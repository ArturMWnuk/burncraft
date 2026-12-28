# ADR 0018 — Obrazy zaawansowane, trasowanie i symulacja wypalenia

Status: przyjęty 2026-12-28 · Etap: M4 (M4.3) · Wymagania: REQ-02-103, REQ-06-010, 011, 016, 020…024, 030, 032…040, REQ-09-007, REQ-15-024, 036

## Kontekst

M4.2 (ADR 0017) dało jedną klasę `Raster`, z której korzystają podgląd, eksport i planer. Nowe tryby i korekty muszą w niej zostać, żeby podgląd nadal był zgodny z zadaniem co do piksela. Trasowanie zamienia obraz na ścieżki, a symulacja ma pokazać skutek wypalenia, którego bez materiału nie da się znać dokładnie.

## Decyzje

### 1. Korekty (schemat dokumentu 8)

przycięcie → lustro → szarość → siatka lasera → **ostrzenie** → **progi czerni i bieli** → **wyrównanie histogramu** → jasność i kontrast → gamma → **krzywa tonalna** → negatyw → tryb → maska

- Ostrzenie to maska wyostrzająca: `v + siła · (v − rozmycie)`. Promień jest w punktach lasera, bo liczy się wynik na materiale, a nie rozdzielczość pliku.
- Progi: jasność do progu czerni daje pełną wiązkę, od progu bieli brak wiązki.
- Wyrównanie histogramu liczy się z przyciętego obrazu.
- Krzywe to punkty połączone krzywą monotoniczną (Fritsch–Carlson): nie wychodzi poza punkty i nie faluje. Krzywa tonalna działa na odcienie 0–255 w każdym trybie, krzywa mocy na moc 0–100 % tylko w Grayscale.
- Pass-through pomija wszystkie korekty.
- Obszar roboczy pokazuje korekty tonalne. Ostrzenie i krzywą mocy widać w oknie Obraz.

### 2. Tryby

| Tryb | Metoda |
|---|---|
| Halftone | kropki o zmiennej wielkości: gęstość (LPI), kąt względem obszaru roboczego, kształt (okrągły, eliptyczny, romb, linia). Progi są wyrównane do rozkładu, więc każdy kształt oddaje tę samą średnią szarość |
| Sketch | kreska: piksel dzielony przez swoje rozmyte otoczenie, potem Floyd–Steinberg. Płaskie pola znikają, także zupełnie czarne; zostają krawędzie |
| Pulse (cieniowanie CO2) | wiersz dzielony na komórki; szarość to długość impulsu, a nie liczba pojedynczych punktów. Impuls nie jest krótszy niż zadany, bo rura CO2 nie zapala się na bardzo krótko. Reszta przechodzi na sąsiednie komórki |

### 3. Trasowanie

- Kod własny z publicznych opisów: obejście brzegów obszarów z położeniem krawędzi interpolowanym między pikselami, dopasowanie krzywych Béziera metodą najmniejszych kwadratów (Schneider 1990), ścienianie do linii centralnej (Zhang i Suen 1984). Programy na licencji GPL nie były źródłem.
- Trasowany jest obraz po korektach, z przycięciem i maską. Jasność i kontrast działają więc także tutaj.
- Parametry: `threshold` (ciemniejsze od progu), `cutoff` (dolna granica jasności — trasowanie pasma odcieni), `smoothness` (od jakiego załamania powstaje narożnik), `optimize` (tolerancja krzywych w pikselach), `ignore` (najmniejsza plama w pikselach), `centerline`, `sketch` (próg względem otoczenia, dla skanów i zdjęć szkiców z nierównym światłem).
- Wynik to jedna ścieżka z otworami na warstwie kształtów. Linia centralna daje ścieżki otwarte i jest krótsza od kreski o około połowę jej grubości na każdym końcu.
- Obraz powyżej 64 MPix jest trasowany po pomniejszeniu, z informacją w wyniku.
- Wsadowo: lista plików do SVG albo DXF w podanym folderze. Błąd jednego pliku nie przerywa pozostałych.

### 4. Maska, kalibracja, bitmapa z zaznaczenia

- Maska wektorowa może zachować kształt (`keep`), żeby po wypaleniu obrazu wyciąć jego obrys.
- Kalibracja: dwa punkty obszaru roboczego i prawdziwa odległość między nimi. Obraz jest skalowany równomiernie, a pierwszy punkt zostaje na miejscu. Podane położenia docelowe dodatkowo obracają i przesuwają obraz.
- Zaznaczenie do bitmapy: kształty zamknięte są wypełniane, otwarte rysowane kreską o podanej szerokości, obrazy wchodzą po korektach. Oryginały można zachować.

### 5. Symulacja wypalenia

Dawka energii (J/mm²) w punkcie to suma z odcinków zadania: `moc lasera · moc % / prędkość` na milimetr, rozłożona plamką Gaussa. Część energii (`spread`) rozchodzi się szerzej (`heat`), co udaje przewodzenie ciepła. Suma dawek jest równa energii zadania; sprawdza to test. Zaciemnienie to `1 − exp(−dawka / dose)`, gdzie `dose` opisuje materiał.

**Granice.** To przybliżenie do porównywania ustawień, nie prognoza. Model nie zna materiału, ostrości, nadmuchu, rozpędzania głowicy, stygnięcia między przejściami ani zapłonu rury. Domyślne wartości nie są zmierzone dla żadnego materiału, a okno mówi to wprost.

### 6. HEIC

- Program nie zawiera kodeka, bo HEVC jest objęty patentami. Używa kodeka z systemu: WIC w Windows (rozszerzenia HEIF i HEVC ze sklepu), `sips` w macOS, `heif-dec` lub `heif-convert` w Linuksie. Dekoduje osobny proces z limitem minuty, więc uszkodzony plik nie zagraża programowi i nie potrzeba nowej zależności.
- Gdy kodeka nie ma, import mówi, czego brakuje. Obraz trafia do projektu jako PNG, więc projekt otworzy się wszędzie.
