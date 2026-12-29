# Procedury ręczne GUI — etap M5

Okna weryfikowane ręcznie (`verify: manual`). Zachowanie sprawdzają też testy E2E w `web/e2e/camera.spec.ts` i `web/e2e/pnc.spec.ts`. Zrzuty (2026-12-29) robi `web/e2e/procedures-m5.spec.ts`; z katalogu `web/`, po `cargo build -p bc-cli` i `npm run build`:

```bash
BC_SCREENSHOTS=1 PW_CHANNEL=msedge npx playwright test procedures-m5
```

Obraz „kamery” na zrzutach jest rysowany w teście. To nie są zdjęcia, więc podane na nich błędy w pikselach i milimetrach nie mówią nic o dokładności prawdziwej kamery.

## REQ-03-045 — okno Kamera

Obejmuje też REQ-12-001, REQ-12-002, REQ-12-003 i REQ-12-004 (źródła), REQ-12-011 (kilka kamer), REQ-12-012, REQ-12-013 i REQ-12-014 (obiektyw), REQ-12-015 i REQ-12-016 (wyrównanie), REQ-12-018, REQ-12-019 i REQ-12-022 (regulacje, presety, zdjęcia).

1. Na pasku głównym wybierz „Kamera”, potem „Nowa kamera”. Podaj nazwę i rodzaj: USB, strumień MJPEG, zdjęcie HTTP, RTSP albo plik. Wybierz „Dodaj kamerę”. Obraz pojawia się pośrodku.
2. Zakładka „Obraz”: ustaw ekspozycję, balans bieli i ostrość, a potem zapisz je jako preset. „Zapisz zdjęcie…” zapisuje obraz z kamery, a „Zapisz wyprostowane…” obraz po kalibracji.
3. Zakładka „Obiektyw”: wybierz „Narysuj wzorzec”, wydrukuj go i przyklej do sztywnej płytki. Zrób 8–12 zdjęć w różnych miejscach kadru i pod różnymi kątami, potem wybierz „Policz”. Okno podaje ocenę, błąd, pokrycie kadru i pochylenie wzorca.
4. Zakładka „Stół”: wybierz „Narysuj arkusz”, wypal go na kartonie i zostaw karton na miejscu. Wybierz „Wyrównaj automatycznie”. Gdy znaczniki są nieczytelne, wybierz „Wskaż krzyżyki…” i kliknij co najmniej 4 krzyżyki. Okno podaje błąd w mm.
5. Przy dwóch i więcej kamerach „Wszystkie naraz” pokazuje ich obrazy obok siebie. Ustawienia po prawej dotyczą kamery zaznaczonej na liście.

| Stan | Zrzut |
|---|---|
| nowa kamera USB | ![źródło](img/m5/source.png) |
| regulacje i presety | ![obraz](img/m5/picture.png) |
| wersja angielska | ![picture](img/m5/picture-en.png) |
| kalibracja obiektywu z oceną | ![obiektyw](img/m5/lens.png) |
| arkusz wyrównania w projekcie | ![arkusz](img/m5/sheet.png) |
| wyrównanie znacznikami | ![stół](img/m5/align.png) |
| wskazywanie krzyżyków | ![krzyżyki](img/m5/align-clicks.png) |
| dwie kamery obok siebie | ![mozaika](img/m5/mosaic.png) |

## REQ-03-005, REQ-12-020, REQ-12-021, REQ-12-023 — nakładka

1. W oknie Kamera otwórz zakładkę „Nakładka”, podaj grubość materiału i wybierz „Aktualizuj nakładkę”. To samo robi przycisk na pasku głównym.
2. Obraz stołu leży pod siatką i projektem. Krzyżyki z arkusza wypadają w miejscach, w których były narysowane.
3. „Krycie” i „Rozmycie” zmieniają wygląd, „Pokazuj nakładkę” ją chowa, „Zapisz tło…” zapisuje do PNG, a „Usuń nakładkę” usuwa.

| Stan | Zrzut |
|---|---|
| ustawienia nakładki | ![nakładka](img/m5/overlay.png) |
| obraz stołu pod nowym projektem | ![kanwa](img/m5/overlay-canvas.png) |

Wynik (2026-12-29): **zgodne** na obrazach wygenerowanych. Zrzuty obejrzano. Przegląd wykrył dwie usterki, poprawione przed zatwierdzeniem: wskazane krzyżyki były prawie niewidoczne, a przy „Wszystkie naraz” nie było wiadomo, której kamery dotyczą ustawienia.

## REQ-11-012 — okno Print & Cut

Obejmuje też REQ-11-013 (3 i 4 znaczniki), REQ-11-014 (kamera), REQ-11-015 (czerwony punkt) i REQ-12-025 (rozpoznawanie znaczników).

