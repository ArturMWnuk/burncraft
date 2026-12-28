# Procedury ręczne GUI — etap M4

Okna weryfikowane ręcznie (`verify: manual`). Zachowanie sprawdzają też testy E2E w `web/e2e/materials.spec.ts`, `web/e2e/text.spec.ts` i `web/e2e/library.spec.ts`. Zrzuty (2026-12-28) robi `web/e2e/procedures-m4.spec.ts`; z katalogu `web/`, po `cargo build -p bc-cli` i `npm run build`:

```bash
BC_SCREENSHOTS=1 PW_CHANNEL=msedge npx playwright test procedures-m4
```

Liczby na zrzutach są wymyślone. Nie są to ustawienia do żadnego materiału.

## REQ-03-043 — okno Biblioteka materiałów

Procedura:

1. Na pasku głównym wybierz „Biblioteka materiałów”. Przy pierwszym uruchomieniu okno mówi, że biblioteka jest pusta i skąd wziąć wpisy.
2. „Nowy wpis” otwiera formularz z ustawieniami warstwy. Po zapisie wpis pojawia się w drzewie materiał → grubość → operacja.
3. Wpis pokazuje ustawienia, urządzenie, typ lasera, ogniskową, notatkę i zdjęcia. „Zastosuj” przepisuje ustawienia do wybranej warstwy.
4. „Połącz z plikiem…” najpierw pokazuje liczbę nowych i różniących się wpisów, a zapisuje dopiero po „Połącz”.
5. To samo okno otwiera grupa „Materiał” w ustawieniach warstwy.

| Stan | Zrzut |
|---|---|
| drzewo i szczegóły wpisu | ![biblioteka](img/m4/library.png) |
| edycja wpisu | ![edycja](img/m4/library-edit.png) |
| wersja angielska | ![library](img/m4/library-en.png) |
| wybór materiału w ustawieniach warstwy | ![warstwa](img/m4/layer-material.png) |

Wynik (2026-12-28): **zgodne**. Zrzuty obejrzano. Podczas przeglądu poszerzono listy wyboru, które ucinały tekst.

## Okno Test materiałowy (ilustracja do REQ-07-094…103)

Te wymagania mają testy automatyczne. Zrzuty pokazują okno i narysowane płytki.

| Test | Okno | Płytka |
|---|---|---|
| siatka | ![siatka](img/m4/test-grid.png) | ![płytka](img/m4/plate-grid.png) |
| odstęp linii | ![odstęp](img/m4/test-interval.png) | ![płytka](img/m4/plate-interval.png) |
| scan offset | ![scan offset](img/m4/test-scan_offset.png) | ![płytka](img/m4/plate-scan_offset.png) |
| ostrość, pochylony materiał | ![ostrość](img/m4/test-focus.png) | ![płytka](img/m4/plate-focus.png) |
| kerf | ![kerf](img/m4/test-kerf.png) | ![płytka](img/m4/plate-kerf.png) |

Przegląd zrzutów wykrył dwie usterki, poprawione przed zatwierdzeniem: tytuł osi pionowej dotykał liczb, a w teście kerfu obrys był cięty przed paskami.

**Niesprawdzone:** jakość wypalenia płytek na prawdziwym laserze i materiale.

## Okno Obraz (ilustracja do REQ-06-042 i REQ-02-017)

Te wymagania mają testy automatyczne (`web/e2e/images.spec.ts`). Zdjęcie na zrzutach to kula wyliczona w teście.

| Widok | Zrzut |
|---|---|
| punkty lasera 1:1 | ![obraz](img/m4/image.png) |
| cały obraz, tryb Jarvis | ![całość](img/m4/image-whole.png) |
| powiększenie 8:1 ze śladem plamki 0,15 mm | ![plamka](img/m4/image-spot.png) |
| wersja angielska | ![image](img/m4/image-en.png) |
| obraz z maską na obszarze roboczym | ![maska](img/m4/image-canvas.png) |
| ten sam obraz w podglądzie zadania | ![zadanie](img/m4/image-job.png) |

