#!/usr/bin/env python3
"""Review regressions in the real macOS Vela window; no browser or OS proxy.
Build: npm run build; cargo build -p vela --locked --features tray-smoke,tauri/custom-protocol
Uses temporary data, a loopback WebDAV, and an isolated credential service.
"""
import argparse
import http.server
import json
import os
from pathlib import Path
import subprocess
import tempfile
import threading
import time

ROOT = Path(__file__).resolve().parents[1]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--out', type=Path, required=True)
    parser.add_argument('--driver', type=Path, help='Reuse a compiled native Accessibility driver')
    parser.add_argument('--allow-missing-screenshots', action='store_true', help='Record screenshot capture failures and continue native functional checks')
    parser.add_argument('--binary', type=Path, default=ROOT / 'target/debug/vela', help='Use a fixed native binary built with tray-smoke and tauri/custom-protocol')
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)
    data = Path(tempfile.mkdtemp(prefix='native-review-', dir=args.out.resolve()))
    driver = args.driver or data / 'accessibility'
    if not args.driver:
        subprocess.run(['swiftc', '-module-cache-path', str(data / 'swift-cache'), str(ROOT / 'scripts/native-accessibility.swift'), '-o', str(driver)], check=True)
    missing_screenshots = []
    delayed = threading.Event()
    request_started = threading.Event()
    release_request = threading.Event()
    checks = []
    sequence = 0
    app = None

    class Dav(http.server.BaseHTTPRequestHandler):
        def log_message(self, *_args):
            pass

        def respond(self, status, body=b''):
            self.send_response(status)
            self.send_header('Content-Length', str(len(body)))
            self.send_header('ETag', '"native-fixture"')
            self.end_headers()
            self.wfile.write(body)

        def do_MKCOL(self):
            self.respond(405)

        def do_GET(self):
            if self.path.endswith('/index.json'):
                if delayed.is_set():
                    delayed.clear()
                    request_started.set()
                    release_request.wait(15)
                self.respond(200, json.dumps({'versions': [], 'history': {'schema': 2, 'keep': 100}}).encode())
            else:
                self.respond(404)

    server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Dav)
    threading.Thread(target=server.serve_forever, daemon=True).start()

    def read(name):
        try:
            return json.loads((data / name).read_text())
        except (OSError, ValueError):
            return None

    def wait(check, timeout=25):
        until = time.monotonic() + timeout
        while time.monotonic() < until:
            if (data / 'fatal.txt').exists():
                raise AssertionError((data / 'fatal.txt').read_text())
            result = check()
            if result:
                return result
            assert app.poll() is None, 'native app exited'
            time.sleep(.1)
        raise AssertionError('native check timed out')

    def command(name, **extra):
        nonlocal sequence
        sequence += 1
        temporary = data / 'request.tmp'
        temporary.write_text(json.dumps(dict(id=sequence, command=name, **extra)))
        temporary.replace(data / 'request.json')
        wait(lambda: (read('ack.json') or {}).get('id') == sequence)

    def ax(*values):
        result = subprocess.run([str(driver), str(app.pid), *values], capture_output=True, text=True, check=True)
        time.sleep(.15)
        return result.stdout

    def rows():
        value = json.loads(ax('dump'))
        assert value['trusted'] and value['postEvents'], 'native Accessibility/event permission required'
        return value['rows']

    def find(label, role=None):
        return next((row for row in rows() if label in [row['title'], row['description']] and (not role or row['role'] == role)), None)

    def evidence(name):
        (data / f'{name}.json').write_text(json.dumps(rows(), ensure_ascii=False, indent=2))
        window = ax('window').strip().splitlines()[0]
        capture = subprocess.run(['screencapture', '-x', '-l', window, str(data / f'{name}.png')], capture_output=True, text=True)
        if capture.returncode:
            missing_screenshots.append(dict(name=name, error=capture.stderr.strip()))
            (data / f'{name}-accessibility.json').write_text(json.dumps(rows(), ensure_ascii=False, indent=2))
            if not args.allow_missing_screenshots:
                raise RuntimeError(capture.stderr.strip())
            print('SCREENSHOT UNAVAILABLE:', name, capture.stderr.strip(), flush=True)

    def passed(name):
        checks.append(name)
        print('PASS:', name, flush=True)

    def policy():
        state = read('state.json') or {}
        return (state.get('globalProxy'), state.get('directOnly'))

    def checked(row):
        return row.get('checked', row.get('value') == '1')

    def input_label(prefix):
        return next((row['title'] or row['description'] for row in rows()
                     if row['role'] == 'AXTextField'
                     and (row['title'].startswith(prefix) or row['description'].startswith(prefix))), None)

    outcome = 'FAIL'
    with (data / 'app.log').open('w') as log:
        app = subprocess.Popen([str(args.binary)], env=dict(os.environ, VELA_TRAY_SMOKE_DIR=str(data), VELA_NATIVE_UI='1'), stdout=log, stderr=log)
        try:
            wait(lambda: (read('native-state.json') or {}).get('visible'))
            ax('key', '53')  # Activate the native window before inspecting it.
            wait(lambda: find('设置'))
            command('shortcuts-save', preferences=dict(show='', connection='', policy='Ctrl+Shift+KeyK'))
            assert read('shortcuts-result.json')['status']['activeCount'] == 1
            ax('press', '设置')
            label = '设置轮换路由模式（分流 → 全局 → 直连）快捷键'
            wait(lambda: (find(label) or {}).get('enabled'))
            before = policy()
            ax('focus', label)
            time.sleep(.25)
            ax('keyglobal', '40')
            wait(lambda: (find(label) or {}).get('value') == 'Ctrl + Shift + K')
            assert policy() == before, 'recording executed the original shortcut action'
            evidence('registered-shortcut-captured')
            passed('Registered shortcut is recorded without executing its action')

            ax('focus', label)
            ax('key', '53')
            assert (find(label) or {}).get('value') == 'Ctrl + Shift + K'
            ax('keyglobal', '40')
            wait(lambda: policy() != before)
            passed('Escape preserves draft and restores the original global action')
            before = policy()
            ax('focus', label)
            ax('press', '概览')
            ax('keyglobal', '40')
            wait(lambda: policy() != before)
            passed('Leaving settings while recording restores the global action')
            command('shortcuts-save', preferences=dict(show='', connection='', policy=''))

            ax('press', '设置')
            wait(lambda: (find('静默启动', 'AXCheckBox') or {}).get('enabled'))
            initial = checked(find('静默启动', 'AXCheckBox'))
            restored = read('state.json')
            restored['silentStart'] = not initial
            snapshots = data / 'snapshots'
            snapshots.mkdir(exist_ok=True)
            (snapshots / 'zz-native-restore.json').write_text(json.dumps(restored))
            ax('press', '数据与同步')
            wait(lambda: (find('自动快照') or {}).get('enabled'))
            ax('press', '自动快照')
            wait(lambda: find('预览'))
            ax('press', '预览')
            wait(lambda: (find('保留快照并恢复') or {}).get('enabled'))
            ax('press', '保留快照并恢复')
            wait(lambda: (read('state.json') or {}).get('silentStart') == (not initial))
            wait(lambda: find('保留快照并恢复') is None)
            ax('press', '通用')
            wait(lambda: (find('静默启动', 'AXCheckBox') or {}).get('enabled'))
            assert checked(find('静默启动', 'AXCheckBox')) == (not initial)
            evidence('restored-launch-settings')
            passed('Restored silent-start state refreshes without leaving SettingsPage')

            ax('press', '数据与同步')
            wait(lambda: input_label('WebDAV 专用目录地址'))
            ax('fill', input_label('WebDAV 专用目录地址'), f'http://127.0.0.1:{server.server_port}/library/')
            ax('fill', input_label('用户名'), 'native-fixture')
            ax('fill', input_label('WebDAV 登录密码'), 'synthetic-native-password')
            ax('press', '保存同步设置')
            wait(lambda: (find('云端历史') or {}).get('enabled'))
            delayed.set()
            ax('press', '云端历史')
            wait(request_started.is_set)
            # The history button sits below the provider tabs. WKWebView only
            # exposes some controls while visible, so scroll up first. On macOS,
            # aria-pressed buttons are AXCheckBox controls, not AXButton.
            ax('key', '116')  # Page Up inside the current settings scroller.
            ax('key', '116')
            pending_rows = rows()
            (data / 'pending-history.json').write_text(json.dumps(pending_rows, ensure_ascii=False, indent=2))
            for label in ['WebDAV', 'iCloud Drive']:
                provider = next((row for row in pending_rows
                                 if label in [row['title'], row['description']]
                                 and row['role'] != 'AXStaticText'), None)
                assert provider is not None, f'provider control unavailable: {label}'
                assert not provider['enabled'], f'provider switch active while loading: {label}'
            release_request.set()
            wait(lambda: any('WebDAV ·' in row['value'] for row in rows()))
            history_rows = rows()
            assert any(row['value'] == '100' for row in history_rows)
            assert any('保留设置 最近 100 次' in row['title'] for row in history_rows)
            evidence('provider-bound-cloud-history')
            passed('Pending history disables provider switching and returns matching WebDAV summary')
            outcome = 'PASS'
        finally:
            release_request.set()
            if outcome != 'PASS' and app.poll() is None:
                try:
                    evidence('failure')
                except Exception:
                    pass
            if app.poll() is None:
                try:
                    command('shortcuts-save', preferences=dict(show='', connection='', policy=''))
                    command('exit-for-restart')
                    app.wait(timeout=15)
                except Exception:
                    app.terminate()
                    try:
                        app.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        app.kill()
                        app.wait(timeout=5)
            server.shutdown()
            server.server_close()
            # Only this run's dedicated test credential service is touched.
            for account in ['webdav-password', 'encryption-password']:
                subprocess.run(['security', 'delete-generic-password', '-s', f'app.vela.native-test.{data.name}', '-a', account], capture_output=True)
            report = dict(status=outcome, checks=checks, missingScreenshots=missing_screenshots, data=str(data), native=True)
            (data / 'report.json').write_text(json.dumps(report, ensure_ascii=False, indent=2))
            print(json.dumps(report, ensure_ascii=False, indent=2), flush=True)


if __name__ == '__main__':
    main()
