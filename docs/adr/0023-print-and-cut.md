# ADR 0023 — print & cut i materiał na stole

- Status: przyjęty
- Data: 2026-12-29
- Dotyczy: M5.2; REQ-11-012…015; REQ-12-017, 024…026; REQ-15-077
- Powiązane: [0005](0005-mcp-security.md) (bezpieczeństwo MCP), [0020](0020-codes-and-variable-data.md) (znaczniki), [0022](0022-cameras.md) (kamery)

## 1. Korekta nie zmienia projektu

Print & cut i dopasowanie do materiału dają ten sam wynik: jedno przekształcenie, które planer nakłada
na całe zadanie (`PlanOptions::transform`). Ramka, podgląd, szacowanie, eksport i wypalanie biorą plan
z jednego miejsca, więc wszędzie jest ta sama geometria. Kerf, mostki i odstęp linii liczą się po
korekcie, w milimetrach na stole.

Alternatywą było przesuwanie obiektów w projekcie. Odpada, bo każdy kolejny arkusz psułby projekt
i dokładałby krok do historii.

Korekta i pomiary są w sesji zakładki. Nie trafiają do pliku `.bcraft`, bo dotyczą arkusza, który
właśnie leży na stole. Nowy projekt zaczyna bez korekty.

**Bezpieczeństwo.** Czynną korektę widać stale na kanwie: jest pasek z przyciskiem „Wyłącz” i różowy
obrys w miejscu, w którym pójdzie laser. Zadanie niesie ostrzeżenie `position_correction`. Korekta
wymaga startu od współrzędnych bezwzględnych. Przy innym starcie plan zwraca błąd zamiast zadania
w złym miejscu.

## 2. Znaczniki

Znacznikiem jest dowolny obiekt z tagiem `print-cut`; liczy się jego środek. `pnc.marks_add` rysuje
2–4 znaczniki: AprilTag z numerem, krzyżyk albo kropkę. Znaczniki są obiektami pomocniczymi, więc
laser ich nie wypala. `pnc.marks_save` zapisuje je do SVG w skali 1:1.

Położenie znacznika na stole można zmierzyć na cztery sposoby: głowicą, czerwonym punktem (głowica
i przesunięcie z profilu), współrzędnymi albo kamerą.

Kamera rozpoznaje AprilTag i ArUco po numerze. Krzyżyki i kropki nie mają numerów, więc program szuka
takiego przyporządkowania, przy którym odległości między nimi się zgadzają. Cztery rogi prostokąta
pasują też po obrocie o 180°. Program przyjmuje wtedy najmniejszy obrót i mówi o tym.

## 3. Model

| Znaczniki | Model | Błąd |
|---|---|---|
| 2 | obrót i przesunięcie | różnica odległości |
| 3 | obrót, przesunięcie, skala obu osi, skos | nieznany: dopasowanie jest dokładne |
| 4 | jak wyżej, najmniejsze kwadraty | średni i największy, w mm |

Model można wymusić. Odbicie lustrzane, punkty na jednej prostej, skala poza 0,8–1,25 i skos ponad 15°
są odrzucane, bo to pomyłka w kolejności znaczników, a nie zniekształcenie wydruku. Program ostrzega
przy błędzie ponad 0,5 mm, skali różnej o ponad 2% i skosie ponad 1°.

Progi są przyjęte, a nie zmierzone na prawdziwych wydrukach.

## 4. Arkusz i resztki

Obrys powstaje z obrazu stołu w mm. Program liczy odległość barwy każdego punktu od barwy stołu, dzieli
wynik progiem Otsu i prowadzi granicę z interpolacją między pikselami. Barwę stołu bierze z brzegu obrazu
albo z zapamiętanego obrazu pustego stołu. Dziury w arkuszu to wcześniej wycięte miejsca. Gdy różnica barw
jest za mała, wynikiem jest błąd, a nie zgadywany obrys.

Śledzenie porównuje obrys z zapamiętanym: 72 kąty startowe, potem dopasowanie najbliższych punktów. Średnia
odległość ponad 2 mm oznacza inny kawałek i błąd. Prostokąt pasuje też po obrocie o 180°.
Rozstrzygają wtedy wycięte miejsca, a bez nich najmniejszy obrót i komunikat w oknie. Arkusz ucięty brzegiem obrazu nie ustawia korekty.
Gdy stół jest zasłonięty, zostaje ostatnia korekta.

Bez zapamiętanego arkusza można dopasować zero projektu do lewego dolnego rogu arkusza prostokątnego.

Ograniczenia: przezroczysty materiał, materiał w kolorze stołu i cienie na grubym materiale.

## 5. Kamera na głowicy

Kamera oznaczona „na głowicy” pamięta pozycję głowicy z chwili wyrównania. Każde następne zdjęcie jest
przesuwane o tyle, o ile przesunęła się głowica. Rdzeń podaje pozycje do zdjęć, a okno wykonuje przejazdy
poleceniami ruchu, więc skanowanie da się przerwać, a agent nie rusza maszyną bez uprawnień do ruchu.
Głowica musi stać podczas zdjęcia. Zdjęcia są łączone z płynnym przejściem na zakładkach.

## 6. Agent

`detect_material_outline` to skrót do `stock.detect` (poziom `read`). Pomiar i korekta mają poziom `design`,
jak edycja projektu. Ruch (`pnc.go`, `pnc.pointer`) ma poziom `motion`. Wypalanie nadal wymaga człowieka.
