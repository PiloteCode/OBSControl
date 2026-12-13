"""Génère crates/app/ui/morph.slint : la forme du logo qui se transforme pendant le chargement.

    python scripts/dev/make-morph.py

Chaque forme (rond, étoile, losange, carré arrondi) est relevée par 120 rayons partant du centre,
tous les 3 degrés à partir du haut : les sommets de l'étoile et du losange tombent exactement sur un rayon,
et le passage d'une forme à l'autre est une simple interpolation point par point.
"""
import math
import pathlib

ROOT = pathlib.Path(__file__).resolve().parents[2]
RAYS = 120
CENTER = (50.0, 50.0)


def polygon_hit(vertices, angle):
    """Intersection du rayon partant du centre avec un polygone étoilé autour du centre."""
    dx, dy = math.cos(angle), math.sin(angle)
    best = None
    for (x1, y1), (x2, y2) in zip(vertices, vertices[1:] + vertices[:1]):
        ex, ey = x2 - x1, y2 - y1
        denom = dx * ey - dy * ex
        if abs(denom) < 1e-12:
            continue
        ox, oy = x1 - CENTER[0], y1 - CENTER[1]
        t = (ox * ey - oy * ex) / denom
        u = (ox * dy - oy * dx) / denom
        if t > 0 and -1e-9 <= u <= 1 + 1e-9 and (best is None or t < best):
            best = t
    return CENTER[0] + best * dx, CENTER[1] + best * dy


def circle(angle):
    return CENTER[0] + 24 * math.cos(angle), CENTER[1] + 24 * math.sin(angle)


STAR = [(50, 6), (62.9, 32.2), (91.8, 36.4), (70.9, 56.8), (75.8, 85.6), (50, 74), (24.2, 87.6), (29.1, 58.8), (8.2, 38.4), (37.1, 34.2)]
DIAMOND = [(50, 10), (90, 50), (50, 90), (10, 50)]


def rounded_square(angle):
    """Carré de 72 de côté (14 à 86), coins de rayon 20,57 : mêmes proportions que le logo de la barre latérale."""
    half, radius = 36.0, 20.57
    dx, dy = math.cos(angle), math.sin(angle)
    # Distance jusqu'au bord du carré sans arrondi.
    t = half / max(abs(dx), abs(dy))
    x, y = dx * t, dy * t
    inner = half - radius
    if abs(x) > inner and abs(y) > inner:
        # Dans un coin : intersection avec le cercle de l'arrondi.
        cx, cy = math.copysign(inner, x), math.copysign(inner, y)
        b = -2 * (dx * cx + dy * cy)
        c = cx * cx + cy * cy - radius * radius
        t = (-b + math.sqrt(b * b - 4 * c)) / 2
        x, y = dx * t, dy * t
    return CENTER[0] + x, CENTER[1] + y


def sample(shape):
    points = []
    for index in range(RAYS):
        angle = math.radians(-90 + index * 360 / RAYS)
        x, y = shape(angle)
        points += [round(x, 3), round(y, 3)]
    return points


def main():
    shapes = {
        "dot": sample(circle),
        "star": sample(lambda a: polygon_hit(STAR, a)),
        "diamond": sample(lambda a: polygon_hit(DIAMOND, a)),
        "square": sample(rounded_square),
    }
    lines = [
        "// Généré par scripts/dev/make-morph.py : ne pas modifier à la main.",
        "// La forme du logo pendant le chargement. from et to : 0 rond, 1 étoile, 2 losange, 3 carré arrondi.",
        "export component MorphShape inherits Path {",
        "    in property <int> from: 0;",
        "    in property <int> to: 0;",
        "    in property <float> t: 0;",
    ]
    for name, points in shapes.items():
        values = ", ".join(f"{v:g}" for v in points)
        lines.append(f"    property <[float]> {name}: [{values}];")
    pick = lambda var: f"{var} == 1 ? star : {var} == 2 ? diamond : {var} == 3 ? square : dot"
    lines += [
        f"    property <[float]> a: {pick('from')};",
        f"    property <[float]> b: {pick('to')};",
        "    viewbox-width: 100;",
        "    viewbox-height: 100;",
    ]
    for index in range(RAYS):
        x, y = 2 * index, 2 * index + 1
        element = "MoveTo" if index == 0 else "LineTo"
        lines.append(
            f"    {element} {{ x: a[{x}] + (b[{x}] - a[{x}]) * t; y: a[{y}] + (b[{y}] - a[{y}]) * t; }}"
        )
    lines += ["    Close { }", "}", ""]
    target = ROOT / "crates" / "app" / "ui" / "morph.slint"
    target.write_text("\n".join(lines), encoding="utf-8")
    print(f"Forme écrite dans {target}")


if __name__ == "__main__":
    main()
