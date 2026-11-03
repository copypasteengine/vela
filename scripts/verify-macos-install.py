#!/usr/bin/env python3
"""Exercise installation/reinstallation against the real macOS Launchpad index.

Default mode uses a renamed, freshly signed disposable app in ~/Applications.
--system-install is for an empty CI runner and tests the actual PKG in /Applications.
Neither mode edits Launchpad's database or restarts Dock to make a test pass.
"""
import argparse
import hashlib
import json
import pathlib
import plistlib
import sqlite3
import subprocess
import time
import uuid

def run(*args, capture=False, timeout=180):
    result = subprocess.run([str(arg) for arg in args], check=True, timeout=timeout,
                            text=True, stdout=subprocess.PIPE if capture else None)
    return result.stdout.strip() if capture else None


def launchpad_rows(database, bundle_id):
    with sqlite3.connect(database.as_uri() + "?mode=ro", uri=True) as connection:
        return connection.execute(
            "SELECT a.title,a.bundleid,i.type,i.parent_id FROM apps a "
            "JOIN items i ON a.item_id=i.rowid WHERE a.bundleid=?", (bundle_id,)).fetchall()


def wait_for_entry(database, bundle_id, present):
    deadline = time.monotonic() + 90
    while time.monotonic() < deadline:
        rows = launchpad_rows(database, bundle_id)
        if present and len(rows) == 1 and rows[0][2] == 4 and rows[0][3] != 0:
            return rows
        if not present and not rows:
            return rows
        time.sleep(1)
    raise RuntimeError(f"Launchpad did not become {'present' if present else 'absent'} for {bundle_id}: {rows}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("app", type=pathlib.Path)
    parser.add_argument("pkg", type=pathlib.Path, nargs="?")
    parser.add_argument("--system-install", action="store_true")
    parser.add_argument("--evidence-dir", type=pathlib.Path, required=True)
    args = parser.parse_args()
    args.evidence_dir.mkdir(parents=True, exist_ok=True)
    info = plistlib.loads((args.app / "Contents/Info.plist").read_bytes())
    prefix = ["sudo", "-n"] if args.system_install else []
    if args.system_install:
        if not args.pkg:
            parser.error("system installation requires the built PKG")
        target = pathlib.Path("/Applications/PinRoute.app")
        bundle_id = info["CFBundleIdentifier"]
        receipt = subprocess.run(["pkgutil", "--pkg-info", "app.pinroute.client.installer"],
                                 stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        if receipt.returncode == 0:
            parser.error("refusing to replace an existing installer receipt")
    else:
        suffix = uuid.uuid4().hex
        target = pathlib.Path.home() / "Applications" / f"PinRoute Install Check {suffix}.app"
        bundle_id = "app.pinroute.installcheck." + suffix
        target.parent.mkdir(parents=True, exist_ok=True)
    if target.exists() or target.is_symlink():
        parser.error(f"refusing to replace an existing application: {target}")
    cache = pathlib.Path.home() / "Library/Caches/app.pinroute.client/installations" / (
        hashlib.sha256(str(target).encode()).hexdigest() + ".json")
    if cache.exists():
        parser.error("refusing to replace an existing installation cache")
    run("open", "-a", "Launchpad")
    user_dir = pathlib.Path(run("getconf", "DARWIN_USER_DIR", capture=True))
    database = user_dir / "com.apple.dock.launchpad/db/db"
    deadline = time.monotonic() + 30
    while not database.exists() and time.monotonic() < deadline:
        time.sleep(1)
    if not database.is_file():
        raise RuntimeError("A logged-in macOS desktop with Launchpad is required")
    if launchpad_rows(database, bundle_id):
        raise RuntimeError("Refusing to change an existing Launchpad entry")

    report = {"mode": "system-pkg" if args.system_install else "isolated-copy",
              "version": info["CFBundleShortVersionString"], "checks": []}
    owned_identity = None
    installed_receipt = False

    def save():
        (args.evidence_dir / "report.json").write_text(json.dumps(report, indent=2) + "\n")

    def cleanup_app():
        nonlocal owned_identity
        if owned_identity is not None and target.exists():
            stat = target.stat()
            if target.is_symlink() or (stat.st_dev, stat.st_ino) != owned_identity:
                raise RuntimeError("Installed test app was replaced externally; refusing to remove it")
            run(*prefix, "rm", "-rf", target)
            owned_identity = None

    try:
        cases = ["clean-install", "same-version-reinstall"]
        if args.system_install:
            cases.append("copy-after-uninstall-with-existing-cache")
        for index, case in enumerate(cases):
            previous_cache = cache.read_bytes() if cache.exists() else None
            use_pkg = args.system_install and index < 2
            if use_pkg:
                run(*prefix, "installer", "-pkg", args.pkg, "-target", "/", timeout=300)
                installed_receipt = True
            else:
                run(*prefix, "ditto", args.app, target)
            stat = target.stat()
            owned_identity = (stat.st_dev, stat.st_ino)
            if not args.system_install:
                metadata = dict(info)
                metadata.update(CFBundleIdentifier=bundle_id, CFBundleName="PinRoute Install Check",
                                CFBundleDisplayName="PinRoute Install Check")
                (target / "Contents/Info.plist").write_bytes(plistlib.dumps(metadata))
                run("codesign", "--force", "--sign", "-", target)
            if not use_pkg:
                # The exact code called by normal startup, with the old cache retained.
                registration = json.loads(run(target / "Contents/MacOS/pinroute",
                                              "--register-installation", "--if-needed", capture=True))
                if registration["status"] != "registered":
                    raise RuntimeError(f"New installation was skipped: {registration}")
            rows = wait_for_entry(database, bundle_id, True)
            run("codesign", "--verify", "--deep", "--strict", target)
            if not cache.is_file() or previous_cache == cache.read_bytes():
                raise RuntimeError("Reinstallation did not update the installation identity")
            again = json.loads(run(target / "Contents/MacOS/pinroute",
                                   "--register-installation", "--if-needed", capture=True))
            if again["status"] != "already_registered":
                raise RuntimeError(f"Unchanged app repeated registration: {again}")
            report["checks"].append({"case": case, "launchpad": rows,
                                     "signature": "valid", "cacheRetained": previous_cache is not None})
            save()
            print("PASS:", case, "visible in Launchpad; signature valid; installation identity updated", flush=True)
            cleanup_app()
            wait_for_entry(database, bundle_id, False)
            if not cache.exists():
                raise RuntimeError("Uninstall test must retain the registration cache")
        report["result"] = "PASS"
    except Exception as error:
        report["result"] = "FAIL"
        report["error"] = str(error)
        raise
    finally:
        save()
        cleanup_app()
        cache.unlink(missing_ok=True)
        if installed_receipt:
            run(*prefix, "pkgutil", "--forget", "app.pinroute.client.installer")


if __name__ == "__main__":
    main()
