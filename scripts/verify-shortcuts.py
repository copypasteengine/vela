#!/usr/bin/env python3
"""Native global-hotkey registration/rollback, isolated app data, optional OS key input."""
import argparse
import ctypes as C
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--out', type=Path, required=True)
    parser.add_argument('--keyboard', action='store_true', help='Send Ctrl+Alt+Shift+K through the OS')
    parser.add_argument('--profile-seconds', type=float, default=0, help='Sample this isolated idle window before quitting')
    args = parser.parse_args(); args.out.mkdir(parents=True, exist_ok=True)
    data = Path(tempfile.mkdtemp(prefix='shortcuts-', dir=args.out.resolve()))
    binary = ROOT / 'target/debug' / ('vela.exe' if sys.platform == 'win32' else 'vela')
    seq = 0; checks = []
    def read(name):
        try: return json.loads((data / name).read_text(encoding='utf-8'))
        except (OSError, ValueError): return None
    with (data / 'app.log').open('w', encoding='utf-8') as log:
        app = subprocess.Popen([str(binary)], env=dict(os.environ, VELA_TRAY_SMOKE_DIR=str(data)), stdout=log, stderr=log)
        def wait(predicate):
            deadline = time.monotonic() + 30
            while time.monotonic() < deadline:
                if (data / 'fatal.txt').exists(): raise AssertionError((data / 'fatal.txt').read_text(encoding='utf-8'))
                value = predicate()
                if value: return value
                assert app.poll() is None, 'fixture exited unexpectedly'
                time.sleep(.1)
            raise AssertionError('native fixture timeout')
        def command(name, **values):
            nonlocal seq
            seq += 1
            temp = data / 'request.tmp'; temp.write_text(json.dumps(dict(id=seq, command=name, **values)), encoding='utf-8')
            os.replace(temp, data / 'request.json')
            wait(lambda: (read('ack.json') or {}).get('id') == seq)
        def save(value):
            command('shortcuts-save', preferences=dict(show=value, connection='', policy=''))
            return read('shortcuts-result.json')
        try:
            wait(lambda: (read('native-state.json') or {}).get('visible'))
            command('shortcuts-status')
            assert read('shortcuts-status.json')['available'], 'native global shortcuts unavailable in this session'
            first = save('Ctrl+Alt+Shift+K'); assert first['status']['activeCount'] == 1, first
            command('shortcuts-occupy')
            conflict = save('Ctrl+Alt+Shift+F11'); assert 'error' in conflict, conflict
            command('shortcuts-status'); status = read('shortcuts-status.json')
            assert status['preferences']['show'] == 'Ctrl+Alt+Shift+K' and status['activeCount'] == 1
            assert json.loads((data / 'shortcuts.json').read_text(encoding='utf-8'))['show'] == 'Ctrl+Alt+Shift+K'
            checks.append('OS registration conflict preserves saved and active original binding')
            keyboard_tested = False
            if args.keyboard:
                command('close'); wait(lambda: not (read('native-state.json') or {}).get('visible'))
                try:
                    key()
                    wait(lambda: (read('native-state.json') or {}).get('visible'))
                    keyboard_tested = True
                    checks.append('OS key press restores hidden main window through production handler')
                except PermissionError as error:
                    checks.append('OS key input not tested: ' + str(error))
            assert save('')['status']['activeCount'] == 0
            checks.append('clearing settings unregisters global shortcuts')
            command('network-diagnostics'); checks.append('native route/process/DNS inspection completed without changing system settings')
            if args.profile_seconds > 0:
                subprocess.run([sys.executable, str(ROOT / 'scripts/profile-stability.py'), '--pid', str(app.pid), '--hours', str(args.profile_seconds / 3600), '--interval', '2', '--out', str(data / 'idle-profile')], check=True)
            command('exit-for-restart'); assert app.wait(timeout=15) == 0
            report = dict(checks=checks, result='PASS', keyboardTested=keyboard_tested, scope='Isolated native app; no VPN, proxy or cloud sync changes', data=str(data))
            (args.out / 'report.json').write_text(json.dumps(report, ensure_ascii=False, indent=2), encoding='utf-8'); print(json.dumps(report, indent=2))
        finally:
            if app.poll() is None:
                app.terminate()
                try: app.wait(timeout=8)
                except subprocess.TimeoutExpired: app.kill()


def key():
    if sys.platform == 'win32':
        user = C.windll.user32
        for code in [0x11, 0x12, 0x10, 0x4b]: user.keybd_event(code, 0, 0, 0)
        for code in [0x4b, 0x10, 0x12, 0x11]: user.keybd_event(code, 0, 2, 0)
    elif sys.platform == 'darwin':
        quartz = C.CDLL('/System/Library/Frameworks/ApplicationServices.framework/ApplicationServices')
        quartz.CGPreflightPostEventAccess.restype = C.c_bool
        if not quartz.CGPreflightPostEventAccess(): raise PermissionError('macOS event-posting permission is not granted')
        quartz.CGEventCreateKeyboardEvent.argtypes = [C.c_void_p, C.c_uint16, C.c_bool]; quartz.CGEventCreateKeyboardEvent.restype = C.c_void_p
        quartz.CGEventSetFlags.argtypes = [C.c_void_p, C.c_uint64]; quartz.CGEventPost.argtypes = [C.c_uint32, C.c_void_p]
        quartz.CFRelease.argtypes = [C.c_void_p]
        flags = 0
        keys = [(59, 1 << 18), (58, 1 << 19), (56, 1 << 17), (40, 0)]
        for pressed, sequence in [(True, keys), (False, list(reversed(keys)))]:
            for code, modifier in sequence:
                flags = flags | modifier if pressed else flags & ~modifier
                event = quartz.CGEventCreateKeyboardEvent(None, code, pressed)
                quartz.CGEventSetFlags(event, flags); quartz.CGEventPost(0, event); quartz.CFRelease(event); time.sleep(.05)
    else: subprocess.run(['xdotool', 'key', 'ctrl+alt+shift+k'], check=True)

if __name__ == '__main__': main()
