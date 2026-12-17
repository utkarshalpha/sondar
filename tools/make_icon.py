"""Draws Sondar's logo: sound bars that end in a text cursor (you speak, it types).

    python tools/make_icon.py        -> assets/icon.png (1024 px) and assets/icon.ico (16 to 256 px)

Small sizes are drawn separately with fewer, thicker shapes, so the tray icon stays sharp at 16 px.
"""
import os
from PIL import Image, ImageDraw

HERE = os.path.dirname(os.path.abspath(__file__))
ASSETS = os.path.join(HERE, "..", "assets")
SS = 4                                   # draw at 4x, then shrink: smooth edges


def squircle_mask(n):
    """A superellipse (|x|^5 + |y|^5 = 1): the softer, continuous corner of modern app icons."""
    m = Image.new("L", (n, n), 0)
    d = ImageDraw.Draw(m)
    r = n / 2
    for y in range(n):
        dy = abs((y + 0.5 - r) / r) ** 5
        if dy < 1:
            half = r * (1 - dy) ** 0.2                  # where |x|^5 = 1 - |y|^5 on this row
            d.line([(r - half, y), (r + half - 1, y)], fill=255)
    return m


def tile(n):
    """The dark tile: near-black, a touch lighter at the top for depth."""
    g = Image.new("RGBA", (n, n))
    d = ImageDraw.Draw(g)
    top, bottom = (40, 40, 46), (10, 10, 12)
    for y in range(n):
        t = y / max(1, n - 1)
        d.line([(0, y), (n, y)], fill=tuple(int(a + (b - a) * t) for a, b in zip(top, bottom)) + (255,))
    out = Image.new("RGBA", (n, n), (0, 0, 0, 0))
    out.paste(g, (0, 0), squircle_mask(n))
    return out


def mark(d, n, small):
    """Bars + cursor in a 100-unit box, scaled to n."""
    k = n / 100
    white = (255, 255, 255, 255)

    def bar(x, w, h):
        d.rounded_rectangle([x * k, (50 - h / 2) * k, (x + w) * k, (50 + h / 2) * k], radius=w / 2 * k, fill=white)

    if small:                                   # 16-24 px: two bars and a bold cursor
        bar(17, 12, 24)
        bar(35, 12, 46)
        cx, cw, ch, sw = 66, 10, 62, 28
    else:
        bar(17, 9, 20)
        bar(31, 9, 38)
        bar(45, 9, 54)
        cx, cw, ch, sw = 68, 7.5, 58, 22
    # the text cursor: a stem with a short bar at top and bottom (an I-beam)
    d.rounded_rectangle([(cx - cw / 2) * k, (50 - ch / 2) * k, (cx + cw / 2) * k, (50 + ch / 2) * k],
                        radius=cw / 2 * k, fill=white)
    for y in (50 - ch / 2, 50 + ch / 2 - cw):
        d.rounded_rectangle([(cx - sw / 2) * k, y * k, (cx + sw / 2) * k, (y + cw) * k], radius=cw / 2 * k, fill=white)


def icon(size):
    n = size * SS
    img = tile(n)
    mark(ImageDraw.Draw(img), n, small=size <= 24)
    return img.resize((size, size), Image.LANCZOS)


def main():
    big = icon(1024)
    big.save(os.path.join(ASSETS, "icon.png"))
    sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
    frames = [icon(s) for s in sizes]
    frames[-1].save(os.path.join(ASSETS, "icon.ico"), sizes=[(s, s) for s in sizes], append_images=frames[:-1])
    print("wrote assets/icon.png and assets/icon.ico")


if __name__ == "__main__":
    main()
