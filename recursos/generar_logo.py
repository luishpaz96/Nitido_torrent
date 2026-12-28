#!/usr/bin/env python3
"""Genera, a partir de una única descripción del símbolo:

  icono.svg           el símbolo sobre fondo azul noche
  logo.svg            el logo completo, con las letras convertidas en trazos
  ../src/ventana/logo.rs   las mismas caras en triángulos, para dibujarlo en la ventana

Necesita fonttools:  pip install fonttools
"""
import os, sys
from fontTools.ttLib import TTFont
from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen

AQUI = os.path.dirname(os.path.abspath(__file__))
FONDO = "#0b132a"

# Curvas compartidas por caras vecinas, para que no quede ninguna rendija.
a = [(264, 558), (340, 442), (432, 338)]
b = [(264, 558), (212, 640), (170, 735)]
c = [(170, 735), (110, 880), (62, 1047)]
d = [(62, 1047), (220, 1086), (380, 1108)]
e = [(264, 926), (318, 1020), (380, 1108)]
f = [(380, 1108), (485, 1234), (608, 1358)]
g = [(812, 1112), (716, 1240), (608, 1358)]
h = [(952, 926), (888, 1020), (812, 1112)]
i = [(952, 926), (1005, 840), (1047, 752)]
j = [(1047, 752), (1108, 604), (1154, 438)]
k = [(952, 558), (895, 466), (838, 378)]
l = [(838, 378), (995, 404), (1154, 438)]
r = lambda x: x[::-1]

CARAS = [
    ("#01dbf7", r(a) + [(264, 558), (62, 438), (432, 226)]),
    ("#0176ac", a + [(432, 462)]),
    ("#00bef0", b + c + [(62, 438)]),
    ("#084fbb", b + [(264, 926)]),
    ("#0166fc", c + d + r(e) + [(170, 735)]),
    ("#064eba", e + [(608, 1124)]),
    ("#079cf6", d + f),
    ("#0064fc", f + [(608, 1124)]),
    ("#02a2d4", g + [(608, 1124)]),
    ("#0577a9", h + [(608, 1124)]),
    ("#03d594", h + g + [(1154, 1047)]),
    ("#01b8a2", i + j + [(1154, 1047)]),
    ("#036aa5", i + [(952, 558)]),
    ("#0367fb", l + r(j) + [(952, 558)] + k),
    ("#02a0fb", l + [(785, 226), (785, 370)]),
    ("#074fbb", k + [(785, 370), (785, 462)]),
    ("#02dffa", [(492, 188), (724, 56), (608, 492), (608, 817), (346, 674), (492, 674)]),
    ("#0165fb", [(724, 56), (724, 674), (870, 674), (608, 817), (608, 492)]),
    ("#0367fb", [(346, 674), (608, 817), (608, 1004)]),
    ("#04a8e5", [(608, 817), (870, 674), (608, 1004)]),
]


def limpiar(p):
    q = [x for n, x in enumerate(p) if x != p[n - 1]]
    return q


def area(p):
    return sum(p[n - 1][0] * p[n][1] - p[n][0] * p[n - 1][1] for n in range(len(p))) / 2


def triangular(p):
    """Recorte de orejas: sirve para polígonos con entrantes."""
    p = limpiar(p)
    if area(p) < 0:
        p = p[::-1]
    cruz = lambda o, a, b: (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
    t = []
    while len(p) > 3:
        for n in range(len(p)):
            o, x, y = p[n - 1], p[n], p[(n + 1) % len(p)]
            dentro = lambda q: min(cruz(o, x, q), cruz(x, y, q), cruz(y, o, q)) >= 0
            if cruz(o, x, y) > 0 and not any(dentro(q) for q in p if q not in (o, x, y)):
                t.append((o, x, y))
                p = p[:n] + p[n + 1:]
                break
        else:
            sys.exit("no se pudo triangular una cara")
    return t + [tuple(p)]


def simbolo():
    s = ""
    for color, p in CARAS:
        pts = " ".join(f"{x},{y}" for x, y in limpiar(p))
        # El borde del mismo color tapa la línea fina que dejan algunos visores.
        s += f'    <polygon points="{pts}" fill="{color}" stroke="{color}" stroke-width="1.5" stroke-linejoin="round"/>\n'
    return s


def texto(fuente, s, centro, base, alto, espacio, color):
    """Texto centrado, con mayúsculas de la altura indicada."""
    t = TTFont(os.path.join(AQUI, "fuentes", fuente))
    esc = alto / t["OS/2"].sCapHeight
    cmap, glifos = t.getBestCmap(), t.getGlyphSet()
    anchos = [glifos[cmap[ord(ch)]].width * esc for ch in s]
    x = centro - (sum(anchos) + espacio * (len(s) - 1)) / 2
    trazos = []
    for ch, w in zip(s, anchos):
        pluma = SVGPathPen(glifos, ntos=lambda v: f"{v:.1f}".rstrip("0").rstrip("."))
        glifos[cmap[ord(ch)]].draw(TransformPen(pluma, (esc, 0, 0, -esc, x, base)))
        trazos.append(pluma.getCommands())
        x += w + espacio
    return f'  <path fill="{color}" d="{"".join(trazos)}"/>\n'


def main():
    lado, cx, cy = 1560, 608, 707
    with open(os.path.join(AQUI, "icono.svg"), "w") as s:
        s.write(f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="{cx - lado / 2:g} {cy - lado / 2:g} {lado} {lado}" '
                f'width="256" height="256">\n  <rect x="{cx - lado / 2:g}" y="{cy - lado / 2:g}" width="{lado}" '
                f'height="{lado}" rx="330" fill="{FONDO}"/>\n{simbolo()}</svg>\n')
    with open(os.path.join(AQUI, "logo.svg"), "w") as s:
        s.write('<svg xmlns="http://www.w3.org/2000/svg" viewBox="212 212 600 600" width="600" height="600" '
                f'role="img" aria-label="Nitido Torrent">\n  <rect x="212" y="212" width="600" height="600" fill="{FONDO}"/>\n'
                f'  <g transform="translate(360 260) scale(.25)">\n{simbolo()}  </g>\n'
                + texto("Montserrat-Bold.ttf", "NÍTIDO", 513, 706, 65, 0, "#ffffff")
                + texto("Montserrat-Medium.ttf", "TORRENT", 513, 756, 28, 11, "#bbe3ef") + "</svg>\n")
    with open(os.path.join(AQUI, "..", "src", "ventana", "logo.rs"), "w") as s:
        s.write("//! Caras del símbolo, en triángulos. Lo escribe `recursos/generar_logo.py`.\n\n"
                "/// Ancho y alto del dibujo; las coordenadas empiezan en (0, 0).\npub const ANCHO: f32 = 1092.0;\npub const ALTO: f32 = 1302.0;\n\n"
                "/// Color (0xRRGGBB) y las tres esquinas.\n#[rustfmt::skip]\npub const CARAS: &[(u32, [(i16, i16); 3])] = &[\n")
        for color, p in CARAS:
            for t in triangular(p):
                e = ", ".join(f"({x - 62}, {y - 56})" for x, y in t)
                s.write(f"    (0x{color[1:]}, [{e}]),\n")
        s.write("];\n")


main()
