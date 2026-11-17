#!/usr/bin/env python3
"""Build a self-contained x64 Windows EXE and an Inno Setup installer."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import tomllib

ROOT = Path(__file__).resolve().parents[1]


def run(*args, **kwargs):
    print('+', ' '.join(map(str, args)), flush=True)
    return subprocess.run(list(map(str, args)), cwd=ROOT, check=True, **kwargs)


def pe_imports(path):
    """Read the PE import directory without depending on Visual Studio/dumpbin."""
    data = Path(path).read_bytes()
    pe = struct.unpack_from('<I', data, 0x3c)[0]
    if data[pe:pe + 4] != b'PE\0\0':
        raise ValueError('Not a PE executable')
    machine, sections = struct.unpack_from('<HH', data, pe + 4)
    optional_size = struct.unpack_from('<H', data, pe + 20)[0]
    optional = pe + 24
    if machine != 0x8664 or struct.unpack_from('<H', data, optional)[0] != 0x20b:
        raise ValueError('Expected an x86-64 PE32+ executable')
    if struct.unpack_from('<H', data, optional + 68)[0] != 2:
        raise ValueError('Expected a Windows GUI executable (release build)')
    table = optional + optional_size

    def offset(rva):
        for index in range(sections):
            section = table + index * 40
            size, address, raw_size, raw = struct.unpack_from('<IIII', data, section + 8)
            if address <= rva < address + max(size, raw_size):
                return raw + rva - address
        raise ValueError(f'Invalid PE RVA: {rva:x}')

    imports = []
    import_rva = struct.unpack_from('<I', data, optional + 112 + 8)[0]
    cursor = offset(import_rva)
    while any(data[cursor:cursor + 20]):
        name = offset(struct.unpack_from('<I', data, cursor + 12)[0])
        imports.append(data[name:data.index(0, name)].decode('ascii').lower())
        cursor += 20
    # Delay imports need the same dependency check.
    delay_rva = struct.unpack_from('<I', data, optional + 112 + 13 * 8)[0]
    if delay_rva:
        cursor = offset(delay_rva)
        while any(data[cursor:cursor + 32]):
            attributes, name_rva = struct.unpack_from('<II', data, cursor)
            if attributes != 1:
                raise ValueError('Unsupported delay-import address format')
            name = offset(name_rva)
            imports.append(data[name:data.index(0, name)].decode('ascii').lower())
            cursor += 32
    return sorted(set(imports))


SYSTEM_DLLS = set('''advapi32.dll avrt.dll bcrypt.dll bcryptprimitives.dll cfgmgr32.dll comctl32.dll
comdlg32.dll credui.dll crypt32.dll cryptbase.dll cryptsp.dll d3d11.dll d3d12.dll
dcomp.dll dbghelp.dll dwmapi.dll dwrite.dll dxgi.dll gdi32.dll hid.dll imm32.dll
iphlpapi.dll kernel32.dll mpr.dll msimg32.dll msvcrt.dll ncrypt.dll netapi32.dll
normaliz.dll ntdll.dll ole32.dll oleaut32.dll opengl32.dll powrprof.dll propsys.dll
psapi.dll rpcrt4.dll secur32.dll setupapi.dll shell32.dll shlwapi.dll user32.dll
userenv.dll usp10.dll uxtheme.dll version.dll winhttp.dll wininet.dll winmm.dll
winspool.drv wintrust.dll ws2_32.dll wtsapi32.dll ucrtbase.dll windowscodecs.dll'''.split())


def check_dependencies(binary):
    imports = pe_imports(binary)
    extra = [name for name in imports if name not in SYSTEM_DLLS
             and not name.startswith(('api-ms-win-', 'ext-ms-win-'))]
    if extra:
        raise ValueError(f'Non-system DLLs would be missing on a clean PC: {extra}. Use a static CRT build.')
    return imports


def third_party_notices(metadata):
    """Include declared licenses and license/notice files of the resolved dependencies."""
    blocks = ['BoringTorrent — third-party software notices\n'
              'The following notices cover dependencies in Cargo.lock; some are platform-specific.\n']
    for package in sorted(metadata['packages'], key=lambda p: (p['name'], p['version'])):
        if package.get('source') is None:
            continue
        blocks.append(f"\n{'=' * 72}\n{package['name']} {package['version']}\n"
                      f"License: {package.get('license') or 'See license file'}\n"
                      f"Source: {package.get('repository') or package['source']}\n")
        directory = Path(package['manifest_path']).parent
        candidates = {path for path in directory.iterdir()
                      if path.is_file() and path.name.upper().startswith(('LICENSE', 'LICENCE', 'COPYING', 'NOTICE', 'COPYRIGHT'))}
        if package.get('license_file'):
            candidates.add(directory / package['license_file'])
        for path in sorted(candidates):
            blocks.append(f'\n--- {path.name} ---\n{path.read_text(encoding="utf-8", errors="replace")}\n')
    return '\n'.join(blocks)


def find_iscc(value):
    candidates = [value, shutil.which('ISCC.exe'),
                  ROOT / '.toolchain/installer-tools/inno/ISCC.exe']
    for variable in ('ProgramFiles(x86)', 'ProgramFiles', 'LOCALAPPDATA'):
        base = Path(os.environ.get(variable, '.'))
        for version in ('6', '7'):
            candidates.extend([base / f'Inno Setup {version}/ISCC.exe',
                               base / f'Programs/Inno Setup {version}/ISCC.exe'])
    for path in candidates:
        if path and Path(path).is_file():
            return Path(path).resolve()
    raise SystemExit('Install Inno Setup 6.4+ or pass --iscc PATH.')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--iscc', help='Path to ISCC.exe')
    parser.add_argument('--target', choices=['x86_64-pc-windows-msvc', 'x86_64-pc-windows-gnu'])
    parser.add_argument('--offline', action='store_true')
    parser.add_argument('--test-build', action='store_true', help='Isolated installer identity for lifecycle testing')
    args = parser.parse_args()
    if sys.platform != 'win32':
        raise SystemExit('Run on Windows with Rust and Inno Setup installed.')
    iscc = find_iscc(args.iscc)
    version = tomllib.loads((ROOT / 'desktop/Cargo.toml').read_text())['package']['version']
    if not re.fullmatch(r'\d+\.\d+\.\d+', version) or any(int(v) > 65535 for v in version.split('.')):
        raise SystemExit('Installer requires a three-part numeric version with components <= 65535.')
    target = args.target
    if target is None:
        target = next(line.split(': ', 1)[1] for line in
                      run('rustc', '-vV', capture_output=True, text=True).stdout.splitlines()
                      if line.startswith('host: '))
    if target not in ('x86_64-pc-windows-msvc', 'x86_64-pc-windows-gnu'):
        raise SystemExit('This installer supports x86-64 targets only.')
    env = dict(os.environ)
    if target.endswith('msvc'):
        if env.get('CARGO_ENCODED_RUSTFLAGS'):
            raise SystemExit('Unset CARGO_ENCODED_RUSTFLAGS so the static CRT build flag can be applied.')
        env['RUSTFLAGS'] = env.get('RUSTFLAGS', '') + ' -C target-feature=+crt-static'
    locked = ['--locked'] + (['--offline'] if args.offline else [])
    target_args = ['--target', target] if args.target else []
    run('cargo', 'build', *locked, '--release', '--package', 'torrent-desktop', *target_args, env=env)
    metadata = json.loads(run('cargo', 'metadata', *locked, '--format-version', '1',
                             '--filter-platform', target, capture_output=True, text=True).stdout)
    binary_dir = Path(metadata['target_directory'])
    if args.target:
        binary_dir /= target
    binary = binary_dir / 'release/BoringTorrent.exe'
    dependencies = check_dependencies(binary)
    output_root = ROOT / 'dist/windows'
    output_root.mkdir(parents=True, exist_ok=True)
    output = Path(tempfile.mkdtemp(prefix=f'BoringTorrent-{version}-', dir=output_root))
    stage = output / 'payload'
    stage.mkdir()
    shutil.copy2(binary, stage / binary.name)
    shutil.copy2(ROOT / 'installer/Windows-help.txt', stage / 'Windows-help.txt')
    (stage / 'Third-party-notices.txt').write_text(third_party_notices(metadata), encoding='utf-8-sig')
    # Signing is opt-in; the private key stays in the OS certificate store or signing service.
    # SIGNTOOL_COMMAND uses Inno's $f placeholder, e.g. signtool.exe sign ... $f.
    sign_command = env.get('SIGNTOOL_COMMAND')
    if sign_command:
        if '$f' not in sign_command:
            raise SystemExit('SIGNTOOL_COMMAND must contain the $f filename placeholder.')
        # Windows CreateProcess command line; never run a shell or print signing credentials.
        subprocess.run(sign_command.replace('$f', subprocess.list2cmdline([str(stage / binary.name)])), check=True)
        run('powershell.exe', '-NoProfile', '-NonInteractive', '-Command',
            "if ((Get-AuthenticodeSignature -LiteralPath '" + str(stage / binary.name).replace("'", "''") +
            "').Status -ne 'Valid') { throw 'Application signature verification failed' }")
    run(iscc, f'/DAppVersion={version}', f'/DSourceDir={stage}', f'/DOutputDir={output}',
        *(['/DSigningCommand=1', f'/Srelease={sign_command}'] if sign_command else []),
        *(['/DTestBuild=1'] if args.test_build else []), ROOT / 'installer/windows.iss')
    setup = next(output.glob('*-setup.exe'))
    checksum = hashlib.sha256(setup.read_bytes()).hexdigest()
    (output / 'SHA256SUMS.txt').write_text(f'{checksum}  {setup.name}\n', encoding='ascii')
    (output / 'build-info.json').write_text(json.dumps({
        'version': version, 'target': target, 'installer': setup.name,
        'sha256': checksum, 'imports': dependencies, 'signed': bool(sign_command),
    }, indent=2) + '\n', encoding='utf-8')
    print(f'\nInstaller: {setup}\nSHA256: {checksum}')


if __name__ == '__main__':
    main()
