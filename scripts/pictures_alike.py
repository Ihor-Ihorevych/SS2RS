#!/usr/bin/env python3
"""pictures_alike.py <a.png> <b.png> <percent>: succeeds when at most that share of the pixels differ (T03-135).

A pixel differs when one of its colours is more than 40 of 255 away. Two pictures of another size are not alike.
"""

import sys

from picture_has_colours import rows


def picture(path):
    with open(path, "rb") as file:
        # Without what `screencap` writes for the opacity.
        return [[row[x : x + 3] for x in range(0, len(row), step)] for row, step in rows(file.read())]


def main():
    one, other = picture(sys.argv[1]), picture(sys.argv[2])
    if (len(one), len(one[0])) != (len(other), len(other[0])):
        print("two pictures of another size")
        sys.exit(1)
    pairs = ((a, b) for first, second in zip(one, other) if first != second for a, b in zip(first, second))
    apart = sum(1 for a, b in pairs if max(abs(x - y) for x, y in zip(a, b)) > 40)
    share = 100 * apart / (len(one) * len(one[0]))
    print(f"{sys.argv[2]}: {share:.2f} % is not as in {sys.argv[1]}")
    sys.exit(0 if share <= float(sys.argv[3]) else 1)


if __name__ == "__main__":
    main()
