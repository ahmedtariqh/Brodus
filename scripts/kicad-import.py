"""Convert one board through KiCad 9's packaged board importer."""

import sys

import pcbnew


def convert():
    format_name, source, target = sys.argv[1:]
    formats = {
        "altium-board": pcbnew.PCB_IO_MGR.ALTIUM_DESIGNER,
        "eagle-board": pcbnew.PCB_IO_MGR.EAGLE,
    }
    board = pcbnew.LoadBoard(source, formats[format_name])
    if board is None or not pcbnew.SaveBoard(target, board, True):
        raise RuntimeError("KiCad could not convert the board.")


if __name__ == "__main__":
    convert()
