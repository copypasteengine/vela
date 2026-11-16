#!/usr/bin/env python3
"""Install, authenticate, upgrade and uninstall the actual Windows helper service.

For disposable elevated Windows runners only. Refuses an existing installation.
Does not start TUN or change system routes/proxy settings.
"""
import argparse
import ctypes
import json
import os
from pathlib import Path
import secrets
import socket
import struct
import subprocess
import sys
import tempfile
import time


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--bin', type=Path, required=True)
    parser.add_argument('--out', type=Path, required=True)
    args = parser.parse_args()
    if sys.platform != 'win32':
        parser.error('Requires a Windows runner')
    if not ctypes.windll.shell32.IsUserAnAdmin():
        parser.error('Requires an elevated disposable Windows runner')
    args.out.mkdir(parents=True, exist_ok=False)
    program_data = Path(os.environ['ProgramData']) / 'Vela'
    existing = subprocess.run(['sc.exe', 'query', 'VelaHelper'], capture_output=True)
    assert existing.returncode == 1060, 'Refusing to touch an existing or inaccessible VelaHelper service'
    assert not program_data.exists(), 'Refusing to touch existing Vela helper data'
    binary_dir = args.bin.resolve()
    helper = binary_dir / 'vela-helper.exe'
    assert all((binary_dir / name).is_file() for name in ['vela-helper.exe', 'mihomo.exe', 'wintun.dll'])
    checks = []
    attempted = False
    outcome = 'FAIL'

    def command(label, values):
        result = subprocess.run([str(helper), *map(str, values)], capture_output=True, timeout=90)
        (args.out / (label + '.stdout.txt')).write_bytes(result.stdout)
        (args.out / (label + '.stderr.txt')).write_bytes(result.stderr)
        assert result.returncode == 0, f'{label} failed with exit code {result.returncode}; see helper evidence'

    def ping(token):
        deadline = time.monotonic() + 20
        while time.monotonic() < deadline:
            try:
                with socket.create_connection(('127.0.0.1', 47832), timeout=2) as connection:
                    credential = token.encode()
                    body = json.dumps(dict(token=token, command='ping')).encode()
                    connection.sendall(struct.pack('>H', len(credential)) + credential + body)
                    connection.shutdown(socket.SHUT_WR)
                    chunks = []
                    while chunk := connection.recv(65536):
                        chunks.append(chunk)
                    response = json.loads(b''.join(chunks))
                    assert response['ok'], response.get('error')
                    assert response['status']['core_version']
                    return
            except (OSError, ValueError):
                time.sleep(.2)
        raise AssertionError('Installed service did not accept an authenticated ping')

    try:
        with tempfile.TemporaryDirectory(prefix='vela-helper-install-') as temporary:
            for label in ['fresh-install', 'reinstall']:
                token = secrets.token_hex(32)
                token_file = Path(temporary) / 'token.tmp'
                token_file.write_text(token)
                attempted = True
                command(label, ['--install', '--core', binary_dir / 'mihomo.exe', '--token-file', token_file])
                assert not token_file.exists(), 'Install did not consume its token file'
                ping(token)
                assert all((program_data / name).is_file() for name in ['vela-helper.exe', 'mihomo.exe', 'wintun.dll'])
                checks.append(label + ': real service installation and authenticated ping passed')
            outcome = 'PASS'
    finally:
        try:
            if program_data.exists():
                permissions = subprocess.run(['icacls.exe', str(program_data), '/T'], capture_output=True)
                (args.out / 'permissions.txt').write_bytes(permissions.stdout + permissions.stderr)
                log = program_data / 'helper.log'
                if log.exists():
                    try:
                        (args.out / 'helper.log').write_bytes(log.read_bytes())
                    except OSError as error:
                        (args.out / 'helper-log-unavailable.txt').write_text(str(error))
            if attempted:
                command('uninstall', ['--uninstall'])
                removed = subprocess.run(['sc.exe', 'query', 'VelaHelper'], capture_output=True)
                assert removed.returncode == 1060, 'Uninstall left the service registered'
                assert not program_data.exists(), 'Uninstall left helper files behind'
                checks.append('uninstall: service and installed files removed')
        except Exception:
            outcome = 'FAIL'
            raise
        finally:
            report = dict(result=outcome, checks=checks, scope='Real elevated Windows service lifecycle; no UAC dialog or TUN route takeover coverage')
            (args.out / 'report.json').write_text(json.dumps(report, ensure_ascii=False, indent=2))
            print(json.dumps(report, ensure_ascii=False, indent=2))


if __name__ == '__main__':
    main()
