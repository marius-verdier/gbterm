"""Fetch and run the pinned Mooneye DMG test matrix."""

import hashlib
from pathlib import Path
import struct
import subprocess
import sys
import tarfile
import tempfile
import urllib.request
import zlib


ROOT = Path(__file__).resolve().parents[1]
REVISION = "31510e1"
RELEASE = f"mts-20260714-0944-{REVISION}"
CACHE = ROOT / "target" / "mooneye" / REVISION
REFERENCE = "sprite_priority-expected.png"


def download(name, url, sha256, *, cache=CACHE):
    cache.mkdir(parents=True, exist_ok=True)
    path = cache / name
    if path.is_file() and hashlib.sha256(path.read_bytes()).hexdigest() == sha256:
        return path
    with urllib.request.urlopen(url, timeout=60) as response:
        data = response.read()
    if hashlib.sha256(data).hexdigest() != sha256:
        raise ValueError(f"SHA-256 mismatch for {url}")
    with tempfile.TemporaryDirectory(dir=cache) as temporary:
        verified = Path(temporary) / name
        verified.write_bytes(data)
        verified.replace(path)
    return path


def reference_frame(png):
    # The pinned image is an unfiltered 160×144 2-bit grayscale PNG.
    if png[:8] != b"\x89PNG\r\n\x1a\n" or png[16:29] != struct.pack(
        ">IIBBBBB", 160, 144, 2, 0, 0, 0, 0
    ):
        raise ValueError("unexpected reference PNG format")
    offset = 8
    compressed = bytearray()
    while offset < len(png):
        length, kind = struct.unpack_from(">I4s", png, offset)
        if kind == b"IDAT":
            compressed.extend(png[offset + 8 : offset + 8 + length])
        offset += length + 12
    rows = zlib.decompress(compressed)
    if len(rows) != 144 * 41 or any(rows[::41]):
        raise ValueError("unexpected reference PNG scanlines")
    return bytes(
        3 - ((value >> shift) & 3)
        for row in range(144)
        for value in rows[row * 41 + 1 : (row + 1) * 41]
        for shift in (6, 4, 2, 0)
    )


def main():
    archive = download(
        f"{RELEASE}.tar.gz",
        f"https://gekkio.fi/files/mooneye-test-suite/{RELEASE}/{RELEASE}.tar.gz",
        "5f0694e4e9e58441db23ff057a5ab681870d4cfaed91267e99885936db8e6f1d",
    )
    reference = download(
        REFERENCE,
        f"https://raw.githubusercontent.com/Gekkio/mooneye-test-suite/{REVISION}/manual-only/{REFERENCE}",
        "e08708fd0e5fc7df8650314707ec0ce0c929b969f2e19b6f2860c1e82828e9a0",
    )
    with tempfile.TemporaryDirectory(dir=CACHE) as directory, tarfile.open(archive) as roms:
        fixtures = Path(directory)
        for entry in (ROOT / "scripts" / "mooneye-dmg.tsv").read_text().splitlines():
            _, name = entry.split("\t")
            try:
                rom = roms.extractfile(f"{RELEASE}/{name}")
            except KeyError:
                continue  # The runner reports every missing case in the matrix.
            destination = fixtures / name
            destination.parent.mkdir(parents=True, exist_ok=True)
            with rom:
                destination.write_bytes(rom.read())
        (fixtures / "sprite_priority.shades").write_bytes(reference_frame(reference.read_bytes()))
        return subprocess.run(
            ["cargo", "run", "--locked", "--release", "-p", "gb-core", "--example", "mooneye", "--", directory, *sys.argv[1:]],
            cwd=ROOT,
        ).returncode


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, ValueError, tarfile.TarError) as error:
        sys.exit(f"Mooneye fixtures: {error}")
