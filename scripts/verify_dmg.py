"""Run gbterm's pinned DMG verification suite from a clean checkout."""

import os
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile
from urllib.parse import quote

import mooneye


ROOT = Path(__file__).resolve().parents[1]
CACHE = ROOT / "target" / "dmg-fixtures"
BLARGG_REVISION = "c240dd7d700e5c0b00a7bbba52b53e4ee67b5f15"


def blargg_fixtures():
    fixtures = CACHE / "blargg"
    for line in (ROOT / "scripts" / "blargg.tsv").read_text().splitlines():
        path, sha256 = line.split("\t")
        mooneye.download(
            Path(path).name,
            f"https://raw.githubusercontent.com/retrio/gb-test-roms/{BLARGG_REVISION}/{quote(path)}",
            sha256,
            cache=fixtures,
        )
    return fixtures


def acid2():
    rom = mooneye.download(
        "dmg-acid2.gb",
        "https://github.com/mattcurrie/dmg-acid2/releases/download/v1.0/dmg-acid2.gb",
        "464e14b7d42e7feea0b7ede42be7071dc88913f75b9ffa444299424b63d1dff1",
        cache=CACHE,
    )
    reference = mooneye.download(
        "reference-dmg.png",
        "https://raw.githubusercontent.com/mattcurrie/dmg-acid2/v1.0/img/reference-dmg.png",
        "ca966d50895c7efef05838590d148c2cbfd7fba57dab986f25b35b4da71abb57",
        cache=CACHE,
    )
    with tempfile.TemporaryDirectory(dir=CACHE) as directory:
        shades = Path(directory) / "reference.shades"
        shades.write_bytes(mooneye.reference_frame(reference.read_bytes()))
        return subprocess.run(
            ["cargo", "run", "--locked", "--release", "-p", "gb-core",
             "--example", "framebuffer", "--", rom, shades, "30"],
            cwd=ROOT,
        ).returncode


def main():
    if len(sys.argv) != 1:
        sys.exit("Usage: python3 scripts/verify_dmg.py")
    blargg = subprocess.run(
        ["cargo", "test", "--locked", "--workspace"],
        cwd=ROOT,
        env={**os.environ, "GBTERM_BLARGG_DIR": str(blargg_fixtures())},
    ).returncode
    results = [blargg, mooneye.main(), acid2()]
    return 1 if any(results) else 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, ValueError, tarfile.TarError) as error:
        sys.exit(f"DMG verification: {error}")
