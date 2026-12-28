# ADR 0021 — PDF, mapy głębi, usuwanie tła i biblioteki

- Status: przyjęty
- Data: 2026-12-28
- Dotyczy: M4.6; REQ-02-022, 076, 077, 078; REQ-03-044; REQ-06-013, 014, 015, 031; REQ-07-093
- Powiązane: [0008](0008-import-export.md) (import i eksport), [0016](0016-material-library-tests.md) (biblioteka materiałów), [0017](0017-images.md) (obrazy)

## 1. Import PDF i AI

`lopdf` czyta strukturę pliku, a treść strony interpretuje własny kod w `bc-io/src/pdf`. Gotowe
biblioteki rysujące PDF dają piksele, a tu potrzebne są krzywe na warstwach.

- Wczytywana jest jedna strona, domyślnie pierwsza. Okno pyta o numer, gdy stron jest więcej.
- AI działa, gdy plik zapisano ze zgodnością PDF. Stary format PostScript daje błąd z podpowiedzią.
- Kształty zachowują krzywe Béziera. Przycięcia liczy geometria, więc na kanwie zostaje to, co widać.
- Kolor staje się warstwą tak jak w SVG. Przezroczystość miesza kolor z bielą, a obraz z maską
  zachowuje kanał alfa.
- Tekst z osadzonym fontem staje się krzywymi, bo font z pliku bywa niepełny. Bez osadzonego fontu
  zostaje tekstem do edycji.
- Gradienty i desenie są pomijane z ostrzeżeniem.
- Limity: rozmiar rozpakowanych danych, liczba poleceń strony, głębokość zagnieżdżenia. Import jest
  w fuzzingu.

## 2. Eksport PDF

`pdf-writer`, strona o rozmiarze rysunku, 1 jednostka = 1/72 cala. Kształty są krzywymi w kolorach
warstw, obrazy mają kanał alfa. Tekst jest eksportowany jako krzywe, więc plik wygląda wszędzie tak
samo. Test eksportuje rysunek i wczytuje go z powrotem.

## 3. Mapa głębi i usuwanie tła

Model 3D do grawerowania to obraz w jednym z trzech trybów. Osobny rodzaj obiektu powielałby
przycinanie, maski, kalibrację i korekty obrazu. Ciemne miejsca są głębokie, a `relief` to
zamierzona głębokość czarnego w mm.

| Tryb | Działanie |
|---|---|
| `slice` | relief podzielony na warstwy; każde przejście wypala tę samą mocą miejsca głębsze od progu. Linie mogą się obracać między warstwami, a oś Z schodzić z głębokością |
| `depth` | jedno przejście z mocą według głębi, 256 poziomów |
| `depth16` | jak wyżej, 65 536 poziomów w planie zadania |

Sterownik może mieć mniej poziomów mocy niż plan. Wysyłka do lasera galwanometrycznego dojdzie w M5.
Program nie przelicza głębokości na moc: potrzebna jest próba na materiale. Import STL i OBJ jest w M5.

Tło usuwa sieć U²-Net „p” (Apache-2.0, 4,4 MB) uruchamiana przez `tract-onnx`. Model jest częścią
programu (decyzja zleceniodawcy 2026-12-28), a użytkownik może wskazać większy plik U²-Net albo
IS-Net. Obraz nie opuszcza komputera.

- Wynik to kanał alfa w nowym pliku obrazu. Rozmiar, położenie i ustawienia zostają, a cofnięcie
  przywraca oryginał.
- Przezroczyste piksele liczą się jako białe. W negatywie białe jest wypalane, więc tło usunięte z
  obrazu w negatywie będzie wypalone. Wtedy lepsza jest maska kształtem.
- Polecenie czeka, gdy na urządzeniu trwa zadanie, bo zajęty host opóźniłby Stop.

## 4. Biblioteka grafik

Biblioteka to foldery ze zwykłymi plikami: folder `graphics` w katalogu ustawień i foldery dołączone
przez użytkownika. Kategoria to podfolder. Nie ma osobnej bazy, więc pliki można kopiować i
porządkować także poza programem.

Program zapisuje, przenosi i usuwa tylko w swoim folderze. Usunięty plik trafia do
`graphics-deleted`. Zaznaczenie zapisuje się jako `.bcraft` razem z ustawieniami warstw; przy
wstawianiu warstwa istniejąca w projekcie zachowuje swoje ustawienia.

## 5. Wspólna biblioteka materiałów

Po drugiej stronie jest jeden plik `burncraft-materials.json` w formacie eksportu, razem ze
zdjęciami. Miejsce może być folderem, adresem HTTPS z GET i PUT albo repozytorium Git.

**Łączenie.** Program pamięta stan po ostatniej synchronizacji i łączy trzy wersje po identyfikatorze
wpisu. Strona bez zmian przyjmuje zmianę drugiej, także usunięcie. Zmiana wygrywa z usunięciem. Wpis
zmieniony po obu stronach rozstrzyga ustawienie: nowszy, mój albo wspólny. Identyczne wpisy dodane
osobno na dwóch komputerach łączą się w jeden. Brak wspólnego pliku nie oznacza usunięcia wpisów.

**Jednoczesny zapis.** Folder: plik blokady i porównanie skrótu przed zamianą. HTTP: `If-Match` z
ETag. Git: odrzucone wypchnięcie. Gdy ktoś zapisał wcześniej, program pobiera plik i łączy od nowa,
najwyżej cztery razy. Serwer HTTP bez ETag nie daje tej ochrony.

**Bezpieczeństwo.** Tylko `https://`, `ssh://`, SSH i ścieżki lokalne; `http://` tylko na tym samym
komputerze. Adres z hasłem jest odrzucany. Nagłówek `Authorization` pochodzi ze zmiennej
środowiskowej i nie jest zapisywany. Git używa programu zainstalowanego przez użytkownika, bez pytań
w ukrytym oknie, a zmiany podpisuje „BurnCraft”, bez nazwiska i adresu. Makra G-code są usuwane z
wpisów. Synchronizacja nie działa w trakcie zadania.

TLS obsługuje system (`native-tls`), bo `ring` nie buduje się na komputerze deweloperskim (DEV-002).

## 6. Formaty innych programów

Import `.clb`, `.lbart` i `.lbzip` (REQ-02-093, 094, 095 i REQ-07-092) czeka na pliki przykładowe
użytkownika (clean-room, REQ-00-017).
