# ADR 0024 — obrotnica i tryby specjalne

- Status: przyjęty
- Data: 2026-12-29
- Dotyczy: M5.3; REQ-11-001…008, 011, 018, 019, 021, 024, 031; REQ-13-091; REQ-03-036; REQ-10-011; REQ-02-105
- Powiązane: [0011](0011-gcode-compiler.md) (G-code), [0014](0014-lihuiyu-moshi.md) (K40), [0021](0021-pdf-depth-libraries.md) (mapy głębi), [0023](0023-print-and-cut.md) (korekta położenia)

Zleceniodawca nie ma obrotnicy (2026-12-29). Wszystko poniżej sprawdzono na emulatorach, a nie na maszynie.

## 1. Projekt jest w milimetrach powierzchni

Projekt opisuje rozwiniętą powierzchnię przedmiotu: X biegnie wzdłuż jego osi, a Y po obwodzie. Plan,
podgląd i szacowanie zostają w tych milimetrach. Na ruch osi przelicza je dopiero sterownik, więc zmiana
obrotnicy nie zmienia projektu.

Ruch osi na 1 mm powierzchni to `mm_per_rev / (π · d)`. Dla uchwytu `d` jest średnicą przedmiotu, a dla
wałków średnicą wałka: przedmiot toczy się po wałku bez poślizgu, więc jego średnica nie zmienia drogi
po powierzchni. Służy wtedy do obliczania obwodu i obrotu o kąt.

Prędkość jest przeliczana tak, żeby plamka szła po powierzchni z prędkością warstwy. Dla osi A program
przyjmuje, że posuw F liczy się po wektorze wszystkich osi. **Niesprawdzone** na prawdziwym grblHAL.

## 2. Oś Y albo A

- **Y**: silnik obrotnicy jest podłączony zamiast osi Y. Działa z każdym GRBL i z K40. Krok płyty K40 jest
  stały, więc przeliczane są współrzędne zadania.
- **A**: osobna oś. Wymaga sterownika, który ją zgłasza w statusie.

Sterownik bez osi A odrzuca wiersze z literą `A`, ale wykonuje pozostałe. Zadanie wypaliłoby wtedy
wszystko w jednej linii. Dlatego program sprawdza oś przed wysłaniem i odmawia startu, także z kolejki.

Obrotnica i podajnik są w projekcie (schemat 12, migracja z 11 bez zmian w danych). Włączenie jednego
wyłącza drugie. Konfiguracje produktów są poza projektem, w `rotary.json` w katalogu preferencji.

Czynną obrotnicę, podajnik i mapę wysokości widać stale na kanwie.

## 3. Sekcje, ruch bez wiązki, podajnik

Podział jest w planie, żeby podgląd i „rozpocznij od tego miejsca” pokazywały prawdziwą kolejność.
Zadanie jest cięte na pasy o podanej wysokości i każdy pas kończy się przed następnym.

„Obracaj tylko między liniami” z osią Y wymaga linii wzdłuż osi przedmiotu; plan ostrzega, gdy wiązka
świeci podczas obrotu (`rotary_turns_while_cutting`). Z osią A program obraca przedmiot do środka sekcji,
a resztę rysuje osią Y maszyny z poprawką na krzywiznę. Wymaga to sekcji nie wyższej niż średnica
przedmiotu.

Projekt wyższy niż obwód daje ostrzeżenie `rotary_overlap`.

Podajnik używa tych samych sekcji. Materiał przesuwa oś A, oś Y albo człowiek. W ostatnim przypadku
zadanie zatrzymuje się i pisze, o ile milimetrów przesunąć materiał.

## 4. Stożek

Użytkownik podaje średnicę w dwóch miejscach. Łuk ma mieć w każdym miejscu długość z projektu, więc tam,
gdzie średnica jest mniejsza, przedmiot obraca się więcej. Korekta jest w planie, co 1 mm wzdłuż osi. Nie
koryguje wysokości ostrzenia: przy dużym kącie trzeba pochylić przedmiot.

## 5. Mapa wysokości

Sonda mierzy siatkę od 2 × 2 do 2500 punktów. Wysokość między punktami jest liczona
dwuliniowo, a poza siatką jest taka jak na jej brzegu, z ostrzeżeniem `height_outside`. Kompilator G-code
dzieli długie linie i dopisuje Z.

Punktem odniesienia jest miejsce, w którym użytkownik ustawił ostrość. Dzięki temu nie trzeba znać
odległości sondy od ogniska.

Mapa jest w sesji, nie w projekcie, bo dotyczy leżącego arkusza. Ustawienie zera, bazowanie i rozłączenie
ją usuwają. Nie działa z obrotnicą, z podajnikiem, ze startem od bieżącej pozycji ani z K40, bo tam nie ma
osi Z.

Pomiar idzie punkt po punkcie osobnymi poleceniami. Host wykonuje polecenia po kolei, więc jeden długi
pomiar blokowałby przycisk Stop. Sonda, która nie trafi w materiał, przerywa pomiar.

## 6. Modele STL i OBJ

Import robi z modelu mapę głębi 16 bitów widzianą z góry i wstawia ją jako obraz w trybie `depth16`.
Najwyższe miejsce jest jasne, a najniższe ciemne, jak w pozostałych mapach głębi. Czytnik jest własny:
STL binarny i tekstowy, z OBJ wiersze `v` i `f`. Pliki nie podają jednostki, więc domyślnie są to mm.

Limity: 256 MB, 5 mln trójkątów, 10 m, mapa do 4096 pikseli na bok. Przy bardzo złożonych modelach mapa
ma mniej pikseli. Importer jest w fuzzingu (`mesh_import`).

## 7. Dwa lasery i ramka

Oba źródła mają nazwy, widoczne w ustawieniach warstwy i w komentarzach G-code. Przesunięcie i słowa
wyboru są takie jak w ADR 0011.

Pojedyncza ramka działa jak dotąd. Ramka powtarzana albo na zmianę (prostokąt i kontur) idzie jako zadanie
bez wiązki, dzięki czemu działają na niej Stop i Pauza.

## 8. Bezpieczeństwo MCP

Ustawienia obrotnicy, podajnika i konfiguracje mają poziom `design`. Ruch (`rotary.jog`, `device.center`,
`height.probe`, `height.probe_step`) ma poziom `motion`. `height.set` ma poziom `config`, bo wpisana
z palca mapa steruje osią Z.
