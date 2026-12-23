#!/usr/bin/env python3
"""
Generates WinGet v1.10.0 multi-file manifests for vmikhailov.CodeExplorer
from Windows release zip archives (ce-win-x64.zip, ce-win-arm64.zip).

Usage:
  generate-winget-manifests.py <version> <dist_dir> <output_dir>
  generate-winget-manifests.py <version> --sha-x64 <HEX> --sha-arm64 <HEX> <output_dir>
"""
import argparse
import hashlib
import os
import sys


PACKAGE_ID = "vmikhailov.CodeExplorer"
MANIFEST_VERSION = "1.10.0"


def sha256_of(path: str) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        while chunk := f.read(65536):
            h.update(chunk)
    return h.hexdigest().upper()


def main() -> None:
    parser = argparse.ArgumentParser(
        description="Generate WinGet manifests for vmikhailov.CodeExplorer."
    )
    parser.add_argument("version", help="Release version (e.g. 2.5.6 or v2.5.6)")
    parser.add_argument(
        "paths",
        nargs="+",
        help="Either <dist_dir> <output_dir> or <output_dir> when --sha-x64/--sha-arm64 are provided",
    )
    parser.add_argument("--sha-x64", dest="sha_x64", help="SHA256 hex of ce-win-x64.zip")
    parser.add_argument("--sha-arm64", dest="sha_arm64", help="SHA256 hex of ce-win-arm64.zip")
    args = parser.parse_args()

    version = args.version.lstrip("v").strip()

    if args.sha_x64 and args.sha_arm64:
        if len(args.paths) != 1:
            parser.error("Expected <output_dir> when --sha-x64 and --sha-arm64 are provided.")
        out_dir = args.paths[0]
        sha_x64 = args.sha_x64.removeprefix("sha256:").strip().upper()
        sha_arm64 = args.sha_arm64.removeprefix("sha256:").strip().upper()
    else:
        if len(args.paths) != 2:
            parser.error("Expected <dist_dir> <output_dir>.")
        dist_dir, out_dir = args.paths
        sha_x64 = sha256_of(os.path.join(dist_dir, "ce-win-x64.zip"))
        sha_arm64 = sha256_of(os.path.join(dist_dir, "ce-win-arm64.zip"))

    base_url = f"https://github.com/vmikhailov/code-explorer/releases/download/v{version}"
    release_url = f"https://github.com/vmikhailov/code-explorer/releases/tag/v{version}"

    version_yaml = (
        f"# yaml-language-server: $schema=https://aka.ms/winget-manifest.version.{MANIFEST_VERSION}.schema.json\n"
        f"\n"
        f"PackageIdentifier: {PACKAGE_ID}\n"
        f"PackageVersion: {version}\n"
        f"DefaultLocale: en-US\n"
        f"ManifestType: version\n"
        f"ManifestVersion: {MANIFEST_VERSION}\n"
    )

    installer_yaml = (
        f"# yaml-language-server: $schema=https://aka.ms/winget-manifest.installer.{MANIFEST_VERSION}.schema.json\n"
        f"\n"
        f"PackageIdentifier: {PACKAGE_ID}\n"
        f"PackageVersion: {version}\n"
        f"InstallerType: zip\n"
        f"NestedInstallerType: portable\n"
        f"NestedInstallerFiles:\n"
        f"- RelativeFilePath: ce.exe\n"
        f"  PortableCommandAlias: ce\n"
        f"Installers:\n"
        f"- Architecture: x64\n"
        f"  InstallerUrl: {base_url}/ce-win-x64.zip\n"
        f"  InstallerSha256: {sha_x64}\n"
        f"- Architecture: arm64\n"
        f"  InstallerUrl: {base_url}/ce-win-arm64.zip\n"
        f"  InstallerSha256: {sha_arm64}\n"
        f"ManifestType: installer\n"
        f"ManifestVersion: {MANIFEST_VERSION}\n"
    )

    locale_yaml = (
        f"# yaml-language-server: $schema=https://aka.ms/winget-manifest.defaultLocale.{MANIFEST_VERSION}.schema.json\n"
        f"\n"
        f"PackageIdentifier: {PACKAGE_ID}\n"
        f"PackageVersion: {version}\n"
        f"PackageLocale: en-US\n"
        f"Publisher: Viacheslav Mikhailov\n"
        f"PublisherUrl: https://code-explorer.app\n"
        f"PublisherSupportUrl: https://github.com/vmikhailov/code-explorer/issues\n"
        f"PackageName: CodeExplorer\n"
        f"PackageUrl: https://code-explorer.app\n"
        f"License: MIT\n"
        f"LicenseUrl: https://github.com/vmikhailov/code-explorer/blob/main/LICENSE\n"
        f"ShortDescription: Local architecture graph CLI, Cypher query engine, CI invariant gates, and MCP server.\n"
        f"Moniker: ce\n"
        f"Tags:\n"
        f"- architecture\n"
        f"- cli\n"
        f"- code-analysis\n"
        f"- cypher\n"
        f"- developer-tools\n"
        f"- knowledge-graph\n"
        f"- mcp\n"
        f"ReleaseNotesUrl: {release_url}\n"
        f"ManifestType: defaultLocale\n"
        f"ManifestVersion: {MANIFEST_VERSION}\n"
    )

    os.makedirs(out_dir, exist_ok=True)
    files = {
        f"{PACKAGE_ID}.yaml": version_yaml,
        f"{PACKAGE_ID}.installer.yaml": installer_yaml,
        f"{PACKAGE_ID}.locale.en-US.yaml": locale_yaml,
    }
    for name, content in files.items():
        path = os.path.join(out_dir, name)
        with open(path, "w", encoding="utf-8", newline="\n") as f:
            f.write(content)
        print(f"Wrote {path}")


if __name__ == "__main__":
    main()
