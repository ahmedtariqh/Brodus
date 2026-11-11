"""Extract one bounded ZIP inside a new staging directory."""

import pathlib
import shutil
import stat
import sys
import zipfile

MAX_BYTES = 80 * 1024 * 1024


def unpack(source, destination):
    root = pathlib.Path(destination)
    names = set()
    with zipfile.ZipFile(source) as archive:
        items = archive.infolist()
        if not items or len(items) > 1000 or sum(item.file_size for item in items) > MAX_BYTES:
            raise ValueError("Archive exceeds 1,000 members or 80 MiB expanded.")
        for item in items:
            name = item.filename
            clean = pathlib.PurePosixPath(name)
            if (not name or len(name) > 240 or not clean.parts or clean.is_absolute()
                    or any(p in {"..", "."} for p in name.rstrip("/").split("/"))
                    or any(c in name for c in "\\:\x00") or name.casefold() in names
                    or stat.S_ISLNK(item.external_attr >> 16)):
                raise ValueError("Unsafe or duplicate archive path.")
            names.add(name.casefold())
            target = root.joinpath(*clean.parts)
            if item.is_dir():
                target.mkdir(parents=True, exist_ok=True)
            else:
                target.parent.mkdir(parents=True, exist_ok=True)
                with archive.open(item) as reader, target.open("xb") as writer:
                    shutil.copyfileobj(reader, writer, 65536)


if __name__ == "__main__":
    try:
        unpack(*sys.argv[1:])
    except (ValueError, zipfile.BadZipFile, OSError, RuntimeError) as error:
        raise SystemExit(str(error)) from None
