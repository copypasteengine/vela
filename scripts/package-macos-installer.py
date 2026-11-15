#!/usr/bin/env python3
"""Build an installer that registers each fresh install, upgrade and reinstall."""
import argparse
import pathlib
import plistlib
import re
import shutil
import subprocess
import tempfile
import xml.etree.ElementTree as ET

ROOT = pathlib.Path(__file__).resolve().parent.parent


def run(*args):
    subprocess.run([str(arg) for arg in args], check=True, timeout=180)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("app", type=pathlib.Path)
    parser.add_argument("version")
    parser.add_argument("output", type=pathlib.Path)
    args = parser.parse_args()
    if not re.fullmatch(r"\d+\.\d+\.\d+", args.version):
        parser.error("version must be a numeric release version")
    info = plistlib.loads((args.app / "Contents/Info.plist").read_bytes())
    if info.get("CFBundleIdentifier") != "app.vela.client" or info.get("CFBundleShortVersionString") != args.version:
        parser.error("application identity/version does not match installer")
    run("codesign", "--verify", "--deep", "--strict", args.app)
    args.output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="vela-pkg-") as temp:
        work = pathlib.Path(temp)
        payload = work / "payload"
        run("ditto", args.app, payload / "Vela.app")
        scripts = work / "scripts"
        scripts.mkdir()
        shutil.copyfile(ROOT / "scripts/macos-installer/postinstall", scripts / "postinstall")
        (scripts / "postinstall").chmod(0o755)
        components = work / "components.plist"
        run("pkgbuild", "--analyze", "--root", payload, components)
        bundles = plistlib.loads(components.read_bytes())
        if len(bundles) != 1 or bundles[0]["RootRelativeBundlePath"] != "Vela.app":
            raise RuntimeError("Unexpected bundles in installer payload")
        bundles[0].update(BundleIsRelocatable=False, BundleIsVersionChecked=False,
                          BundleOverwriteAction="upgrade")
        components.write_bytes(plistlib.dumps(bundles))
        component = work / "Vela-component.pkg"
        run("pkgbuild", "--root", payload, "--component-plist", components,
            "--install-location", "/Applications", "--identifier", "app.vela.client.installer",
            "--version", args.version, "--scripts", scripts, "--ownership", "recommended", component)
        requirements = work / "requirements.plist"
        lipo = subprocess.run(
            ["lipo", "-archs", str(args.app / "Contents/MacOS/vela")],
            capture_output=True, text=True, check=True, timeout=60,
        )
        archs = [arch for arch in lipo.stdout.split() if arch in {"arm64", "x86_64"}]
        if not archs:
            raise RuntimeError("无法确定应用架构")
        requirements.write_bytes(plistlib.dumps({"arch": archs, "os": ["12.0"]}))
        distribution = work / "Distribution.xml"
        run("productbuild", "--synthesize", "--product", requirements, "--package", component, distribution)
        tree = ET.parse(distribution)
        root = tree.getroot()
        ET.SubElement(root, "title").text = "Vela"
        ET.SubElement(root, "domains", enable_localSystem="true",
                      enable_currentUserHome="false", enable_anywhere="false")
        root.find("options").set("rootVolumeOnly", "true")
        tree.write(distribution, encoding="utf-8", xml_declaration=True)
        run("productbuild", "--distribution", distribution, "--package-path", work, args.output)
    print("Built macOS installer:", args.output)


if __name__ == "__main__":
    main()
