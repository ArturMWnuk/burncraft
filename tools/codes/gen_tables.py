"""Tablice dla bc-codes z plików źródłowych na licencji Apache-2.0 (ADR 0020 §1).

python -I tools/codes/gen_tables.py <katalog rxing-0.9.4> <katalog z plikami słowników OpenCV 4.10>
"""

import re
import sys
from pathlib import Path

OUT = Path(__file__).resolve().parents[2] / "crates" / "bc-codes" / "data"


def body(text, name):
    """Zawartość nawiasów tablicy `name`."""
    at = text.index(name)
    i = text.index("=", at)
    i = min(k for k in (text.find("[", i), text.find("{", i)) if k > 0)
    opening, closing = text[i], {"[": "]", "{": "}"}[text[i]]
    depth = 0
    for k in range(i, len(text)):
        depth += (text[k] == opening) - (text[k] == closing)
        if depth == 0:
            return text[i : k + 1]
    raise SystemExit(f"{name}: brak końca tablicy")


def write(name, header, lines):
    OUT.mkdir(parents=True, exist_ok=True)
    text = "".join(f"# {h}\n" for h in header) + "".join(f"{x}\n" for x in lines)
    (OUT / name).write_bytes(text.encode("utf-8"))
    print(name, len(text))


def pdf417(root):
    text = (root / "src/pdf417/encoder/pdf_417.rs").read_text(encoding="utf-8")
    words = re.findall(r"0x([0-9a-fA-F]+)", body(text, "const CODEWORD_TABLE"))
    assert len(words) == 3 * 929, len(words)
    rows = [" ".join(words[k * 929 : (k + 1) * 929]) for k in range(3)]
    write(
        "pdf417.txt",
        ["PDF417: wzory 929 słów w trzech klastrach (17 modułów, 1 = pasek).",
         "Źródło: rxing 0.9.4 / ZXing, Apache-2.0."],
        rows,
    )


def maxicode(root):
    text = (root / "src/maxicode/decoder/bit_matrix_parser.rs").read_text(encoding="utf-8")
    cells = [int(v) for v in re.findall(r"-?\d+", body(text, "const BITNR"))]
    assert len(cells) == 33 * 30, len(cells)
    write(
        "maxicode.txt",
        ["MaxiCode: numer bitu w module; -1 = zawsze jasny, -2 = zawsze ciemny, -3 = środek.",
         "Źródło: rxing 0.9.4 / ZXing, Apache-2.0."],
        [" ".join(map(str, cells[r * 30 : (r + 1) * 30])) for r in range(33)],
    )


def markers(root):
    plain = (root / "predefined_dictionaries.hpp").read_text(encoding="utf-8")
    april = (root / "predefined_dictionaries_apriltag.hpp").read_text(encoding="utf-8")
    lines = []
    for family, text, name, bits in [
        ("aruco", plain, "DICT_ARUCO_BYTES", 5),
        ("4x4", plain, "DICT_4X4_1000_BYTES", 4),
        ("5x5", plain, "DICT_5X5_1000_BYTES", 5),
        ("6x6", plain, "DICT_6X6_1000_BYTES", 6),
        ("7x7", plain, "DICT_7X7_1000_BYTES", 7),
        ("16h5", april, "DICT_APRILTAG_16h5_BYTES", 4),
        ("25h9", april, "DICT_APRILTAG_25h9_BYTES", 5),
        ("36h10", april, "DICT_APRILTAG_36h10_BYTES", 6),
        ("36h11", april, "DICT_APRILTAG_36h11_BYTES", 6),
    ]:
        size = (bits * bits + 7) // 8
        values = [int(v) for v in re.findall(r"\d+", body(text, name))]
        assert len(values) % (4 * size) == 0, name
        codes = []
        for at in range(0, len(values), 4 * size):
            word, left = 0, bits * bits
            for b in values[at : at + size]:
                n = min(8, left)
                word, left = word << n | b, left - n
            codes.append(f"{word:x}")
        lines += [f"{family} {bits} {len(codes)}", " ".join(codes)]
        print(" ", family, len(codes))
    write(
        "markers.txt",
        ["Znaczniki: rodzina, bity na bok, liczba; potem bity wierszami od lewego górnego rogu (1 = jasny).",
         "Źródło: OpenCV 4.10, Apache-2.0."],
        lines,
    )


if __name__ == "__main__":
    rxing, opencv = map(Path, sys.argv[1:3])
    pdf417(rxing)
    maxicode(rxing)
    markers(opencv)
