# ADR 0022 — kamery i nakładka

- Status: przyjęty
- Data: 2026-12-29
- Dotyczy: M5.1; REQ-03-005, 045; REQ-12-001…004, 011…016, 018…023; REQ-15-075, 076
- Powiązane: [0005](0005-mcp-security.md) (bezpieczeństwo MCP), [0007](0007-gui-architecture.md) (okno), [0020](0020-codes-and-variable-data.md) (znaczniki)

## 1. Źródła obrazu

| Źródło | Jak działa |
|---|---|
| USB | `nokhwa` 0.10: Media Foundation, V4L2, AVFoundation (zgoda zleceniodawcy 2026-12-29) |
| MJPEG, HTTP | `ureq`, już używany przez bibliotekę materiałów |
| RTSP | program `ffmpeg` użytkownika, uruchamiany jako osobny proces; BurnCraft go nie dołącza (decyzja 2026-12-29) |
| plik | zdjęcie z dysku, np. zrobione telefonem; czytane od nowa przy każdej prośbie |

`nokhwa` w Windows nie przełącza regulacji z automatycznej na ręczną, więc regulacje w Windows
ustawia własny kod przez Media Foundation.

Kamery wbudowane xTool, Thunder, WeCreat, Gweike i Omtech są pominięte (DEV-012). Jeśli taka kamera
zgłasza się jako zwykła kamera USB albo ma adres HTTP, można ją dodać ręcznie.

## 2. Wątki i ustawienia

Każda używana kamera ma jeden wątek z ostatnią klatką. Zdjęcie jest zawsze zrobione po prośbie o nie.
Kamera zamyka się sama po 10 s bez próśb, więc nie świeci bez potrzeby.

Ustawienia są w `cameras.json` w katalogu preferencji: źródło, regulacje, presety, kalibracja,
wyrównanie i ostatni arkusz. Kamera może należeć do jednego profilu urządzenia. Projekt `.bcraft` nie
zawiera niczego o kamerach.

## 3. Obiektyw

Dwa modele: zwykły (dwa współczynniki promieniowe i dwa styczne) i rybie oko (cztery współczynniki
kąta). Bez wskazania program liczy oba i wybiera lepszy. Wzorcem jest szachownica, kropki albo siatka
AprilTag 36h11; każdy można narysować w projekcie.

Kalibracja ma metodę Zhanga na start i dopasowanie najmniejszych kwadratów na końcu. Wynik zawiera błąd
w pikselach, pokrycie kadru, pochylenie wzorca i ocenę. Mały błąd nie wystarcza do oceny „dobra”: zdjęcia
z jednego miejsca dają mały błąd i złą kalibrację, więc liczy się też pokrycie i pochylenie.

Wykrywanie wzorców i obliczenia są własne. Gotowe biblioteki wymagają nowszego Rusta albo kodu C.

## 4. Wyrównanie do stołu

Arkusz ma 9 krzyżyków i 5 znaczników AprilTag. Jego położenie jest zapamiętane przy rysowaniu. Po
wypaleniu są dwie drogi: rozpoznanie znaczników albo kliknięcie co najmniej 4 krzyżyków na zdjęciu.
Program może też użyć znaczników narysowanych w bieżącym projekcie; numer użyty dwa razy jest pomijany.

- Przy 5 i więcej punktach program podaje błąd w mm. Przy 4 mówi, że błędu nie da się zmierzyć.
- Nowa kalibracja obiektywu unieważnia wyrównanie, bo jest ono zapisane w układzie poprzedniej.
- Znając obiektyw, program poprawia obraz o wysokość materiału podaną w mm.

## 5. Nakładka

Obraz stołu powstaje w skali stałej, z dłuższym bokiem 2048 px, i leży pod siatką i projektem. Kilka
kamer jest składanych w jeden obraz, a w miejscach wspólnych waga maleje ku brzegom kadru. Miejsca poza
kadrem są przezroczyste. Nakładka nie jest częścią projektu ani historii cofania.

Podane w oknie błędy dotyczą punktów arkusza. Na materiale o innej wysokości i między punktami błąd
może być większy, więc o dokładnym położeniu decyduje ramka lasera, a nie obraz.

## 6. Kamera a reszta programu

Kamera może otwierać się kilka sekund albo nie odpowiadać. Host robi zdjęcie przed zajęciem
rdzenia i przekazuje poleceniu gotowy wynik albo błąd. Wynik jest jednorazowy i ważny 1,5 s, więc następne
polecenie robi nowe zdjęcie. Podgląd na żywo idzie poza kolejką poleceń okna. Test sprawdza to na
serwerze, który przyjmuje połączenie i milczy.

Wyjątkiem jest `batch`: jego kroki robią zdjęcia po kolei, już w rdzeniu, bo zdjęcie ma pokazywać stan po
poprzednich krokach. Milcząca kamera może tam wstrzymać program na 8 s.

## 7. Prywatność i uprawnienia

- Obraz nie opuszcza komputera. Widzi go okno i klient MCP, który poprosi o `camera_capture`; dalej
  odpowiada za niego ten klient.
- Agent może robić zdjęcia i odświeżać nakładkę. Nie może dodawać ani usuwać kamer, liczyć kalibracji
  ani wyrównywać (poziom `config` jest w MCP zawsze odrzucany), więc nie skieruje programu na obcy adres.
- Adres z hasłem jest odrzucany. Hasło podaje zmienna środowiskowa, a ustawienia pamiętają tylko jej nazwę.
- Hasło RTSP trafia do `ffmpeg` w argumentach, więc widzą je inne programy tego samego użytkownika.
  Logowanie HTTP bez `https` idzie siecią bez szyfrowania.
- Dane z sieci mają limit 64 MB na obraz i 16 384 px na bok, a rozbiór strumienia jest w fuzzingu.

## 8. Czego nie sprawdzono

- Kamery USB na sprzęcie, w tym własnego kodu regulacji w Windows, oraz kodu dla Linuksa i macOS.
- RTSP z prawdziwą kamerą: testy używają zastępczego programu zamiast `ffmpeg`.
- Wyrównania na wypalonym arkuszu. Dokładność zmierzono na obrazach wygenerowanych ze znanym
  zniekształceniem, a nie na zdjęciach.
