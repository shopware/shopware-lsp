#!/usr/bin/env python3
"""Unit tests for the PhpStorm release manifest and native distribution checks."""
import hashlib
import io
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
import zipfile

SCRIPTS_DIR = Path(__file__).resolve().parent
WRITE_MANIFEST = SCRIPTS_DIR / 'write-lsp-manifest.py'
CHECK_NATIVE = SCRIPTS_DIR / 'check-native-distributions.py'
TARGETS = [
    ('mac-arm64', 'darwin-arm64'),
    ('mac-x86_64', 'darwin-x64'),
    ('linux-arm64', 'linux-arm64'),
    ('linux-x86_64', 'linux-x64'),
    ('windows-x86_64', 'win32-x64'),
]


def make_vsix_dir(root: Path, version: str, *, pre_release: bool) -> dict[str, tuple[str, str]]:
    infix = '-pre-release' if pre_release else ''
    entries: dict[str, tuple[str, str]] = {}
    lines = []
    for target, vsce in TARGETS:
        name = f'shopware-lsp-{version}{infix}-{vsce}.vsix'
        payload = f'vsix:{version}:{target}'.encode()
        (root / name).write_bytes(payload)
        digest = hashlib.sha256(payload).hexdigest()
        entries[target] = (name, digest)
        lines.append(f'{digest}  {name}')
    # Include extra VS Code-only targets like alpine-x64 to ensure they are ignored cleanly.
    extra_name = f'shopware-lsp-{version}{infix}-alpine-x64.vsix'
    extra_payload = b'alpine-only'
    (root / extra_name).write_bytes(extra_payload)
    lines.append(f'{hashlib.sha256(extra_payload).hexdigest()}  {extra_name}')
    (root / 'SHA256SUMS').write_text('\n'.join(lines) + '\n', encoding='utf-8')
    return entries


def make_native_archives(root: Path, plugin_version: str, server_version: str) -> None:
    for target, _ in TARGETS:
        os_name, arch = target.split('-', 1)
        binary_name = 'shopware-lsp.exe' if os_name == 'windows' else 'shopware-lsp'
        binary_bytes = f'bin:{server_version}:{target}'.encode()
        binary_sha = hashlib.sha256(binary_bytes).hexdigest()

        jar_buffer = io.BytesIO()
        with zipfile.ZipFile(jar_buffer, 'w') as jar:
            jar.writestr(
                'META-INF/plugin.xml',
                (
                    '<idea-plugin>'
                    '<id>de.shyim.shopware6</id>'
                    f'<version>{plugin_version}-{target}</version>'
                    '<depends>com.intellij.modules.lsp</depends>'
                    f'<depends>com.intellij.modules.os.{os_name}</depends>'
                    f'<depends>com.intellij.modules.arch.{arch}</depends>'
                    '<extensions defaultExtensionNs="com.intellij">'
                    '<platform.lsp.integrationProvider implementation="de.shyim.shopware6.lsp.ShopwareLspIntegration"/>'
                    '</extensions>'
                    '</idea-plugin>'
                ),
            )

        archive_path = root / f'shopware6-phpstorm-plugin-{plugin_version}-{target}.zip'
        with zipfile.ZipFile(archive_path, 'w') as archive:
            archive.writestr(f'shopware6-phpstorm-plugin/lib/plugin.jar', jar_buffer.getvalue())
            archive.writestr(f'shopware6-phpstorm-plugin/shopware-lsp/{target}/{binary_name}', binary_bytes)
            archive.writestr(f'shopware6-phpstorm-plugin/shopware-lsp/{target}/sha256.txt', binary_sha + '\n')
            archive.writestr(f'shopware6-phpstorm-plugin/shopware-lsp/{target}/version.txt', server_version + '\n')
            archive.writestr('shopware6-phpstorm-plugin/shopware-lsp/entityDesignerWebview.js', b'console.log("ok");')


