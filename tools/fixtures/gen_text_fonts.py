"""Fonty testowe silnika tekstu (ADR 0019 par. 8). Wymaga fontTools.

Kazdy znak to prostokat o znanych wymiarach, wiec testy licza oczekiwany wynik
z definicji. Uruchomienie: python tools/fixtures/gen_text_fonts.py
"""
import pathlib
import string

from fontTools.feaLib.builder import addOpenTypeFeaturesFromString
from fontTools.fontBuilder import FontBuilder
from fontTools.pens.t2CharStringPen import T2CharStringPen
from fontTools.pens.ttGlyphPen import TTGlyphPen

OUT = pathlib.Path(__file__).resolve().parents[2] / "crates/bc-text/tests/fonts"
EPOCH = 3_849_984_000  # stala data: ten sam skrypt daje te same bajty
POLISH = "ąćęłńóśźżĄĆĘŁŃÓŚŹŻ"
CHARS = string.ascii_letters + string.digits + ".,-!?" + POLISH

FEATURES = """
languagesystem DFLT dflt;
languagesystem latn dflt;
feature kern { pos A V -100; } kern;
feature liga { sub f i by f_i; } liga;
feature ss01 { sub a by a.ss01; } ss01;
"""


def rect(pen, x0, y0, x1, y1, hole=False):
    pts = [(x0, y0), (x0, y1), (x1, y1), (x1, y0)]
    if hole:
        pts.reverse()
    pen.moveTo(pts[0])
    for p in pts[1:]:
        pen.lineTo(p)
    pen.closePath()


def draw(pen, name, height, side):
    if name in (".notdef", "space"):
        return
    if name == "f_i":
        rect(pen, side, 0, 900 - side, 700)
        return
    if name == "a.ss01":
        rect(pen, side, 0, 600 - side, 300)
        return
    rect(pen, side, 0, 600 - side, height)
    if name == "O":
        rect(pen, 150, 100, 450, 600, hole=True)


def build(file, family, style, side=50, fs_type=0, cff=False):
    cmap = {ord(" "): "space"}
    height = {}
    for c in CHARS:
        name = c if c in string.ascii_letters else f"uni{ord(c):04X}"
        cmap[ord(c)] = name
        height[name] = 500 if c.islower() else 700
    order = [".notdef", "space", *height, "f_i", "a.ss01"]
    advance = {n: 600 for n in order} | {"space": 300, "f_i": 900}

    fb = FontBuilder(1000, isTTF=not cff)
    fb.setupGlyphOrder(order)
    fb.setupCharacterMap(cmap)
    glyphs = {}
    for n in order:
        pen = T2CharStringPen(advance[n], None) if cff else TTGlyphPen(None)
        draw(pen, n, height.get(n, 0), side)
        glyphs[n] = pen.getCharString() if cff else pen.glyph()
    ps = f"{family}-{style}".replace(" ", "")
    if cff:
        fb.setupCFF(ps, {"FullName": f"{family} {style}"}, glyphs, {})
    else:
        fb.setupGlyf(glyphs)
    empty = (".notdef", "space")
    fb.setupHorizontalMetrics({n: (advance[n], 0 if n in empty else side) for n in order})
    fb.setupHorizontalHeader(ascent=800, descent=-200)
    fb.setupNameTable({"familyName": family, "styleName": style, "psName": ps})
    bold = "Bold" in style
    fb.setupOS2(
        sTypoAscender=800, sTypoDescender=-200, sTypoLineGap=0,
        usWinAscent=800, usWinDescent=200, sCapHeight=700, sxHeight=500,
        usWeightClass=700 if bold else 400, fsType=fs_type,
        fsSelection=0x20 if bold else 0x40,
    )
    fb.setupPost()
    addOpenTypeFeaturesFromString(fb.font, FEATURES)
    head = fb.font["head"]
    head.created = head.modified = EPOCH
    head.macStyle = 1 if bold else 0
    fb.font.recalcTimestamp = False
    OUT.mkdir(parents=True, exist_ok=True)
    fb.save(OUT / file)
    print(file, (OUT / file).stat().st_size, "B")


if __name__ == "__main__":
    build("BurnTest-Regular.ttf", "BurnTest", "Regular")
    build("BurnTest-Bold.ttf", "BurnTest", "Bold", side=20)
    build("BurnCff-Regular.otf", "BurnCff", "Regular", cff=True)
    build("BurnLocked-Regular.ttf", "BurnLocked", "Regular", fs_type=2)