Przegląd zrzutów wykrył trzy usterki, poprawione przed zatwierdzeniem: ślad plamki był włączony od razu i bez wyjaśnienia, więc obraz wyglądał na za ciemny; pole DPI ucinało tekst; odrzucona wartość zostawała w polu bez komunikatu.

**Niesprawdzone:** jakość wypalenia zdjęcia na prawdziwym laserze i materiale.

## Krzywe, trasowanie i symulacja (ilustracja do REQ-06-023, REQ-06-033 i REQ-09-007)

Te wymagania mają testy automatyczne (`web/e2e/advanced.spec.ts`).

| Widok | Zrzut |
|---|---|
| Halftone z krzywą tonalną | ![krzywa](img/m4/image-curve.png) |
| trasowanie, obrys | ![trasowanie](img/m4/trace.png) |
| trasowanie, wersja angielska | ![trace](img/m4/trace-en.png) |
| symulacja wypalenia | ![symulacja](img/m4/burn.png) |

Przegląd zrzutów wykrył cztery usterki, poprawione przed zatwierdzeniem: tryb Szkic zaczerniał całe czarne pola zamiast samych krawędzi, trasowane koło miało załamanie w miejscu łączenia, pola liczb pokazywały kropkę zamiast przecinka, a w symulacji działały przyciski toru, które niczego w niej nie zmieniały.

**Niesprawdzone:** zgodność symulacji z wypaleniem na prawdziwym laserze i materiale.

## REQ-03-050 — okno Menedżer fontów

Procedura:

1. Na pasku głównym wybierz „Menedżer fontów”. Lista pokazuje rodziny z próbką pisma.
2. „Szukaj” zawęża listę, „Pokaż” wybiera ulubione, ostatnio użyte, jednokreskowe, ukryte albo jedną kategorię. „Próbka” zmienia tekst próbki.
3. Gwiazdka dodaje font do ulubionych, „Ukryj” usuwa go z listy, a „Kategorie” przyjmuje nazwy po przecinku.
4. „Użyj” ustawia font w zaznaczonym tekście i w nowych tekstach.
5. „Dodaj folder…” dołącza folder z plikami TTF, OTF, SHX i SVG. Pliki, których nie da się odczytać, są wymienione z powodem.
6. „Osadź” zapisuje w projekcie fonty użyte w tekstach i wymienia te, których licencja na to nie pozwala.

| Stan | Zrzut |
|---|---|
| wyszukane fonty i wybrany font | ![menedżer](img/m4/fonts.png) |
| wersja angielska | ![fonts](img/m4/fonts-en.png) |

Ścieżkę folderu na zrzutach podmieniono na przykładową.

Wynik (2026-12-28): **zgodne**. Zrzuty obejrzano. Kroki 3, 5 i 6 potwierdza też test `req_03_050_font_manager` i testy poleceń `font.*`. Przegląd wykrył usterkę, poprawioną przed zatwierdzeniem: po wyszukaniu fontu próbki pojawiały się z opóźnieniem, bo program najpierw kończył rysować poprzednią listę.

## Okno Tekst i pisanie na obszarze roboczym (ilustracja do REQ-05-012, REQ-05-013 i REQ-04-079)

Te wymagania mają testy automatyczne (`web/e2e/text.spec.ts`).

| Widok | Zrzut |
|---|---|
| tekst na okręgu w oknie „Tekst” | ![tekst](img/m4/text.png) |
| wersja angielska | ![text](img/m4/text-en.png) |
| tekst na okręgu, wypaczony w łuk i w trakcie pisania | ![kanwa](img/m4/text-canvas.png) |

Przegląd zrzutów wykrył usterkę, poprawioną przed zatwierdzeniem: tekst dłuższy niż zamknięta ścieżka zachodził na własny początek bez ostrzeżenia.

