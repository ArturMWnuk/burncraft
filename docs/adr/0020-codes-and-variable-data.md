# ADR 0020 — Kody i dane zmienne

- Status: przyjęty
- Data: 2026-12-28
- Dotyczy: M4.5; REQ-02-015, 016; REQ-04-010; REQ-05-026…058; REQ-15-034, 091
- Powiązane: [0017](0017-images.md) (obrazy), [0019](0019-text.md) (tekst)

## 1. Generatory w `bc-codes`

Osobna skrzynka bez zależności od dokumentu. Kod przechodzi trzy kroki:

1. `encode` — treść → paski albo macierz modułów (dla MaxiCode: sześciokąty i pierścienie).
2. inwersja — zamiana modułów wypalanych na niewypalane, razem z cichą strefą.
3. `outline` — kontury w mm z kompensacją wypalenia.

Kodery są własne. Z zewnątrz pochodzą tylko tablice: wzory PDF417 i siatka MaxiCode (rxing/ZXing,
Apache-2.0) oraz znaczniki AprilTag i ArUco (OpenCV, Apache-2.0). Tablice wyciąga
`tools/codes/gen_tables.py`; licencje są w `THIRD_PARTY.md`. Słownika ArUco MIP 36h12 nie bierzemy:
pochodzi z biblioteki na GPL.

## 2. Obiekt `code`

`Kind::Code { spec, d }`: opis i gotowe kontury, tak samo jak tekst (ADR 0019 §1). Układ lokalny:
(0, 0) to lewy dolny róg **razem z cichą strefą**. Dzięki temu położenie obiektu pokazuje miejsce,
którego kod naprawdę potrzebuje.

- **Moduł** (mm) — szerokość najwęższego paska albo bok kwadratu.
- **Cicha strefa** (moduły) — domyślnie wymagana przez dany kod.
- **Inwersja** — laser wypala tło i cichą strefę, a ciemne moduły zostawia. Dla materiałów, które
  po wypaleniu jaśnieją (anodowane aluminium). W kodach 1D tło wychodzi też nad i pod paski.
- **Kompensacja** (mm) — każda krawędź wypalanego pola cofa się o tę wartość, bo plamka poszerza
  wypalony ślad. Musi być mniejsza niż pół modułu.

Moduły stykające się tylko rogiem mają osobne kontury, więc kompensacja ich nie skleja.

Cyfry kontrolne EAN i UPC są dopisywane, gdy ich brak, i sprawdzane, gdy są. GS1 zapisuje się z
nawiasami: `(01)05901234123457(10)A1`; program sprawdza długości i cyfry kontrolne i sam wstawia FNC1.
Znaki spoza ASCII idą jako UTF-8 z oznaczeniem ECI; MaxiCode przyjmuje tylko Latin-1. MaxiCode
powstaje w trybach 4 i 5 (dowolna treść); tryby 2 i 3 dla przewoźników nie są obsługiwane.

## 3. Dane zmienne

Dokument (schemat 10) ma `data`: numer bieżącego rekordu, pola i źródła.

- **Pole** — numer seryjny (start, krok, koniec, cyfry, podstawa 10/16/36, zawijanie) albo data
  (format `strftime`, przesunięcie w dniach i miesiącach).
- **Źródło** — tabela z CSV albo XLSX. Wiersze są zapisane w projekcie, więc projekt otwiera się bez
  plików; `data.source_reload` czyta je ponownie. Puste wiersze są pomijane.

Wartości wstawia się w nawiasach klamrowych: `{numer}`, `{Nazwisko}`, `{klienci.Nazwisko}`; `{{` i `}}`
to zwykłe nawiasy. Działa to tylko w obiektach z powiązaniem (`Object.data`), więc zwykły tekst
z nawiasami się nie zmienia. Powiązanie może mieć:

- **przesunięcie rekordu** — arkusz z dziesięcioma sztukami to kopie z przesunięciem 0–9;
- **pomijanie pustych linii** tekstu, gdy pole nie ma wartości;
- **obraz** — grupa, której zawartość wczytuje się ze ścieżki podanej w danych (obraz albo SVG),
  wpisana proporcjonalnie w ramkę. Ścieżka względna liczy się od folderu pliku danych. Ścieżki
  sieciowe `\\serwer\…` są odrzucane: otwarcie cudzego projektu nie może wywołać połączenia.

Obiekt za końcem danych jest pusty. Pole nieznane, zła treść kodu albo brak pliku to **problem**:
widać go w `data.info`, a `job.start` i eksport odmawiają pracy, żeby nie wypalić napisu `{numer}`.
Odmawiają też wtedy, gdy dane się skończyły.

## 4. Przyrost po zadaniu

`job.start` zapamiętuje numer zadania i o ile przesunąć rekord. Przesunięcie następuje dopiero, gdy
sterownik zgłosi stan `done`; zatrzymanie i błąd zostawiają numer bez zmian. Sprawdzenie odbywa się
na początku każdego polecenia, więc działa też bez okna i w innej zakładce, a okno pyta o stan
zadania samo. Zmiana jest krokiem historii.

Przesunięcie domyślne to liczba rekordów na arkuszu. `repeat` i kolejka są odrzucane przy włączonym
przyroście: wypaliłyby kilka razy ten sam numer.

Daty są liczone ponownie przy starcie zadania i eksporcie.

## 5. Weryfikacja

Test renderuje gotowe kontury i czyta obraz dekoderem rxing (tylko zależność testowa): każdy kod
normalnie, po inwersji i po kompensacji z symulowanym poszerzeniem śladu. rxing nie czyta znaczników
AprilTag i ArUco, więc `tools/codes/check_markers.py` sprawdza je detektorem OpenCV, a testy w CI
pilnują wzorów niezależnie znanych. Próba na prawdziwym laserze należy do użytkownika.
