#!/usr/bin/env python3
"""Generates crates/pcemu-core/src/font_jis.bin for System Card EX_GETFNT ($E060).

Rasterizes ASCII ($20..=$7E), half-width Katakana ($A1..=$DF), and full JIS X 0208
Level 1 + Level 2 characters (Shift-JIS $8140..=$9FFC, $E040..=$EA9E) into 12x12 and
16x16 1bpp monochrome bitmaps from an open-source Japanese monospace font
(default: VL-Gothic-Regular.ttf, licensed under BSD-3-Clause / M+Font / SazanamiFont).

Binary layout (PCF1):
  [0..4]                       magic b"PCF1"
  [4..8]                       glyph count N (u32 little-endian)
  [8 .. 8 + 2*N]               sorted Shift-JIS codes (u16 little-endian)
  [8 + 2*N .. 8 + 20*N]        12x12 bitmaps, 18 bytes/glyph (12 rows x 12 bits, MSB-first)
  [8 + 20*N .. 8 + 52*N]       16x16 bitmaps, 32 bytes/glyph (16 rows x 16 bits, big-endian)
"""

import argparse
import struct
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont

DEFAULT_FONT = "/usr/share/fonts/truetype/vlgothic/VL-Gothic-Regular.ttf"
DEFAULT_OUT = Path(__file__).resolve().parent.parent / "crates/pcemu-core/src/font_jis.bin"


def enumerate_sjis_chars() -> list[tuple[int, str]]:
    chars: list[tuple[int, str]] = []
    # Single-byte ASCII ($20..=$7E)
    for b in range(0x20, 0x7F):
        chars.append((b, chr(b)))
    # Half-width Katakana ($A1..=$DF)
    for b in range(0xA1, 0xE0):
        chars.append((b, bytes([b]).decode("cp932")))
    # JIS X 0208 rows 1..=84 (non-kanji, Level 1 Kanji, Level 2 Kanji)
    for ku in range(1, 85):
        for ten in range(1, 95):
            j1 = ku + 0x20
            j2 = ten + 0x20
            s1 = ((j1 + 1) >> 1) + (0x70 if j1 < 0x5F else 0xB0)
            s2 = j2 + (0x1F + (1 if j2 >= 0x60 else 0) if (j1 & 1) else 0x7E)
            try:
                ch = bytes([s1, s2]).decode("shift_jis")
            except UnicodeDecodeError:
                continue
            chars.append(((s1 << 8) | s2, ch))
    chars.sort(key=lambda item: item[0])
    return chars


def render_glyph(font: ImageFont.FreeTypeFont, size: int, ch: str) -> Image.Image:
    im = Image.new("1", (size, size), 0)
    draw = ImageDraw.Draw(im)
    draw.fontmode = "1"
    bbox = font.getbbox(ch)
    x_off = 0
    y_off = 0
    if bbox is not None:
        if bbox[2] > size:
            x_off = size - bbox[2]
            if bbox[0] + x_off < 0:
                x_off = -bbox[0]
        if bbox[3] > size:
            y_off = size - bbox[3]
            if bbox[1] + y_off < 0:
                y_off = -bbox[1]
    draw.text((x_off, y_off), ch, font=font, fill=1)
    return im


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--font", default=DEFAULT_FONT, help="Path to source TTF/OTF font")
    parser.add_argument("--out", type=Path, default=DEFAULT_OUT, help="Output .bin path")
    args = parser.parse_args()

    f12 = ImageFont.truetype(args.font, 12)
    f16 = ImageFont.truetype(args.font, 16)
    chars = enumerate_sjis_chars()

    codes_buf = bytearray()
    glyph12_buf = bytearray()
    glyph16_buf = bytearray()

    for code, ch in chars:
        codes_buf.extend(struct.pack("<H", code))

        im12 = render_glyph(f12, 12, ch)
        bits12 = 0
        for y in range(12):
            row = 0
            for x in range(12):
                if im12.getpixel((x, y)):
                    row |= 1 << (11 - x)
            bits12 = (bits12 << 12) | row
        glyph12_buf.extend(bits12.to_bytes(18, "big"))

        im16 = render_glyph(f16, 16, ch)
        for y in range(16):
            row = 0
            for x in range(16):
                if im16.getpixel((x, y)):
                    row |= 1 << (15 - x)
            glyph16_buf.extend(struct.pack(">H", row))

    out = bytearray()
    out.extend(b"PCF1")
    out.extend(struct.pack("<I", len(chars)))
    out.extend(codes_buf)
    out.extend(glyph12_buf)
    out.extend(glyph16_buf)

    args.out.write_bytes(out)
    print(f"wrote {args.out}: {len(chars)} glyphs ({len(out)} bytes)")


if __name__ == "__main__":
    main()
