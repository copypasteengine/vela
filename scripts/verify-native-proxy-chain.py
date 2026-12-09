#!/usr/bin/env python3
"""Operate the real macOS Tauri client via Accessibility and test actual TCP forwarding.

Build first: npm run build && cargo build -p vela --locked --features tray-smoke,tauri/custom-protocol
Uses isolated settings, HTTP CONNECT entrances, a SOCKS5 exit, public HTTPS exit
verification, and a binary TCP service. No browser, DOM injection or fake probe results.
The opt-in native fixture starts the generated runtime on an explicit loopback port;
it does not change the operating system's proxy or TUN settings.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import select
import socket
import socketserver
import struct
import subprocess
import threading
import time

ROOT = Path(__file__).resolve().parents[1]
GREETING = b'VELA-BINARY\x00'


def receive(connection, count):
    result = b''
    while len(result) < count:
        chunk = connection.recv(count - len(result))
        if not chunk:
            raise ConnectionError(f'connection closed after {len(result)}/{count} bytes')
        result += chunk
    return result


def relay(left, right):
    sent = received = 0
    while True:
        readable, _, _ = select.select([left, right], [], [], 25)
        if not readable:
            break
        for source in readable:
            chunk = source.recv(65536)
            if not chunk:
                return sent, received
            (right if source is left else left).sendall(chunk)
            if source is left:
                sent += len(chunk)
            else:
                received += len(chunk)
    return sent, received


class LocalServer(socketserver.ThreadingTCPServer):
    allow_reuse_address = True
    daemon_threads = True

    def handle_error(self, request, address):
        # Aborted health probes and intentional outage checks close active sockets.
        pass


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--out', type=Path, required=True)
    parser.add_argument('--driver', type=Path, default=Path('/tmp/vela-native-chain-driver'))
    parser.add_argument('--binary', type=Path, default=ROOT / 'target/debug/vela', help='Use a fixed native binary built with tray-smoke and tauri/custom-protocol')
    args = parser.parse_args()
    output = args.out.resolve()
    output.mkdir(parents=True, exist_ok=True)
    data = output / 'client'
    data.mkdir(exist_ok=False)
    events, checks = [], []
    lock = threading.Lock()
    enabled = {'入口 A': True, '入口 B': True}
    servers = []
    app = None
    serial = 0
    current_stage = 'startup'

    def record(**event):
        with lock:
            events.append(dict(at=time.time(), stage=current_stage, **event))

    def start(handler):
        server = LocalServer(('127.0.0.1', 0), handler)
        servers.append(server)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        return server.server_address[1]

    class BinaryService(socketserver.BaseRequestHandler):
        def handle(self):
            self.request.settimeout(15)
            self.request.sendall(GREETING)
            size = struct.unpack('!I', receive(self.request, 4))[0]
            assert 0 < size < 4 * 1024 * 1024
            payload = receive(self.request, size)
            self.request.sendall(payload)
            record(service='binary-target', size=size, sha256=hashlib.sha256(payload).hexdigest())

    target_port = start(BinaryService)
    public_targets = {
        'api.country.is',
        'api.ip.sb',
        'get.geojs.io',
        'ipinfo.io',
        'ipwho.is',
        'www.gstatic.com',
    }

    class SocksExit(socketserver.BaseRequestHandler):
        def handle(self):
            connection = self.request
            connection.settimeout(20)
            version, count = receive(connection, 2)
            assert version == 5 and 0 in receive(connection, count)
            connection.sendall(b'\x05\x00')
            version, command, _, kind = receive(connection, 4)
            assert version == 5 and command == 1
            if kind == 1:
                host = socket.inet_ntoa(receive(connection, 4))
            elif kind == 3:
                host = receive(connection, receive(connection, 1)[0]).decode()
            elif kind == 4:
                host = socket.inet_ntop(socket.AF_INET6, receive(connection, 16))
            else:
                raise AssertionError('unknown SOCKS address type')
            port = struct.unpack('!H', receive(connection, 2))[0]
            # Public traffic is restricted to the real production verifier/health services.
            allowed = (host == '127.0.0.1' and port == target_port) or (host in public_targets and port == 443)
            if not allowed:
                record(service='SOCKS5 exit', denied=f'{host}:{port}')
                connection.sendall(b'\x05\x02\x00\x01' + bytes(6))
                return
            try:
                upstream = socket.create_connection((host, port), timeout=12)
            except OSError as error:
                record(service='SOCKS5 exit', failed=f'{host}:{port}', reason=str(error))
                connection.sendall(b'\x05\x05\x00\x01' + bytes(6))
                return
            with upstream:
                connection.sendall(b'\x05\x00\x00\x01' + bytes(6))
                sent, returned = relay(connection, upstream)
                record(service='SOCKS5 exit', target=f'{host}:{port}', sent=sent, returned=returned)

    exit_port = start(SocksExit)

    def entrance(name):
        class Entrance(socketserver.BaseRequestHandler):
            def handle(self):
                connection = self.request
                connection.settimeout(20)
                header = b''
                while not header.endswith(b'\r\n\r\n'):
                    header += receive(connection, 1)
                    assert len(header) < 16384
                request = header.split(b'\r\n', 1)[0].decode()
                assert request == f'CONNECT 127.0.0.1:{exit_port} HTTP/1.1', request
                if not enabled[name]:
                    record(service=name, denied='intentional outage')
                    connection.sendall(b'HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\n\r\n')
                    return
                with socket.create_connection(('127.0.0.1', exit_port), timeout=5) as upstream:
                    connection.sendall(b'HTTP/1.1 200 Connection Established\r\n\r\n')
                    sent, returned = relay(connection, upstream)
                    record(service=name, target=f'127.0.0.1:{exit_port}', sent=sent, returned=returned)
        return Entrance

    first_port = start(entrance('入口 A'))
    second_port = start(entrance('入口 B'))

    def node(name, protocol, port):
        return dict(id=name, name=name, type=protocol, server='127.0.0.1', port=port,
                    manual=True, proxy=dict(name=name, type=protocol, server='127.0.0.1', port=port))

    # Only seed connection parameters. Every geographic result for a saved chain
    # below must come from the production verifier over the real proxy chain.
    (data / 'state.json').write_text(json.dumps(dict(
        nodes=[node('入口 A', 'http', first_port), node('落地 SOCKS5', 'socks5', exit_port), node('入口 B', 'http', second_port)],
        directOnly=True, globalProxy=False, fallback='proxy', rules=[], subscriptions=[],
        coreAutoCheck=False, coreAutoUpdate=False, theme='dark',
    ), ensure_ascii=False))

    def read(name):
        try:
            return json.loads((data / name).read_text())
        except (OSError, ValueError):
            return None

    def wait(check, timeout=30):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            assert app.poll() is None, 'native client exited'
            assert not (data / 'fatal.txt').exists(), (data / 'fatal.txt').read_text() if (data / 'fatal.txt').exists() else ''
            value = check()
            if value:
                return value
            time.sleep(.2)
        raise AssertionError(f'native test timed out at {current_stage}')

    def ax(*values):
        result = subprocess.run([str(args.driver), str(app.pid), *values], capture_output=True, text=True, timeout=20)
        assert result.returncode == 0, f'AX {values}: {result.stdout} {result.stderr}'
        return result.stdout

    def rows():
        result = json.loads(ax('dump'))
        assert result['trusted'] and result['postEvents'], 'macOS Accessibility/input permission required'
        return result['rows']

    def find(label):
        return next((row for row in rows() if label in [row['title'], row['description']] and row['role'] not in ['AXStaticText', 'AXHeading']), None)

    def press(label):
        wait(lambda: (find(label) or {}).get('enabled'))
        ax('press', label)
        time.sleep(.2)

    def command(name, **extra):
        nonlocal serial
        serial += 1
        temp = data / 'request.tmp'
        temp.write_text(json.dumps(dict(id=serial, command=name, **extra)))
        temp.replace(data / 'request.json')
        wait(lambda: (read('ack.json') or {}).get('id') == serial)

    def evidence(name):
        (output / f'{name}.json').write_text(json.dumps(rows(), ensure_ascii=False, indent=2))
        windows = ax('window').strip().splitlines()
        if windows:
            capture = subprocess.run(['screencapture', '-x', '-l', windows[0], str(output / f'{name}.png')], capture_output=True, text=True)
            if capture.returncode:
                record(service='screenshot', failed=capture.stderr.strip())

    def passed(message):
        checks.append(message)
        print('PASS:', message, flush=True)

    def saved_node():
        node = next((node for node in (read('state.json') or {}).get('nodes', []) if node['name'] == '原生双跳测试'), None)
        if node:
            cache = (read('node-cache.json') or {}).get(node['id'], {})
            node.update({key: cache[key] for key in ('geo', 'probeError', 'checkedAt', 'latencyMs') if key in cache})
        return node

    def wait_verified():
        def verified():
            messages = [row['value'] for row in rows() if row['role'] == 'AXStaticText']
            refusal = next((value for value in messages if '检测到其他 VPN / TUN' in value), None)
            assert not refusal, refusal
            node = saved_node() or {}
            assert not node.get('probeError'), node.get('probeError')
            return node if node.get('geo') else None
        value = wait(verified, timeout=85)
        wait(lambda: (find('设为默认出口') or {}).get('enabled'))
        return value

    def start_core():
        command('start-core', configured=True)
        return read('core.json')['port']

    def transfer(port):
        payload = b'VELA-NATIVE-CHAIN-' + os.urandom(32) + bytes(range(256)) * 4096
        with socket.create_connection(('127.0.0.1', port), timeout=8) as connection:
            connection.settimeout(12)
            connection.sendall(b'\x05\x01\x00')
            assert receive(connection, 2) == b'\x05\x00'
            connection.sendall(b'\x05\x01\x00\x01\x7f\x00\x00\x01' + struct.pack('!H', target_port))
            reply = receive(connection, 4)
            assert reply[:2] == b'\x05\x00', f'SOCKS connection refused: {reply.hex()}'
            if reply[3] == 1:
                receive(connection, 6)
            elif reply[3] == 4:
                receive(connection, 18)
            elif reply[3] == 3:
                receive(connection, receive(connection, 1)[0] + 2)
            assert receive(connection, len(GREETING)) == GREETING
            connection.sendall(struct.pack('!I', len(payload)) + payload)
            assert receive(connection, len(payload)) == payload, 'binary payload was corrupted'
        time.sleep(.3)
        return len(payload)

    def disconnect():
        label = wait(lambda: next((row['title'] for row in rows() if row['role'] == 'AXButton' and row['title'].startswith(('断开', '已连接'))), None))
        press(label)
        wait(lambda: (read('native-state.json') or {}).get('connected') is False)

    def edit_chain():
        ax('fill', '搜索节点', '原生双跳测试')
        if not find('编辑链路 原生双跳测试'):
            candidates = [row for row in rows() if row['role'] == 'AXButton' and row['description'].startswith('展开') and row['description'].endswith('节点')]
            assert candidates, 'no node-group expansion control'
            press(candidates[0]['description'])
        press('编辑链路 原生双跳测试')

    outcome = 'FAIL'
    with (output / 'app.log').open('w') as log:
        app = subprocess.Popen([str(args.binary)], env=dict(os.environ, VELA_TRAY_SMOKE_DIR=str(data), VELA_NATIVE_UI='1'), stdout=log, stderr=log)
        try:
            wait(lambda: (read('native-state.json') or {}).get('visible'), timeout=45)
            press('节点')
            press('链式代理')
            current_stage = 'create-chain'
            wait(lambda: any('链式代理航线台' in row['value'] or '链式代理航线台' in row['title'] for row in rows()))
            assert not any('网站' in row['value'] or '网站' in row['title'] for row in rows())
            press('入口节点：入口 A')
            press('落地节点：落地 SOCKS5')
            ax('fill', '链路名称', '原生双跳测试')
            evidence('native-chain-dark')
            command('theme', theme='light')
            evidence('native-chain-light')
            press('保存并核验')
            chain = wait_verified()
            assert chain['proxy']['dialer-proxy'] == '入口 A'
            passed('原生窗口创建 HTTP → SOCKS5 链路，并通过真实 HTTPS 出口核验')
            evidence('native-chain-verified')
            press('设为默认出口')
            wait(lambda: (read('native-state.json') or {}).get('selectedRegionPin') == chain['id'])
            port = start_core()
            current_stage = 'binary-through-entry-a'
            size = transfer(port)
            wait(lambda: any(event.get('service') == '入口 A' and event.get('sent', 0) >= size for event in events))
            assert any(event.get('service') == 'SOCKS5 exit' and event.get('sent', 0) >= size for event in events)
            assert any(event.get('service') == 'binary-target' and event.get('size') == size for event in events)
            passed(f'客户端生成的运行配置经入口 A、SOCKS5 落地完整转发 {size} 字节非 HTTP 数据')
            current_stage = 'entry-a-outage'
            enabled['入口 A'] = False
            before = sum(event.get('service') == 'binary-target' for event in events)
            failed = False
            try:
                transfer(port)
            except (OSError, AssertionError, ConnectionError):
                failed = True
            assert failed and sum(event.get('service') == 'binary-target' for event in events) == before
            passed('入口故障时请求失败，目标服务未收到绕过入口的连接')
            enabled['入口 A'] = True
            transfer(port)
            disconnect()
            current_stage = 'switch-entry'
            edit_chain()
            press('入口节点：入口 B')
            press('保存并核验')
            wait_verified()
            press('设为默认出口')
            port = start_core()
            size = transfer(port)
            wait(lambda: any(event.get('stage') == current_stage and event.get('service') == '入口 B' and event.get('sent', 0) >= size for event in events))
            assert not any(event.get('stage') == current_stage and event.get('service') == '入口 A' and event.get('sent', 0) >= size for event in events)
            passed('在原生界面切换入口 B，真实流量随之切换且不再经过入口 A')
            disconnect()
            current_stage = 'remove-entry'
            edit_chain()
            press('入口节点：不使用前置节点')
            press('保存并核验')
            wait_verified()
            assert 'dialer-proxy' not in saved_node()['proxy']
            press('设为默认出口')
            port = start_core()
            size = transfer(port)
            assert not any(event.get('stage') == current_stage and event.get('service') in enabled and event.get('sent', 0) >= size for event in events)
            passed('原生界面移除入口后，线路保留，数据仅经过 SOCKS5 落地')
            evidence('native-chain-complete')
            disconnect()
            outcome = 'PASS'
        finally:
            try:
                if outcome != 'PASS':
                    evidence('failure-native-client')
            except Exception:
                pass
            if app.poll() is None:
                try:
                    command('exit-for-restart')
                except Exception:
                    pass
                try:
                    app.wait(timeout=15)
                except subprocess.TimeoutExpired:
                    app.terminate()
                    try:
                        app.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        app.kill()
                        app.wait()
            for server in servers:
                server.shutdown()
                server.server_close()
            (output / 'network-events.json').write_text(json.dumps(events, ensure_ascii=False, indent=2))
            (output / 'result.json').write_text(json.dumps(dict(outcome=outcome, checks=checks, method='native Tauri + macOS Accessibility + real Mihomo + TCP sockets', osProxyModified=False), ensure_ascii=False, indent=2))


if __name__ == '__main__':
    main()
