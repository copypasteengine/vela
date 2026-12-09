#!/usr/bin/env python3
"""Real macOS Vela connection controls against live Mihomo TCP streams.

The native fixture only starts the core on an isolated loopback port. Every
search, expand, rule draft, selection and close uses OS Accessibility input.
"""
import argparse
import http.server
import json
import os
from pathlib import Path
import socket
import subprocess
import tempfile
import threading
import time

ROOT = Path(__file__).resolve().parents[1]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--out', type=Path, required=True)
    parser.add_argument('--driver', type=Path, required=True)
    parser.add_argument('--binary', type=Path, default=ROOT / 'target/debug/vela', help='Use a fixed native binary built with tray-smoke and tauri/custom-protocol')
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=False)
    data = args.out / 'client'
    data.mkdir()
    (data / 'state.json').write_text(json.dumps(dict(nodes=[], subscriptions=[], rules=[], directOnly=True, coreAutoCheck=False, coreAutoUpdate=False)))
    checks, clients = [], []
    sequence = 0
    stop = threading.Event()
    sent = [0]

    class Handler(http.server.BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass

        def do_GET(self):
            self.send_response(200)
            self.send_header('Content-Length', str(32 * 1024 * 1024))
            self.end_headers()
            try:
                for _ in range(8192):
                    if stop.is_set():
                        return
                    self.wfile.write(b'native-stream-' + bytes(4082))
                    self.wfile.flush()
                    sent[0] += 4096
                    time.sleep(.04)
            except (ConnectionError, OSError):
                pass

    server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    app = None

    def read(name):
        try:
            return json.loads((data / name).read_text())
        except (OSError, ValueError):
            return {}

    def wait(predicate, timeout=25):
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            assert app.poll() is None, 'native client exited'
            value = predicate()
            if value:
                return value
            time.sleep(.15)
        raise AssertionError('live native connection check timed out')

    def ax(*values):
        result = subprocess.run([str(args.driver), str(app.pid), *values], capture_output=True, text=True, timeout=20)
        assert result.returncode == 0, (values, result.stdout, result.stderr)
        time.sleep(.15)
        return result.stdout

    def rows():
        return json.loads(ax('dump'))['rows']

    def find(label):
        return next((r for r in rows() if label in (r['title'], r['description']) and r['role'] not in ['AXHeading', 'AXStaticText']), None)

    def press(label):
        row = wait(lambda: (r if (r := find(label)) and r['enabled'] else None))
        ax('press-index', str(row['index']))

    def command(name):
        nonlocal sequence
        sequence += 1
        (data / 'request.tmp').write_text(json.dumps(dict(id=sequence, command=name)))
        (data / 'request.tmp').replace(data / 'request.json')
        wait(lambda: read('ack.json').get('id') == sequence)

    def evidence(name):
        (args.out / f'{name}.json').write_text(json.dumps(rows(), ensure_ascii=False, indent=2))

    def passed(name):
        checks.append(name)
        print('PASS:', name, flush=True)

    def stream():
        port = read('core.json')['port']
        client = socket.create_connection(('127.0.0.1', port), timeout=5)
        clients.append(client)
        client.settimeout(3)
        client.sendall(f'GET http://127.0.0.1:{server.server_port}/native-stream HTTP/1.1\r\nHost: 127.0.0.1:{server.server_port}\r\nConnection: close\r\n\r\n'.encode())
        assert b'200' in client.recv(4096)
        return client

    def ended(client):
        # Drain any buffered bytes, then prove that closing from the UI actually
        # terminated the TCP stream instead of merely removing its visible row.
        client.settimeout(1)
        until = time.monotonic() + 8
        while time.monotonic() < until:
            try:
                if not client.recv(65536):
                    return True
            except (ConnectionResetError, BrokenPipeError):
                return True
            except socket.timeout:
                pass
        return False

    outcome = 'FAIL'
    with (args.out / 'app.log').open('w') as log:
        app = subprocess.Popen([str(args.binary)], env=dict(os.environ, VELA_TRAY_SMOKE_DIR=str(data.resolve()), VELA_NATIVE_UI='1'), stdout=log, stderr=log)
        try:
            wait(lambda: read('native-state.json').get('visible'))
            command('start-core')
            first = stream()
            press('连接')
            wait(lambda: any(str(server.server_port) in r['title'] and r['role'] == 'AXButton' for r in rows()))
            ax('fill', '搜索活动连接', 'no-native-match')
            wait(lambda: not any(str(server.server_port) in r['title'] and r['role'] == 'AXButton' for r in rows()))
            ax('fill', '搜索活动连接', str(server.server_port))
            target = wait(lambda: next((r for r in rows() if str(server.server_port) in r['title'] and r['role'] == 'AXButton'), None))
            ax('press-index', str(target['index']))
            wait(lambda: find('结束此连接'))
            evidence('live-expanded-connection')
            passed('Real TCP stream appears in native connection list; search filters and detail expansion work')
            press('按 IP 创建规则')
            wait(lambda: any(r['role'] == 'AXTextField' and r['title'].startswith('匹配内容') for r in rows()))
            assert any(r['value'] == '127.0.0.1/32' for r in rows()), 'connection rule draft has wrong destination'
            press('取消')
            assert not read('state.json').get('rules')
            passed('Create rule from actual connection pre-fills destination; cancelling does not save')
            press('结束此连接')
            assert ended(first), 'UI close did not terminate the real TCP socket'
            passed('End this connection terminates the actual TCP stream')

            second, third = stream(), stream()
            press('批量')
            wait(lambda: len([r for r in rows() if r['role'] == 'AXCheckBox' and r['title'].startswith('选择连接 ')]) >= 2)
            press('选中本页连接')
            press('结束选中连接')
            wait(lambda: find('结束连接'))
            evidence('batch-close-preview')
            press('取消')
            assert second.recv(4096) and third.recv(4096)
            passed('Batch close cancellation leaves both actual streams alive')
            press('结束选中连接')
            wait(lambda: find('结束连接'))
            press('结束连接')
            assert ended(second) and ended(third), 'batch close left a real stream running'
            passed('Confirmed batch close terminates both actual TCP streams')
            evidence('connections-after-close')
            label = wait(lambda: next((r['title'] for r in rows() if r['role'] == 'AXButton' and r['title'].startswith(('断开', '已连接'))), None))
            ax('press', label)
            wait(lambda: read('native-state.json').get('connected') is False)
            passed('Native disconnect stops the real Mihomo runtime')
            outcome = 'PASS'
        finally:
            try:
                evidence('final' if outcome == 'PASS' else 'failure')
            except Exception:
                pass
            stop.set()
            for client in clients:
                client.close()
            server.shutdown()
            server.server_close()
            if app.poll() is None:
                try:
                    command('exit-for-restart')
                    app.wait(timeout=15)
                except Exception:
                    app.terminate()
                    app.wait(timeout=10)
            (args.out / 'report.json').write_text(json.dumps(dict(result=outcome, checks=checks, actualOriginBytes=sent[0], method='native macOS AX + real Mihomo + actual TCP streams; isolated data, no OS proxy changes'), ensure_ascii=False, indent=2))
    if outcome != 'PASS':
        raise SystemExit(1)


if __name__ == '__main__':
    main()
