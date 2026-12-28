#!/usr/bin/env python3
"""Generate a verified shopware-lsp.properties manifest from release VSIX packages."""
import argparse
import hashlib
from pathlib import Path
import re

TARGETS = [
    ('mac-arm64', 'darwin-arm64'),
    ('mac-x86_64', 'darwin-x64'),
    ('linux-arm64', 'linux-arm64'),
    ('linux-x86_64', 'linux-x64'),
    ('windows-x86_64', 'win32-x64'),
]
VERSION_RE = re.compile(r'^\d+\.\d+\.\d+$')
SHA256_RE = re.compile(r'^[0-9a-f]{64}$')


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open('rb') as handle:
        for chunk in iter(lambda: handle.read(65536), b''):
            digest.update(chunk)
    return digest.hexdigest()


def parse_checksums(path: Path) -> dict[str, str]:
    checksums: dict[str, str] = {}
    for line_no, raw in enumerate(path.read_text(encoding='utf-8').splitlines(), start=1):
        line = raw.strip()
        if not line:
            continue
        parts = line.split(None, 1)
        if len(parts) != 2:
            raise ValueError(f'Invalid SHA256SUMS line {line_no}: {raw!r}')
        digest, name = parts[0].lower(), parts[1].strip()
        if name.startswith('*'):
            name = name[1:]
        if not SHA256_RE.match(digest):
            raise ValueError(f'Invalid SHA-256 digest on line {line_no}: {digest!r}')
        if name in checksums:
            raise ValueError(f'Duplicate SHA256SUMS entry for {name}')
        checksums[name] = digest
    return checksums


def write_manifest(version: str, vsix_dir: Path, output: Path, *, pre_release: bool) -> None:
    if not VERSION_RE.match(version):
        raise ValueError(f'Expected numeric major.minor.patch version, got {version!r}')
    sums_path = vsix_dir / 'SHA256SUMS'
    if not sums_path.is_file():
        raise FileNotFoundError(f'Missing SHA256SUMS in {vsix_dir}')
    checksums = parse_checksums(sums_path)
    infix = '-pre-release' if pre_release else ''
    lines = [
        f'# Checksums from release {version} SHA256SUMS.',
        f'version={version}',
        'targets=' + ','.join(target for target, _ in TARGETS),
    ]
    for target, vsce_target in TARGETS:
        asset = f'shopware-lsp-{version}{infix}-{vsce_target}.vsix'
        expected = checksums.get(asset)
        if expected is None:
            raise ValueError(f'Missing {asset} in {sums_path}')
        archive = vsix_dir / asset
        if not archive.is_file():
            raise FileNotFoundError(f'Missing VSIX archive: {archive}')
        actual = sha256_file(archive)
        if actual != expected:
            raise ValueError(f'Checksum mismatch for {asset}: expected {expected}, got {actual}')
        lines.append(f'{target}.asset={asset}')
        lines.append(f'{target}.sha256={expected}')
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_text('\n'.join(lines) + '\n', encoding='utf-8')


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--version', required=True, help='Server release version (X.Y.Z)')
    parser.add_argument('--vsix-dir', required=True, type=Path, help='Directory containing *.vsix and SHA256SUMS')
    parser.add_argument('--output', required=True, type=Path, help='Path to write shopware-lsp.properties')
    parser.add_argument('--pre-release', action='store_true', help='Expect -pre-release VSIX filenames')
    args = parser.parse_args()
    write_manifest(args.version, args.vsix_dir, args.output, pre_release=args.pre_release)


if __name__ == '__main__':
    main()
