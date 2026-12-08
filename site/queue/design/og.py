#!/usr/bin/env python3
"""Renders resources/web/og.png, the page's social preview (1200x630), with the page's own fonts.

    cd site/queue/resources/web && python3 ../../design/og.py      # needs Pillow
"""
from PIL import Image, ImageDraw, ImageFilter, ImageFont

W, H = 1200, 630
img = Image.new("RGB", (W, H), "#090b0e")
d = ImageDraw.Draw(img)
label = ImageFont.truetype("fonts/saira-sc-700.woff2", 92)
small = ImageFont.truetype("fonts/saira-sc-600.woff2", 34)
tiny = ImageFont.truetype("fonts/saira-sc-600.woff2", 24)
body = ImageFont.truetype("fonts/inter.woff2", 30)
seg = ImageFont.truetype("fonts/dseg7.woff2", 64)
seg_small = ImageFont.truetype("fonts/dseg7.woff2", 26)

d.rounded_rectangle((60, 60, W - 60, H - 60), 18, fill="#13161a", outline="#383f47", width=3)
for x, y in ((80, 80), (W - 92, 80), (80, H - 92), (W - 92, H - 92)):
    d.ellipse((x, y, x + 12, y + 12), fill="#6b747e")

d.ellipse((120, 132, 136, 148), fill="#3dff8f")
d.text((150, 120), "HTTPARENA · BENCH HOST", font=small, fill="#c6cdd5")
d.text((116, 170), "BENCHMARK QUEUE", font=label, fill="#f2f4f6")
d.text((120, 290), "What runs next on the bench host, and when each", font=body, fill="#9da7b2")
d.text((120, 328), "pull request's benchmark should start.", font=body, fill="#9da7b2")

for i, (n, led, w) in enumerate((("1", "#3dff8f", 0.92), ("2", "#ffb020", 0.64), ("3", "#3aa0ff", 0.4))):
    y = 412 + i * 44
    d.rounded_rectangle((120, y, 172, y + 34), 4, fill="#030605")
    d.text((134, y + 2), n, font=seg_small, fill="#7dfbd8")
    d.ellipse((190, y + 12, 200, y + 22), fill=led)
    d.rounded_rectangle((214, y + 10, 214 + int(500 * w), y + 24), 3, fill="#262b32")

d.text((762, 384), "CURRENT RUN ENDS IN", font=tiny, fill="#9da7b2")
d.rounded_rectangle((760, 416, 1080, 524), 6, fill="#030605", outline="#22262b", width=2)
glow = Image.new("RGBA", (W, H), (0, 0, 0, 0))
ImageDraw.Draw(glow).text((790, 436), "0:31:07", font=seg, fill=(125, 251, 216, 160))
glow = glow.filter(ImageFilter.GaussianBlur(8))
img.paste(glow, (0, 0), glow)
ImageDraw.Draw(img).text((790, 436), "0:31:07", font=seg, fill="#7dfbd8")

img.save("og.png", optimize=True)
