"""Sprawdza znaczniki z tablicy crates/bc-codes/data/markers.txt detektorem OpenCV.

Każdy znacznik jest rysowany z cichą strefą i szukany na obrazie. Wymaga modułów cv2 i numpy;
nie jest częścią testów w CI, uruchamia się go po zmianie tablicy.
"""

import pathlib
import sys

import cv2
import numpy as np

TABLE = pathlib.Path(__file__).parents[2] / "crates/bc-codes/data/markers.txt"
DICTIONARIES = {
    "aruco": cv2.aruco.DICT_ARUCO_ORIGINAL,
    "4x4": cv2.aruco.DICT_4X4_1000,
    "5x5": cv2.aruco.DICT_5X5_1000,
    "6x6": cv2.aruco.DICT_6X6_1000,
    "7x7": cv2.aruco.DICT_7X7_1000,
    "16h5": cv2.aruco.DICT_APRILTAG_16h5,
    "25h9": cv2.aruco.DICT_APRILTAG_25h9,
    "36h10": cv2.aruco.DICT_APRILTAG_36h10,
    "36h11": cv2.aruco.DICT_APRILTAG_36h11,
}
PIXELS = 8


def picture(code: int, bits: int) -> np.ndarray:
    n = bits + 4  # ramka i cicha strefa jednego modułu
    cells = np.full((n, n), 255, np.uint8)
    cells[1:-1, 1:-1] = 0
    for i in range(bits * bits):
        if code >> (bits * bits - 1 - i) & 1:
            cells[2 + i // bits, 2 + i % bits] = 255
    return np.kron(cells, np.ones((PIXELS, PIXELS), np.uint8))


def main() -> int:
    lines = [l for l in TABLE.read_text().splitlines() if not l.startswith("#")]
    bad = 0
    for head, codes in zip(lines[::2], lines[1::2]):
        name, bits, _ = head.split()
        codes = [int(c, 16) for c in codes.split()]
        dictionary = cv2.aruco.getPredefinedDictionary(DICTIONARIES[name])
        detector = cv2.aruco.ArucoDetector(dictionary)
        wrong = []
        for number, code in enumerate(codes):
            corners, ids, _ = detector.detectMarkers(picture(code, int(bits)))
            found = [] if ids is None else ids.ravel().tolist()
            # pierwszy narożnik = lewy górny, czyli znacznik nie jest obrócony
            upright = bool(corners) and corners[0][0][0].max() < 4 * PIXELS
            if found != [number] or not upright:
                wrong.append((number, found))
        print(f"{name}: {len(codes) - len(wrong)}/{len(codes)} odczytanych", wrong[:5])
        bad += len(wrong)
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