class PhpStormPackagingTest(unittest.TestCase):
    def test_write_manifest_for_stable_and_prerelease_vsix(self) -> None:
        for version, pre_release in [('0.4.1', False), ('0.5.0', True)]:
            with self.subTest(version=version, pre_release=pre_release), tempfile.TemporaryDirectory() as tmp:
                tmp_path = Path(tmp)
                expected = make_vsix_dir(tmp_path, version, pre_release=pre_release)
                manifest_path = tmp_path / 'out/shopware-lsp.properties'
                cmd = [
                    sys.executable,
                    str(WRITE_MANIFEST),
                    '--version',
                    version,
                    '--vsix-dir',
                    str(tmp_path),
                    '--output',
                    str(manifest_path),
                ]
                if pre_release:
                    cmd.append('--pre-release')
                subprocess.run(cmd, check=True)
                parsed = dict(
                    line.split('=', 1)
                    for line in manifest_path.read_text(encoding='utf-8').splitlines()
                    if '=' in line and not line.startswith('#')
                )
                self.assertEqual(parsed['version'], version)
                self.assertEqual(parsed['targets'], ','.join(target for target, _ in TARGETS))
                for target, (asset, digest) in expected.items():
                    self.assertEqual(parsed[f'{target}.asset'], asset)
                    self.assertEqual(parsed[f'{target}.sha256'], digest)

    def test_write_manifest_rejects_corrupted_vsix_and_missing_target(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            entries = make_vsix_dir(tmp_path, '0.4.1', pre_release=False)
            asset, _ = entries['linux-x86_64']
            (tmp_path / asset).write_bytes(b'tampered')
            result = subprocess.run(
                [
                    sys.executable,
                    str(WRITE_MANIFEST),
                    '--version',
                    '0.4.1',
                    '--vsix-dir',
                    str(tmp_path),
                    '--output',
                    str(tmp_path / 'manifest.properties'),
                ],
                capture_output=True,
                text=True,
            )
            self.assertNotEqual(result.returncode, 0)
            self.assertIn('Checksum mismatch', result.stderr)

            # Wrong --pre-release flag fails because filenames do not match.
            result = subprocess.run(
                [
                    sys.executable,
                    str(WRITE_MANIFEST),
                    '--version',
                    '0.4.1',
                    '--pre-release',
                    '--vsix-dir',
                    str(tmp_path),
                    '--output',
                    str(tmp_path / 'manifest.properties'),
                ],
                capture_output=True,
                text=True,
            )
            self.assertNotEqual(result.returncode, 0)
            self.assertIn('Missing', result.stderr)

    def test_check_native_distributions_with_custom_manifest_and_plugin_version(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            vsix_dir = tmp_path / 'vsix'
            vsix_dir.mkdir()
            make_vsix_dir(vsix_dir, '0.4.1', pre_release=False)
            manifest_path = tmp_path / 'shopware-lsp.properties'
            subprocess.run(
                [
                    sys.executable,
                    str(WRITE_MANIFEST),
                    '--version',
                    '0.4.1',
                    '--vsix-dir',
                    str(vsix_dir),
                    '--output',
                    str(manifest_path),
                ],
                check=True,
            )

            dist_dir = tmp_path / 'dist'
            dist_dir.mkdir()
            make_native_archives(dist_dir, '0.4.1-eap', '0.4.1')

            subprocess.run(
                [
                    sys.executable,
                    str(CHECK_NATIVE),
                    str(dist_dir),
                    '--manifest',
                    str(manifest_path),
                    '--plugin-version',
                    '0.4.1-eap',
                ],
                check=True,
                capture_output=True,
                text=True,
            )

            # Mismatched --plugin-version must fail.
            wrong_plugin = subprocess.run(
                [
                    sys.executable,
                    str(CHECK_NATIVE),
                    str(dist_dir),
                    '--manifest',
                    str(manifest_path),
                    '--plugin-version',
                    '0.4.2-eap',
                ],
                capture_output=True,
                text=True,
            )
            self.assertNotEqual(wrong_plugin.returncode, 0)

            # Mismatched server version in manifest must fail.
            manifest_path.write_text('version=0.4.0\n', encoding='utf-8')
            wrong_server = subprocess.run(
                [
                    sys.executable,
                    str(CHECK_NATIVE),
                    str(dist_dir),
                    '--manifest',
                    str(manifest_path),
                    '--plugin-version',
                    '0.4.1-eap',
                ],
                capture_output=True,
                text=True,
            )
            self.assertNotEqual(wrong_server.returncode, 0)


if __name__ == '__main__':
    unittest.main()
