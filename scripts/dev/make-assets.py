"""Prépare les ressources de l'interface native : icônes Lucide en SVG, polices Geist, icône Windows.

    python scripts/dev/make-assets.py

Les icônes viennent du paquet lucide-react (licence ISC), les polices du paquet geist (licence OFL).
Il suffit de le relancer quand on ajoute une icône à la liste, après avoir récupéré les deux paquets :

    npm install --no-save lucide-react geist
"""
import glob
import json
import pathlib
import re
import shutil

ROOT = pathlib.Path(__file__).resolve().parents[2]
ASSETS = ROOT / "crates" / "app" / "assets"

ICONS = [
    "radio", "layout-dashboard", "cast", "bell", "bot", "message-square", "settings", "search", "mic", "mic-off",
    "play", "square", "circle", "star", "plug-zap", "download", "key-round", "pencil", "plus", "trash-2",
    "image-play", "keyboard", "layout-template", "music", "refresh-cw", "save", "scissors", "user-plus", "users",
    "x", "zap", "file-code", "copy", "log-in", "log-out", "send", "sparkles", "check", "chevron-right",
    "chevron-down", "circle-alert", "loader-circle", "rotate-ccw", "shield-alert", "minus", "triangle-alert", "info",
    "clapperboard", "external-link", "power", "folder-open", "monitor-play", "eye",
]


def find_package(name: str) -> pathlib.Path:
    direct = ROOT / "node_modules" / name
    if direct.is_dir():
        return direct
    matches = glob.glob(str(ROOT / "node_modules" / ".pnpm" / f"{name}@*" / "node_modules" / name))
    if not matches:
        raise SystemExit(f"Paquet {name} introuvable : lance « npm install --no-save lucide-react geist » une fois.")
    return pathlib.Path(sorted(matches)[-1])


def icon_nodes(folder: pathlib.Path, name: str) -> list:
    source = (folder / f"{name}.mjs").read_text(encoding="utf-8")
    # Certaines icônes ne sont que des alias vers une autre.
    alias = re.search(r"export \{ default \} from './([\w-]+)\.mjs'", source)
    if alias:
        return icon_nodes(folder, alias.group(1))
    block = re.search(r"const __iconData = (\{.*?\n\});", source, re.S)
    if not block:
        raise ValueError(f"format d'icône inattendu : {name}")
    text = re.sub(r"(^|[{,\s])([a-zA-Z][\w-]*)\s*:", r'\1"\2":', block.group(1))
    return json.loads(text)["node"]


def to_svg(nodes: list, stroke_width: str) -> str:
    parts = []
    for tag, attributes in nodes:
        attrs = " ".join(f'{name}="{value}"' for name, value in attributes.items() if name != "key")
        parts.append(f"<{tag} {attrs}/>")
    return (
        '<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" '
        f'stroke="#ffffff" stroke-width="{stroke_width}" stroke-linecap="round" stroke-linejoin="round">'
        + "".join(parts)
        + "</svg>\n"
    )


def make_icons() -> None:
    lucide = find_package("lucide-react") / "dist" / "esm" / "icons"
    target = ASSETS / "icons"
    target.mkdir(parents=True, exist_ok=True)
    for name in ICONS:
        nodes = icon_nodes(lucide, name)
        (target / f"{name}.svg").write_text(to_svg(nodes, "2"), encoding="utf-8")
        (target / f"{name}-thin.svg").write_text(to_svg(nodes, "1.75"), encoding="utf-8")
    # Le glyphe de la marque, plus épais, pour le logo.
    radio = icon_nodes(lucide, "radio")
    (target / "radio-bold.svg").write_text(to_svg(radio, "2.4"), encoding="utf-8")
    print(f"{len(ICONS)} icônes écrites dans {target}")


def make_fonts() -> None:
    geist = find_package("geist") / "dist" / "fonts"
    target = ASSETS / "fonts"
    target.mkdir(parents=True, exist_ok=True)
    for name in ["Geist-Regular", "Geist-Medium", "Geist-SemiBold", "Geist-Bold", "Geist-Black"]:
        shutil.copy(geist / "geist-sans" / f"{name}.ttf", target / f"{name}.ttf")
    for name in ["GeistMono-Regular", "GeistMono-Medium", "GeistMono-SemiBold"]:
        shutil.copy(geist / "geist-mono" / f"{name}.ttf", target / f"{name}.ttf")
    license_file = next((p for p in (geist.parent.parent).glob("LICENSE*")), None)
    if license_file:
        shutil.copy(license_file, target / "OFL.txt")
    print(f"Polices copiées dans {target}")


def make_app_icon() -> None:
    import math

    from PIL import Image, ImageDraw

    # Dessin en 2048 px puis réduction : des bords nets à toutes les tailles.
    size = 2048
    image = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    draw = ImageDraw.Draw(image)
    draw.rounded_rectangle([0, 0, size - 1, size - 1], radius=448, fill=(255, 122, 43, 255))
    # Glyphe « radio » de Lucide (grille de 24) posé sur 16/24 de l'icône, comme le logo de l'interface.
    scale = size * 16 / 24 / 24
    offset = size / 6
    stroke = 2.4 * scale
    color = (26, 13, 4, 255)
    center = offset + 12 * scale

    def ring_box(radius: float) -> list:
        # PIL trace l'épaisseur vers l'intérieur de la boîte : on l'élargit pour centrer le trait sur le rayon.
        outer = radius * scale + stroke / 2
        return [center - outer, center - outer, center + outer, center + outer]

    def cap(radius: float, angle: float) -> None:
        x = center + radius * scale * math.cos(math.radians(angle))
        y = center + radius * scale * math.sin(math.radians(angle))
        draw.ellipse([x - stroke / 2, y - stroke / 2, x + stroke / 2, y + stroke / 2], fill=color)

    for radius, start, end in [(6, -45, 45), (10, -45, 45), (10, 135, 225), (6, 135, 225)]:
        draw.arc(ring_box(radius), start, end, fill=color, width=round(stroke))
        cap(radius, start)
        cap(radius, end)
    draw.ellipse(ring_box(2), outline=color, width=round(stroke))

    target = ASSETS / "app-icon.png"
    image.resize((512, 512), Image.LANCZOS).save(target)
    image.resize((256, 256), Image.LANCZOS).save(
        ASSETS / "app-icon.ico", sizes=[(16, 16), (20, 20), (24, 24), (32, 32), (40, 40), (48, 48), (64, 64), (128, 128), (256, 256)]
    )
    image.resize((64, 64), Image.LANCZOS).save(ASSETS / "tray-icon.png")
    print(f"Icône de l'application écrite dans {ASSETS}")




def make_icons_slint() -> None:
    """Déclare chaque icône dans ui/icons.slint (global Icons, nom-thin pour le trait fin)."""
    lines = [
        "// Généré par scripts/dev/make-assets.py : icônes Lucide (licence ISC), traits blancs à teinter avec colorize.",
        "export global Icons {",
    ]
    for name in ICONS + ["radio-bold"]:
        lines.append(f'    out property <image> {name}: @image-url("../assets/icons/{name}.svg");')
        if name != "radio-bold":
            lines.append(f'    out property <image> {name}-thin: @image-url("../assets/icons/{name}-thin.svg");')
    lines.append("}")
    target = ROOT / "crates" / "app" / "ui" / "icons.slint"
    target.write_text("\n".join(lines) + "\n", encoding="utf-8")
    print(f"Déclarations écrites dans {target}")


if __name__ == "__main__":
    make_icons()
    make_icons_slint()
    make_fonts()
    make_app_icon()