**Niesprawdzone:** wypalenie tekstu na prawdziwym laserze i materiale.

## Okna Kod i Dane zmienne (ilustracja do REQ-04-010, REQ-05-026…036)

Te wymagania mają testy automatyczne (`web/e2e/codes.spec.ts`, testy poleceń i `crates/bc-codes/tests/decode.rs`).

| Widok | Zrzut |
|---|---|
| kod QR z polem numeru | ![kod](img/m4/code.png) |
| wersja angielska | ![code](img/m4/code-en.png) |
| dane zmienne: pola, plik CSV, obiekty | ![dane](img/m4/data.png) |
| wersja angielska | ![data](img/m4/data-en.png) |
| arkusz ze scalonymi rekordami | ![arkusz](img/m4/data-sheet.png) |

Przegląd zrzutów wykrył cztery usterki, poprawione przed zatwierdzeniem: podpowiedzi pokazywały nawiasy z cudzysłowami, rozmiar i treść kodu znikały po przerysowaniu okna, opis przyrostu był ucięty, a formularz nowego pola podsuwał nazwę istniejącego, więc „Zapisz pole” mogło nadpisać numerację.

**Niesprawdzone:** odczyt kodu wypalonego na prawdziwym materiale.

## REQ-03-044 — okno Biblioteka grafik

1. Zaznacz obiekty na kanwie i na pasku głównym wybierz „Biblioteka grafik”.
2. W „Zapisz zaznaczenie” wpisz nazwę i kategorię, np. `Zwierzęta/Koty`, i wybierz „Zapisz w bibliotece”. Grafika pojawia się na liście z miniaturą. Ta sama nazwa wywołuje pytanie o zastąpienie.
3. „Dodaj plik…” kopiuje plik do biblioteki. „Dołącz folder…” pokazuje grafiki z własnego folderu; tych plików okno nie zmienia.
4. Lista po lewej wybiera folder i kategorię, a „Szukaj grafiki” działa też bez polskich znaków.
5. Wybierz grafikę, wpisz szerokość albo zostaw „z pliku” i wybierz „Wstaw”. Grafika trafia na środek obszaru roboczego.
6. „Zmień” zapisuje nową nazwę i kategorię, a „Usuń” po potwierdzeniu przenosi plik do `graphics-deleted`.

| Stan | Zrzut |
|---|---|
| kategorie, miniatury i wybrana grafika | ![biblioteka](img/m4/art-library.png) |
| wersja angielska | ![library](img/m4/art-library-en.png) |
| grafika wstawiona do projektu | ![kanwa](img/m4/art-library-canvas.png) |

Wynik (2026-12-28): **zgodne**. Zrzuty obejrzano. Kroki 2–6 potwierdzają też testy `req_03_044_*`. Przegląd wykrył usterkę, poprawioną przed zatwierdzeniem: miniatury pokazywały cały obszar roboczy, a grafika była w nich mała.

## Mapa głębi, tło i wspólna biblioteka (ilustracja do REQ-02-022, REQ-06-013…015, REQ-06-031, REQ-07-093)

Te wymagania mają testy automatyczne (`web/e2e/library.spec.ts`, testy poleceń, `crates/bc-plan/tests/image.rs`, `crates/bc-materials/tests/remote.rs`).

| Widok | Zrzut |
|---|---|
| mapa głębi z podglądem reliefu | ![relief](img/m4/depth.png) |
| wersja angielska | ![depth](img/m4/depth-en.png) |
| obraz przed usunięciem tła | ![przed](img/m4/background-before.png) |
| obraz po usunięciu tła | ![po](img/m4/background.png) |
| wspólna biblioteka materiałów | ![wspólna](img/m4/materials-shared.png) |
| wersja angielska | ![shared](img/m4/materials-shared-en.png) |

**Niesprawdzone:** relief wypalony na prawdziwym materiale, usuwanie tła na większym zbiorze zdjęć, serwer HTTP i serwer Git poza tym komputerem.
