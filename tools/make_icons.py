"""Draws the tray icons: a speaker with sound waves.

off.ico = grey (boost at 100%), on.ico = warm amber (boost active).
Run: python tools/make_icons.py
"""
from pathlib import Path
from PIL import Image, ImageDraw

OUT = Path(__file__).resolve().parent.parent / "app" / "icons"
SIZES = [16, 20, 24, 32, 40, 48, 64, 256]


def draw(size: int, color: tuple, waves: int) -> Image.Image:
    s = 4  # supersample
    n = size * s
    im = Image.new("RGBA", (n, n), (0, 0, 0, 0))
    d = ImageDraw.Draw(im)
    u = n / 32
    # speaker body + cone
    d.rectangle([2 * u, 12 * u, 8 * u, 20 * u], fill=color)
    d.polygon([(7 * u, 12 * u), (15 * u, 5 * u), (15 * u, 27 * u), (7 * u, 20 * u)], fill=color)
    small = size <= 24
    if small:
        waves = min(waves, 2)
    w = max(int((3.2 if small else 2.4) * u), 2)
    step = 7.0 if small else 4.6
    for i in range(waves):
        r = (5 + i * step) * u
        cx, cy = 14 * u, 16 * u
        d.arc([cx - r + 2 * u, cy - r, cx + r + 2 * u, cy + r], -50, 50, fill=color, width=w)
    return im.resize((size, size), Image.LANCZOS)


def save(name: str, color: tuple, waves: int) -> None:
    imgs = [draw(sz, color, waves) for sz in SIZES]
    imgs[-1].save(OUT / name, sizes=[(sz, sz) for sz in SIZES], append_images=imgs[:-1])


OUT.mkdir(parents=True, exist_ok=True)
save("off.ico", (200, 196, 188, 255), 1)
save("on.ico", (226, 164, 82, 255), 3)
print("wrote", OUT)


# Mode icons (Lucide), pre-rendered by tools/render_mode_icons.js into PNGs.
# Resource ids: muted = 10 + mode, accent = 20 + mode.
import sys

MODE_ICONS = ["volume-2", "gamepad-2", "headset", "clapperboard", "music"]
MODE_SIZES = [16, 20, 24, 30, 32, 40, 48]
png_dir = Path(sys.argv[1]) if len(sys.argv) > 1 else None
if png_dir and png_dir.exists():
    for i, name in enumerate(MODE_ICONS):
        for tone in ("muted", "accent"):
            imgs = [Image.open(png_dir / f"{name}_{tone}_{sz}.png").convert("RGBA") for sz in MODE_SIZES]
            big = imgs[-1]
            big.save(OUT / f"mode{i}_{tone}.ico", sizes=[(s, s) for s in MODE_SIZES], append_images=imgs[:-1])
    print("wrote mode icons")
