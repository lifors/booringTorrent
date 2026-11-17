#!/usr/bin/env python3
"""Exercise the real installer with an isolated QA identity, never the user's client."""
import argparse
import ctypes
import importlib.util
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import winreg

ROOT = Path(__file__).resolve().parents[1]
PRODUCT = 'BoringTorrentInstallerQA'
UNINSTALL = rf'Software\Microsoft\Windows\CurrentVersion\Uninstall\{PRODUCT}_is1'


def read(key, name=''):
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, key, 0, winreg.KEY_READ | winreg.KEY_WOW64_64KEY) as handle:
            return winreg.QueryValueEx(handle, name)[0]
    except FileNotFoundError:
        return None


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--payload', type=Path, required=True)
    parser.add_argument('--iscc', required=True)
    args = parser.parse_args()
    if read(UNINSTALL, 'DisplayName') is not None:
        raise SystemExit('An existing QA installation must be removed first.')
    spec = importlib.util.spec_from_file_location('build_windows', ROOT / 'scripts/build-windows.py')
    build = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(build)
    report_root = ROOT / 'output/windows-installer-tests'
    report_root.mkdir(parents=True, exist_ok=True)
    work = Path(tempfile.mkdtemp(prefix='lifecycle-', dir=report_root))
    installation = work / 'Приложение с пробелами'
    versions = ('0.1.0', '0.1.1')
    setups = {}
    for version in versions:
        build.run(args.iscc, f'/DAppVersion={version}', f'/DSourceDir={args.payload.resolve()}',
                  f'/DOutputDir={work}', '/DTestBuild=1', ROOT / 'installer/windows.iss')
        setups[version] = work / f'{PRODUCT}-{version}-windows-x64-setup.exe'

    def setup(version, tasks='', success=True):
        result = subprocess.run([str(setups[version]), '/VERYSILENT', '/SUPPRESSMSGBOXES',
                                 '/NORESTART', '/SP-', '/LANG=russian', f'/DIR={installation}',
                                 f'/TASKS={tasks}', f'/LOG={work / (version + "-setup.log")}'], timeout=90)
        assert (result.returncode == 0) == success, (version, result.returncode, success)

    def uninstall():
        uninstaller = installation / 'uninstall/unins000.exe'
        if uninstaller.exists() and read(UNINSTALL, 'DisplayName') is not None:
            result = subprocess.run([str(uninstaller), '/VERYSILENT', '/SUPPRESSMSGBOXES',
                                     '/NORESTART', f'/LOG={work / "uninstall.log"}'], timeout=90)
            assert result.returncode == 0, result.returncode
            deadline = time.monotonic() + 15
            while read(UNINSTALL, 'DisplayName') is not None and time.monotonic() < deadline:
                time.sleep(0.1)

    results = []
    try:
        setup('0.1.0', 'desktopicon,autostart')
        assert (installation / 'BoringTorrent.exe').is_file()
        assert read(UNINSTALL, 'DisplayVersion') == '0.1.0'
        expected = f'"{installation}\\BoringTorrent.exe" "%1"'
        for handler in ('Torrent', 'Magnet'):
            assert read(rf'Software\Classes\{PRODUCT}.{handler}\shell\open\command') == expected
        assert read(rf'Software\{PRODUCT}\Capabilities\URLAssociations', 'magnet') == PRODUCT + '.Magnet'
        assert read(r'Software\Microsoft\Windows\CurrentVersion\Run', PRODUCT) == f'"{installation}\\BoringTorrent.exe"'
        results.append('fresh install: Unicode/spaces, registered handlers, optional autostart')
        marker = installation / 'keep-user-file.txt'
        marker.write_text('must survive reinstall and uninstall', encoding='utf-8')

        # A real named mutex verifies both Setup and Uninstall refuse a running client.
        kernel = ctypes.WinDLL('kernel32', use_last_error=True)
        kernel.CreateMutexW.argtypes = [ctypes.c_void_p, ctypes.c_int, ctypes.c_wchar_p]
        kernel.CreateMutexW.restype = ctypes.c_void_p
        kernel.CloseHandle.argtypes = [ctypes.c_void_p]
        mutex = kernel.CreateMutexW(None, False, r'Local\BoringTorrent.Desktop.Running')
        assert mutex
        try:
            setup('0.1.1', success=False)
            result = subprocess.run([str(installation / 'uninstall/unins000.exe'), '/VERYSILENT',
                                     '/SUPPRESSMSGBOXES', '/NORESTART'], timeout=30)
            assert result.returncode != 0
            assert (installation / 'BoringTorrent.exe').exists()
        finally:
            kernel.CloseHandle(mutex)
        results.append('update and uninstall blocked while the client is running')

        setup('0.1.1')
        assert read(UNINSTALL, 'DisplayVersion') == '0.1.1'
        assert read(r'Software\Microsoft\Windows\CurrentVersion\Run', PRODUCT) is None
        assert marker.read_text() == 'must survive reinstall and uninstall'
        results.append('upgrade reuses installation, retains user files, disables deselected autostart')
        setup('0.1.0', success=False)
        assert read(UNINSTALL, 'DisplayVersion') == '0.1.1'
        setup('0.1.1')
        results.append('downgrade rejected; same-version repair succeeds')
        uninstall()
        assert not (installation / 'BoringTorrent.exe').exists()
        assert marker.exists()
        assert read(UNINSTALL, 'DisplayName') is None
        assert read(r'Software\RegisteredApplications', PRODUCT) is None
        assert read(rf'Software\Classes\{PRODUCT}.Magnet\shell\open\command') is None
        assert read(rf'Software\Classes\{PRODUCT}.Torrent\shell\open\command') is None
        results.append('uninstall removes owned files/registration and preserves unrelated files')
    finally:
        uninstall()
    report = work / 'results.json'
    report.write_text(json.dumps({'passed': results}, indent=2, ensure_ascii=False) + '\n', encoding='utf-8')
    print(f'PASS: {len(results)} lifecycle checks. Report: {report}')


if __name__ == '__main__':
    if sys.platform != 'win32':
        raise SystemExit('Windows only.')
    main()
