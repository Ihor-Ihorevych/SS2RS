#!/usr/bin/env python3
"""made_up_install.py <folder> [MB]: writes a stand-in for a Serious Sam 2 folder (T03-125).

Archives with the right names, each with a line of text in it, pass the same check as the player's own; the game itself cannot be
played from them. The first one is filled up to the given size with noise, so that a copy takes a while. Nothing of the game is in here.
"""

import os
import sys
import zipfile

NAMES = [
    "All_PC_01.gro",
    "All_PC_02.gro",
    "All_PC_03.gro",
    "Movies_PC_01.gro",
    "Movies_PC_02.gro",
    "Patch_02_068.gro",
    "Patch_02_100_800000.gro",
]


def main():
    folder = sys.argv[1]
    megabytes = int(sys.argv[2]) if len(sys.argv) > 2 else 0
    # What lies beside the archives and is not copied.
    os.makedirs(os.path.join(folder, "Bin"), exist_ok=True)
    with open(os.path.join(folder, "Bin", "readme.txt"), "w", encoding="ascii") as file:
        file.write("made up\n")
    for name in NAMES:
        with zipfile.ZipFile(os.path.join(folder, name), "w", zipfile.ZIP_STORED) as archive:
            archive.writestr("readme.txt", "made up\n")
            if name == NAMES[0]:
                with archive.open("noise.bin", "w") as noise:
                    for _ in range(megabytes):
                        noise.write(os.urandom(1 << 20))


main()
