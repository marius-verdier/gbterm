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


def paeth(left, above, upper_left):
    estimate = left + above - upper_left
    return min((left, above, upper_left), key=lambda value: abs(estimate - value))


def reference_frame(png):
    if png[:8] != b"\x89PNG\r\n\x1a\n" or png[12:16] != b"IHDR":
        raise ValueError("expected a PNG reference")
    width, height, depth, color, compression, filtering, interlaced = struct.unpack(
        ">IIBBBBB", png[16:29]
    )
    if (width, height) != (160, 144) or depth not in (1, 2, 8) or any(
        (color, compression, filtering, interlaced)
    ):
        raise ValueError("expected a non-interlaced 160×144 grayscale PNG reference")

    offset = 8
    compressed = bytearray()
    while offset < len(png):
        length, kind = struct.unpack_from(">I4s", png, offset)
        if kind == b"IDAT":
            compressed.extend(png[offset + 8 : offset + 8 + length])
        offset += length + 12
    rows = zlib.decompress(compressed)
    stride = width * depth // 8
    if len(rows) != height * (stride + 1):
        raise ValueError("unexpected reference PNG scanline length")

    previous = bytes(stride)
    pixels = bytearray()
    for start in range(0, len(rows), stride + 1):
        filter_type = rows[start]
        row = bytearray(rows[start + 1 : start + 1 + stride])
        for x in range(stride):
            left = row[x - 1] if x else 0
            above = previous[x]
            upper_left = previous[x - 1] if x else 0
            if filter_type == 0:
                predictor = 0
            elif filter_type == 1:
                predictor = left
            elif filter_type == 2:
                predictor = above
            elif filter_type == 3:
                predictor = (left + above) // 2
            elif filter_type == 4:
                predictor = paeth(left, above, upper_left)
            else:
                raise ValueError(f"invalid reference PNG filter {filter_type}")
            row[x] = (row[x] + predictor) & 0xFF
        if depth == 1:
            pixels.extend(0 if value & (1 << bit) else 3 for value in row for bit in range(7, -1, -1))
        elif depth == 2:
            pixels.extend(3 - ((value >> shift) & 3) for value in row for shift in (6, 4, 2, 0))
        else:
            if any(value % 85 for value in row):
                raise ValueError("reference PNG contains a non-DMG shade")
            pixels.extend(3 - value // 85 for value in row)
        previous = row
    return bytes(pixels)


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
