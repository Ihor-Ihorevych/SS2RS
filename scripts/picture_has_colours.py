#!/usr/bin/env python3
"""picture_has_colours.py <file.png> <n>: succeeds when the picture has at least n different colours (T03-124).

A screen that stayed black or white has one or two. Reads what `screencap -p` writes: 8 bits a channel, RGB or RGBA, not
interlaced. Only the standard library, like every script here.
"""

import struct
import sys
import zlib


def rows(data):
    """The rows of the picture, unfiltered, and the bytes of a pixel."""
    assert data[:8] == b"\x89PNG\r\n\x1a\n", "not a PNG"
    at, packed, head = 8, b"", None
    while at < len(data):
        size, kind = struct.unpack(">I4s", data[at : at + 8])
        body = data[at + 8 : at + 8 + size]
        if kind == b"IHDR":
            head = struct.unpack(">IIBBBBB", body)
        elif kind == b"IDAT":
            packed += body
        at += size + 12
    width, height, depth, colour, _, _, interlaced = head
    assert depth == 8 and colour in (2, 6) and not interlaced, "a kind of PNG that screencap does not write"
    step = 4 if colour == 6 else 3
    raw, stride, before = zlib.decompress(packed), width * step, bytearray(width * step)
    for y in range(height):
        start = y * (stride + 1)
        kind, row = raw[start], bytearray(raw[start + 1 : start + 1 + stride])
        for x in range(stride):
            left = row[x - step] if x >= step else 0
            up, corner = before[x], before[x - step] if x >= step else 0
            if kind == 1:
                row[x] = (row[x] + left) & 255
            elif kind == 2:
                row[x] = (row[x] + up) & 255
            elif kind == 3:
                row[x] = (row[x] + (left + up) // 2) & 255
            elif kind == 4:
                guess = left + up - corner
                far = (abs(guess - left), abs(guess - up), abs(guess - corner))
                near = left if far[0] <= far[1] and far[0] <= far[2] else up if far[1] <= far[2] else corner
                row[x] = (row[x] + near) & 255
        yield row, step
        before = row


def main():
    with open(sys.argv[1], "rb") as file:
        data = file.read()
    colours = set()
    for row, step in rows(data):
        colours.update(bytes(row[x : x + 3]) for x in range(0, len(row), step))
    print(f"{sys.argv[1]}: {len(colours)} colours")
    sys.exit(0 if len(colours) >= int(sys.argv[2]) else 1)


if __name__ == "__main__":
    main()
