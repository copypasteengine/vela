#!/usr/bin/env python3
"""Check icon resolution and signatures in the app and both shipped containers."""
import argparse
import pathlib
import subprocess
import tempfile

ROOT = pathlib.Path(__file__).resolve().parent.parent


def run(*args, timeout=120):
    subprocess.run([str(arg) for arg in args], check=True, timeout=timeout)


def verify(app, checker, evidence):
    run("codesign", "--verify", "--deep", "--strict", app)
    run(checker, app, ROOT / "src-tauri/icons/icon.icns", evidence)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("app", type=pathlib.Path)
    parser.add_argument("dmg", type=pathlib.Path)
    parser.add_argument("zip", type=pathlib.Path)
    parser.add_argument("--evidence-dir", type=pathlib.Path, required=True)
    args = parser.parse_args()
    args.evidence_dir.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="pinroute-package-") as temp:
        work = pathlib.Path(temp)
        checker = work / "verify-icon"
        run("xcrun", "swiftc", "-module-cache-path", work / "module-cache",
            ROOT / "scripts/verify-macos-icon.swift", "-o", checker, timeout=180)
        verify(args.app, checker, args.evidence_dir / "app")

        extracted = work / "zip"
        run("ditto", "-x", "-k", args.zip, extracted)
        verify(extracted / "PinRoute.app", checker, args.evidence_dir / "zip")

        mount = work / "dmg"
        mount.mkdir()
        run("hdiutil", "attach", "-readonly", "-nobrowse", "-mountpoint", mount, args.dmg)
        try:
            verify(mount / "PinRoute.app", checker, args.evidence_dir / "dmg")
        finally:
            run("hdiutil", "detach", mount)
    print("PASS: app, ZIP and DMG have valid signatures and resolvable PinRoute icons")


if __name__ == "__main__":
    main()