1. Na pasku głównym wybierz „Print & Cut”, a potem „Dodaj znaczniki”. Znaczniki pojawiają się wokół projektu. „Zapisz do druku…” zapisuje je do SVG w skali 1:1.
2. Wydrukuj grafikę ze znacznikami w skali 100% i połóż arkusz na stole.
3. Zmierz znaczniki. Głowicą: „Jedź”, popraw strzałkami, „Tu jest”. Czerwonym punktem: „Jedź punktem”, popraw, „Tu świeci”. Kamerą: „Znajdź kamerą”.
4. Wybierz „Zastosuj”. Okno podaje obrót, przesunięcie, skalę, skos i błąd w mm.
5. Zamknij okno. Na kanwie jest pasek z informacją o korekcie i różowy obrys w miejscu, w którym pójdzie laser. „Wyłącz” przywraca położenie z projektu.

| Stan | Zrzut |
|---|---|
| znaczniki znalezione kamerą i czynna korekta | ![print & cut](img/m5/pnc.png) |
| wersja angielska | ![print & cut, angielski](img/m5/pnc-en.png) |
| kanwa: wydruk na nakładce i różowy obrys zadania | ![kanwa](img/m5/pnc-canvas.png) |

## REQ-12-024 i REQ-12-026 — okno Materiał

1. Na pasku głównym wybierz „Materiał”, a potem „Zrób zdjęcie i znajdź”. Rysunek pokazuje arkusz, wycięte miejsca i projekt.
2. Obiekty poza arkuszem albo na wyciętym miejscu są czerwone, a okno podaje ich liczbę.
3. Wybierz „Zapamiętaj arkusz”, przesuń i obróć materiał, potem wybierz „Dopasuj teraz”. Projekt na rysunku leży na arkuszu tak samo jak przedtem.
4. „Śledź arkusz na bieżąco” powtarza dopasowanie, dopóki okno jest otwarte.
5. „Zero projektu w rogu arkusza” ustawia punkt 0, 0 projektu w lewym dolnym rogu arkusza prostokątnego.

| Stan | Zrzut |
|---|---|
| resztka z wyciętym miejscem i obiekt, który w nie wchodzi | ![materiał](img/m5/stock.png) |
| zadanie dopasowane do obróconego arkusza | ![dopasowanie](img/m5/stock-follow.png) |

## REQ-12-017 — kamera na głowicy

1. W oknie Kamera zaznacz „Kamera na głowicy”, zapisz i wyrównaj kamerę do stołu.
2. Zakładka „Nakładka”: usuń przeszkody ze stołu i wybierz „Skanuj cały stół”. Głowica jedzie po kolejnych pozycjach, a okno liczy zdjęcia. „Przerwij skanowanie” zatrzymuje ruch.
3. Pod projektem pojawia się obraz całego stołu.

| Stan | Zrzut |
|---|---|
| obraz złożony na emulatorze maszyny | ![skanowanie](img/m5/scan.png) |

Wynik (2026-12-29): **zgodne** na emulatorze GRBL i obrazach wygenerowanych. Zrzuty obejrzano. Przegląd wykrył usterki poprawione przed zatwierdzeniem: wynik korekty był poza widoczną częścią okna, przesunięcie dotyczyło punktu 0, 0 zamiast środka projektu, a program nie korzystał z wyciętych miejsc przy wyborze obrotu.

## Do sprawdzenia na prawdziwej kamerze

Te kroki wykonuje zleceniodawca. Do tego czasu REQ-12-001, 002, 015, 017, 018, 024 i 026 mają status `done`, a nie `verified`.

| Krok | Oczekiwany wynik | Wynik |
|---|---|---|
| Kamera USB: dodaj ją i obejrzyj obraz | jest na liście, obraz jest na żywo | — |
| Zamknij okno Kamera i poczekaj 10 s | lampka kamery gaśnie | — |
| Odłącz kamerę przy otwartym oknie i podłącz ją ponownie | okno podaje błąd, a potem obraz wraca | — |
| Wyłącz „Automatycznie” przy ekspozycji, przesuń suwak, zapisz i zastosuj preset | jasność obrazu się zmienia, preset ją przywraca | — |
| Skalibruj obiektyw wydrukowanym wzorcem | ocena „Dobra kalibracja” | — |
| Wypal arkusz wyrównania i wyrównaj kamerę | okno podaje błąd w mm | — |
| Połóż materiał, zaktualizuj nakładkę, narysuj kształt na jego krawędzi i uruchom ramkę | ramka idzie po krawędzi; zapisz odchyłkę w mm | — |
| Kamera sieciowa, jeśli jest: MJPEG, HTTP albo RTSP | obraz jest na żywo | — |
| Wydrukuj projekt z 4 znacznikami, połóż krzywo, znajdź znaczniki kamerą i uruchom ramkę | ramka idzie po wydruku; zapisz odchyłkę w mm | — |
| To samo głowicą albo czerwonym punktem | jak wyżej | — |
| Połóż resztkę materiału i wybierz „Zrób zdjęcie i znajdź” | obrys i wycięte miejsca zgadzają się z arkuszem | — |
| Zapamiętaj arkusz, obróć go o około 10° i wybierz „Dopasuj teraz” | ramka leży na arkuszu tak samo jak przedtem; zapisz odchyłkę w mm | — |
| Kamera na głowicy, jeśli jest: przeskanuj stół | na łączeniach zdjęć nie widać przesunięć | — |

Przy wypalaniu i ramce obowiązują zwykłe zasady: okulary dobrane do lasera, wentylacja i człowiek przy maszynie przez cały czas.
