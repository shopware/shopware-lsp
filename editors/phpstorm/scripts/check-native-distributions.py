#!/usr/bin/env python3
"""Validate native archive routing, executable integrity, and the absence of legacy providers."""
import argparse
import hashlib
import io
from pathlib import Path
import xml.etree.ElementTree as ET
import zipfile

TARGETS = ['mac-arm64', 'mac-x86_64', 'linux-arm64', 'linux-x86_64', 'windows-x86_64']


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('directory', type=Path, help='Directory containing native distribution ZIPs')
    parser.add_argument(
        '--manifest',
        type=Path,
        default=Path(__file__).resolve().parents[1] / 'gradle/shopware-lsp.properties',
        help='Manifest file supplying the expected bundled server version',
    )
    parser.add_argument(
        '--plugin-version',
        help='Expected plugin version prefix before -<target> in META-INF/plugin.xml',
    )
    args = parser.parse_args()

    manifest = dict(
        line.split('=', 1)
        for line in args.manifest.read_text(encoding='utf-8').splitlines()
        if '=' in line and not line.startswith('#')
    )
    for target in TARGETS:
        paths = list(args.directory.glob(f'*-{target}.zip'))
        assert len(paths) == 1, (target, paths)
        with zipfile.ZipFile(paths[0]) as archive:
            names = archive.namelist()
            executables = [
                name
                for name in names
                if '/shopware-lsp/' in name and name.endswith(('/shopware-lsp', '/shopware-lsp.exe'))
            ]
            assert len(executables) == 1 and f'/{target}/' in executables[0], executables
            executable = executables[0]
            expected_binary = 'shopware-lsp.exe' if target.startswith('windows-') else 'shopware-lsp'
            assert executable.endswith('/' + expected_binary), (target, executable)
            prefix = executable.rsplit('/', 1)[0]
            assert hashlib.sha256(archive.read(executable)).hexdigest() == archive.read(prefix + '/sha256.txt').decode().strip()
            assert archive.read(prefix + '/version.txt').decode().strip() == manifest['version']
            assert any(name.endswith('/shopware-lsp/entityDesignerWebview.js') for name in names)
            descriptors = []
            for name in names:
                if name.endswith('.jar'):
                    with zipfile.ZipFile(io.BytesIO(archive.read(name))) as jar:
                        if 'META-INF/plugin.xml' in jar.namelist():
                            descriptor = ET.fromstring(jar.read('META-INF/plugin.xml'))
                            if descriptor.findtext('id') == 'de.shyim.shopware6':
                                descriptors.append(descriptor)
            assert len(descriptors) == 1
            descriptor = descriptors[0]
            version = descriptor.findtext('version')
            if args.plugin_version is not None:
                assert version == f'{args.plugin_version}-{target}', (version, f'{args.plugin_version}-{target}')
            else:
                assert version is not None and version.endswith('-' + target), (version, target)
            os_name, arch = target.split('-', 1)
            dependencies = [item.text for item in descriptor.findall('depends')]
            assert f'com.intellij.modules.os.{os_name}' in dependencies
            assert f'com.intellij.modules.arch.{arch}' in dependencies
            assert 'com.intellij.modules.lsp' in dependencies
            assert descriptor.find('.//platform.lsp.integrationProvider') is not None
            assert descriptor.find('.//fileBasedIndex') is None
            assert descriptor.find('.//completion.contributor') is None
            assert descriptor.find('.//localInspection') is None
        print(f'PASS {target}: routing, checksum, shared designer and LSP-only registrations')


if __name__ == '__main__':
    main()
