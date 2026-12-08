"""Run gbterm's pinned DMG verification suite from a clean checkout."""

import hashlib
import os
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile
from urllib.parse import quote
import zipfile

import mooneye


ROOT = Path(__file__).resolve().parents[1]
CACHE = ROOT / "target" / "dmg-fixtures"
BLARGG_REVISION = "c240dd7d700e5c0b00a7bbba52b53e4ee67b5f15"
MEALYBUG_SOURCE = (
    "https://raw.githubusercontent.com/mattcurrie/mealybug-tearoom-tests/"
    "70e88fb90b59d19dfbb9c3ac36c64105202bb1f4"
)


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
    return compare_framebuffer(rom, reference, "30")


def compare_framebuffer(rom, reference, capture, scanline=None):
    with tempfile.TemporaryDirectory(dir=CACHE) as directory:
        shades = Path(directory) / "reference.shades"
        shades.write_bytes(mooneye.reference_frame(reference.read_bytes()))
        command = [
            "cargo", "run", "--locked", "--release", "-p", "gb-core",
            "--example", "framebuffer",
        ]
        if scanline is not None:
            command.extend(["--features", "scanline-trace"])
        command.extend(["--", rom, shades, capture])
        if scanline is not None:
            command.extend(["--scanline", scanline])
        return subprocess.run(command, cwd=ROOT).returncode


def mealybug_rom(name, sha256):
    rom = CACHE / name
    if rom.is_file() and hashlib.sha256(rom.read_bytes()).hexdigest() == sha256:
        return rom

    archive = mooneye.download(
        "mealybug-tearoom-tests.zip",
        f"{MEALYBUG_SOURCE}/mealybug-tearoom-tests.zip",
        "e2fa6ca96ad48bd64d7297fda042db04c15117a730da3bbd590f139e89b150bd",
        cache=CACHE,
    )
    with zipfile.ZipFile(archive) as roms:
        data = roms.read(name)
    if hashlib.sha256(data).hexdigest() != sha256:
        raise ValueError(f"Mealybug ROM checksum mismatch for {name}")
    with tempfile.TemporaryDirectory(dir=CACHE) as directory:
        temporary = Path(directory) / name
        temporary.write_bytes(data)
        temporary.replace(rom)
    return rom


def mealybug(selected=None, scanline=None):
    ok = True
    for line in (ROOT / "scripts" / "mealybug-dmg.tsv").read_text().splitlines():
        name, rom_sha, reference_sha, status = line.split("\t")
        if selected is not None and name != selected:
            continue
        if status not in ("required", "known-failure"):
            raise ValueError(f"unknown Mealybug status for {name}: {status}")
        rom = mealybug_rom(name + ".gb", rom_sha)
        reference = mooneye.download(
            name + ".png",
            f"{MEALYBUG_SOURCE}/expected/DMG-CPU%20B/{name}.png",
            reference_sha,
            cache=CACHE,
        )
        result = compare_framebuffer(rom, reference, "breakpoint", scanline)
        if selected is not None:
            return result
        if status == "known-failure" and result == 1:
            print(f"Known failure: {rom.name}", flush=True)
        elif result:
            ok = False
        elif status == "known-failure":
            print(f"New pass: {rom.name}; mark it required in the manifest.", flush=True)
            ok = False
    if selected is not None:
        raise ValueError(f"unknown Mealybug case: {selected}")
    return 0 if ok else 1


def main():
    if len(sys.argv) == 4 and sys.argv[1] == "--trace-mealybug":
        return mealybug(selected=sys.argv[2], scanline=sys.argv[3])
    if len(sys.argv) != 1:
        sys.exit("Usage: python3 scripts/verify_dmg.py [--trace-mealybug CASE LY]")
    blargg = subprocess.run(
        ["cargo", "test", "--locked", "--workspace"],
        cwd=ROOT,
        env={**os.environ, "GBTERM_BLARGG_DIR": str(blargg_fixtures())},
    ).returncode
    results = [blargg, mooneye.main(), acid2(), mealybug()]
    return 1 if any(results) else 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, ValueError, tarfile.TarError, zipfile.BadZipFile, KeyError) as error:
        sys.exit(f"DMG verification: {error}")
