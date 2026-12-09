"""Run gbterm's pinned DMG verification suite from a clean checkout."""

import hashlib
import os
from pathlib import Path
import struct
import subprocess
import sys
import tarfile
import tempfile
from urllib.parse import quote
import zipfile
import zlib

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


def compare_framebuffer(rom, reference, capture, scanline=None, display=None):
    with tempfile.TemporaryDirectory(dir=CACHE) as directory:
        shades = Path(directory) / "reference.shades"
        shades.write_bytes(mooneye.reference_frame(reference.read_bytes()))
        command = [
            "cargo", "run", "--locked", "--release", "-p", "gb-core",
            "--example", "framebuffer",
        ]
        if scanline is not None:
            command.extend(["--features", "scanline-trace"])
        command.append("--")
        if display is not None:
            command.extend(["--display", display])
        command.extend([rom, shades, capture])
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


def mealybug_cases(selected):
    cases = {}
    for line in (ROOT / "scripts" / "mealybug-dmg.tsv").read_text().splitlines():
        name, rom_sha, blob_sha, cpu_b_sha = line.split("\t")
        if name in cases:
            raise ValueError(f"duplicate Mealybug case: {name}")
        references = {"DMG-blob": blob_sha}
        if cpu_b_sha != "-":
            references["DMG-CPU B"] = cpu_b_sha
        cases[name] = rom_sha, references
    if len(cases) != 24 or sum(len(refs) for _, refs in cases.values()) != 26:
        raise ValueError("expected 24 Mealybug DMG ROMs with 26 references in the pinned manifest")
    if selected is not None:
        if selected not in cases:
            raise ValueError(f"unknown Mealybug case: {selected}")
        return {selected: cases[selected]}
    return cases


def capture_mealybug(rom, display):
    with tempfile.TemporaryDirectory(dir=CACHE) as directory:
        output = Path(directory) / "actual.shades"
        command = [
            "cargo", "run", "--quiet", "--locked", "--release", "-p", "gb-core",
            "--example", "framebuffer", "--", "--display", display, "--capture-breakpoint", rom, output,
        ]
        subprocess.run(command, cwd=ROOT, check=True)
        actual = output.read_bytes()
        if len(actual) != 160 * 144:
            raise ValueError("incomplete framebuffer capture")
        return actual


def mealybug(selected=None, scanline=None, trace_target=None):
    passed = total = 0
    for name, (rom_sha, references) in mealybug_cases(selected).items():
        if scanline is not None:
            target = trace_target or ("DMG-CPU B" if "DMG-CPU B" in references else "DMG-blob")
            if target not in references:
                raise ValueError(f"no {target} reference for {name}")
            references = {target: references[target]}
        total += len(references)
        try:
            rom = mealybug_rom(name + ".gb", rom_sha)
        except (OSError, ValueError, KeyError, zipfile.BadZipFile, subprocess.CalledProcessError) as error:
            for target in references:
                print(f"ERROR {target} {name} ({error})", flush=True)
            continue

        for target, sha in references.items():
            try:
                display = {"DMG-blob": "blob", "DMG-CPU B": "cpu-b"}[target]
                reference = mooneye.download(
                    name + ".png", f"{MEALYBUG_SOURCE}/expected/{quote(target)}/{name}.png",
                    sha, cache=CACHE / target,
                )
                if scanline is not None:
                    return compare_framebuffer(rom, reference, "breakpoint", scanline, display)
                actual = capture_mealybug(rom, display)
                expected = mooneye.reference_frame(reference.read_bytes())
                differences = sum(a != b for a, b in zip(actual, expected))
                if differences:
                    print(f"FAIL {target} {name} ({differences} different pixels)", flush=True)
                else:
                    passed += 1
                    print(f"PASS {target} {name}", flush=True)
            except (OSError, ValueError, zlib.error, struct.error, subprocess.CalledProcessError) as error:
                print(f"ERROR {target} {name} ({error})", flush=True)

    print(f"Mealybug DMG: {passed}/{total} exact matches", flush=True)
    return int(passed != total)


def main():
    if len(sys.argv) in (4, 5) and sys.argv[1] == "--trace-mealybug":
        target = sys.argv[4] if len(sys.argv) == 5 else None
        return mealybug(sys.argv[2], sys.argv[3], target)
    if len(sys.argv) in (2, 3) and sys.argv[1] == "--mealybug":
        return mealybug(sys.argv[2] if len(sys.argv) == 3 else None)
    if len(sys.argv) != 1:
        sys.exit("Usage: verify_dmg.py [--mealybug [CASE] | --trace-mealybug CASE LY [TARGET]]")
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
