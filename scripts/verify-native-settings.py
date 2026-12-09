#!/usr/bin/env python3
"""macOS native Vela UI regression: real WKWebView, commands, settings and traffic.
Build first: npm run build && cargo build -p vela --locked --features tray-smoke,tauri/custom-protocol
Requires Accessibility and event-posting permission. Never opens a browser or sets OS proxies.
"""
import argparse
import http.client
import http.server
import json
import os
from pathlib import Path
import re
import socket
import subprocess
import sys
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
    if sys.platform != 'darwin':
        parser.error('This native Accessibility driver requires macOS')
    args.out.mkdir(parents=True, exist_ok=True)
    data = Path(tempfile.mkdtemp(prefix='native-settings-', dir=args.out.resolve()))
    driver = args.driver or data / 'accessibility'
    if not args.driver:
        subprocess.run(['swiftc', '-module-cache-path', str(data / 'swift-cache'), str(ROOT / 'scripts/native-accessibility.swift'), '-o', str(driver)], check=True)
    missing_screenshots = []
    checks = []
    app = None
    sequence = 0
    server = None
    traffic_thread = None
    stop = threading.Event()

    def read(name):
        try:
            return json.loads((data / name).read_text(encoding='utf-8'))
        except (OSError, ValueError):
            return None

    def record(name, value=True):
        checks.append(dict(check=name, value=value))
        print(name, value, flush=True)

    def wait(predicate, timeout=20):
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            if (data / 'fatal.txt').exists():
                raise AssertionError((data / 'fatal.txt').read_text(encoding='utf-8'))
            value = predicate()
            if value:
                return value
            assert app.poll() is None, 'native app exited unexpectedly'
            time.sleep(.1)
        raise AssertionError('native UI timeout')

    def command(name, **extra):
        nonlocal sequence
        sequence += 1
        temp = data / 'request.tmp'
        temp.write_text(json.dumps(dict(id=sequence, command=name, **extra)), encoding='utf-8')
        temp.replace(data / 'request.json')
        wait(lambda: (read('ack.json') or {}).get('id') == sequence)

    def ax(*values):
        result = subprocess.run([str(driver), str(app.pid), *values], capture_output=True, text=True, check=True)
        time.sleep(.15)
        return result.stdout

    def press(label):
        # WKWebView may omit controls outside the current scroll viewport.
        # Reach them with actual Page Down / Page Up events before pressing.
        for key in ['121'] * 10 + ['116'] * 10:
            if any(label in (r['title'], r['description']) for r in rows()):
                break
            ax('key', key)
        ax('press', label)

    def fill(label, value):
        ax('fill', label, value)
        assert any(r['title'] == label and r['value'] == value for r in rows()), 'native text input failed: ' + label

    def select(label, option):
        press(label)
        press(option)

    def rows():
        result = json.loads(ax('dump'))
        assert result['trusted'] and result['postEvents'], 'macOS Accessibility/event-posting permission required'
        return result['rows']

    def evidence(name):
        value = rows()
        (data / (name + '.json')).write_text(json.dumps(value, ensure_ascii=False, indent=2), encoding='utf-8')
        return value

    def screenshot(name):
        window = ax('window').strip().splitlines()[0]
        capture = subprocess.run(['screencapture', '-x', '-l', window, str(data / f'{name}.png')], capture_output=True, text=True)
        if capture.returncode:
            missing_screenshots.append(dict(name=name, error=capture.stderr.strip()))
            (data / f'{name}-accessibility.json').write_text(json.dumps(rows(), ensure_ascii=False, indent=2))
            if not args.allow_missing_screenshots:
                raise RuntimeError(capture.stderr.strip())
            print('SCREENSHOT UNAVAILABLE:', name, capture.stderr.strip(), flush=True)

    def aligned(label):
        ax('scroll', label)
        elements = rows()
        field = next(r['frame'] for r in elements if r['title'] == label and r['role'] == 'AXTextField')
        button = next(r['frame'] for r in elements if r['title'] == '移除' + label and r['role'] == 'AXButton')
        assert abs((field['y'] + field['height'] / 2) - (button['y'] + button['height'] / 2)) <= 1, (label, field, button)
        record('Input and removal button aligned: ' + label)

    def samples(name):
        values = [r['description'] for r in evidence(name) if '个采样点' in r['description']]
        assert values, 'overview chart missing'
        count = int(re.search(r'，(\d+) 个采样点', values[0]).group(1))
        record(name, count)
        return count

    with (data / 'app.log').open('w', encoding='utf-8') as log:
        app = subprocess.Popen([str(args.binary)], env=dict(os.environ, VELA_TRAY_SMOKE_DIR=str(data), VELA_NATIVE_UI='1'), stdout=log, stderr=log)
        outcome = 'FAIL'
        try:
            wait(lambda: (read('native-state.json') or {}).get('visible'))
            wait(lambda: any(r['title'] == '概览' for r in rows()))
            press('设置')
            assert not any('客户端更新' in str(r) for r in rows())
            record('Client updater removed from native settings')
            ax('focus', '设置显示主窗口快捷键')
            ax('key', '40', 'ctrlshift')
            wait(lambda: (read('shortcuts.json') or {}).get('show') == 'Ctrl+Shift+KeyK')
            command('shortcuts-status')
            assert read('shortcuts-status.json')['activeCount'] == 1
            record('Single-field shortcut recording and actual OS registration')
            ax('focus', '设置显示主窗口快捷键')
            ax('key', '53')
            assert any(r['title'] == '设置显示主窗口快捷键' and r['value'] == 'Ctrl + Shift + K' for r in rows())
            assert len([r for r in rows() if r['role'] == 'AXTextField' and r['title'].endswith('快捷键')]) == 3
            assert not any(r['role'] == 'AXComboBox' for r in rows())
            record('One recorder per shortcut; Escape preserves the original combination')
            screenshot('shortcuts-dark')
            press('清除显示主窗口快捷键')
            wait(lambda: all(not v for v in (read('shortcuts.json') or {'pending': True}).values()))

            press('代理与连接')
            select('连接遇到的问题', '同时使用其他 VPN 时卡住')
            wait(lambda: (read('state.json') or {}).get('tun', {}).get('mtu') == 1400)
            press('添加内网地址')
            fill('内网地址 1', 'not-an-ip')
            ax('key', '36')
            assert any('请输入设备 IP' in r['value'] for r in rows())
            aligned('内网地址 1')
            screenshot('address-error-alignment')
            fill('内网地址 1', '192.168.1.10')
            press('添加内网地址')
            fill('内网地址 2', '10.0.0.0/8')
            ax('key', '36')
            wait(lambda: (read('state.json') or {}).get('tun', {}).get('excludedRoutes') == ['10.0.0.0/8', '192.168.1.10/32'])
            aligned('内网地址 1')
            aligned('内网地址 2')
            screenshot('tun-addresses-dark')
            assert any(r['value'] == '192.168.1.10' for r in rows()), 'single IP must remain readable after normalization'
            record('TUN scenario and addresses persist without exposing single-host CIDR')
            press('恢复默认')
            wait(lambda: 'tun' not in read('state.json'))

            # Invalid service drafts and unsaved device drafts must survive auto-committing another section.
            press('DNS 与解析')
            select('网站查询方式', '使用自己提供的查询服务')
            fill('加密查询地址 1', 'http://bad.example/query')
            ax('key', '36')
            assert any('请填写服务商提供的 HTTPS' in r['value'] for r in rows())
            aligned('加密查询地址 1')
            record('DNS invalid input retained with inline error')
            press('添加网站')
            fill('网站 1', 'https://home.example/dashboard')
            press('添加设备网址')
            fill('设备网址 1', 'nas.home')
            ax('focus', '网站 1')
            ax('key', '36')
            wait(lambda: (read('state.json') or {}).get('dns', {}).get('policies'))
            assert not read('state.json')['dns'].get('hosts')
            assert any(r['title'] == '设备网址 1' and r['value'] == 'nas.home' for r in rows())
            assert any(r['title'] == '加密查询地址 1' and r['value'] == 'http://bad.example/query' for r in rows())
            press('通用')
            press('DNS 与解析')
            assert any(r['title'] == '设备网址 1' and r['value'] == 'nas.home' for r in rows())
            record('Independent auto-commits and settings tabs preserve other incomplete drafts')
            fill('设备 1 的 IP 1', '192.168.1.10')
            press('添加设备 1 的 IP')
            fill('设备 1 的 IP 2', 'fd00::10')
            ax('key', '36')
            wait(lambda: (read('state.json') or {}).get('dns', {}).get('hosts'))
            press('添加例外网站')
            fill('例外网站 1', 'games.example')
            select('例外网站 1 匹配范围', '仅一级子域名')
            wait(lambda: (read('state.json') or {}).get('dns', {}).get('fakeIpFilter'))
            dns = read('state.json')['dns']
            assert dns['hosts'] == {'nas.home': ['192.168.1.10', 'fd00::10']}
            assert dns['policies'] == {'+.home.example': ['system']} and dns['fakeIpFilter'] == ['*.games.example']
            fill('加密查询地址 1', 'https://dns.google/dns-query')
            ax('key', '36')
            wait(lambda: read('state.json')['dns']['upstreams'][0] == 'https://dns.google/dns-query')
            press('恢复推荐服务')
            wait(lambda: read('state.json')['dns']['upstreams'][0] == 'https://dns.alidns.com/dns-query')
            assert read('state.json')['dns']['hosts'] == dns['hosts']
            record('Restoring recommended service preserves websites, devices and exceptions')
            press('概览')
            press('设置')
            press('DNS 与解析')
            assert any(r['title'] == '网站 1' and r['value'] == 'home.example' for r in rows())
            assert not any('公司' in str(r) for r in rows())
            for label in ['网站 1', '设备网址 1', '设备 1 的 IP 1', '设备 1 的 IP 2', '例外网站 1']:
                aligned(label)
            ax('scroll', '设备网址')
            screenshot('dns-cards-dark')
            fill('DNS 测试域名', 'nas.home')
            press('检查网站地址')
            wait(lambda: any(r['value'] == '已找到地址' for r in rows()))
            evidence('dns-host-result')
            record('Native DNS auto-commit, page re-entry and real backend host lookup')
            press('移除网站 1')
            wait(lambda: not read('state.json')['dns'].get('policies'))
            press('移除设备网址 1')
            wait(lambda: not read('state.json')['dns'].get('hosts'))
            press('移除例外网站 1')
            wait(lambda: 'dns' not in read('state.json'))

            press('代理与连接')
            for tab_title in ['zsh', 'PS', 'CMD']:
                press(tab_title)
                buttons = [r for r in rows() if r['role'] == 'AXButton' and '全集' in r['title']]
                assert len(buttons) == 2 and all(r['enabled'] for r in buttons)
                for button in buttons:
                    press(button['title'])
                    copied = subprocess.run(['pbpaste'], capture_output=True, text=True, check=True).stdout
                    assert all(n in copied for n in ['http_proxy', 'https_proxy', 'all_proxy', 'HTTP_PROXY', 'HTTPS_PROXY', 'ALL_PROXY'])
                    assert ('127.0.0.1:7890' in copied) == ('启用' in button['title'])
            record('All primary terminal groups copy while disconnected')
            # Sharing must change every enable command's host, even before connecting.
            press('局域网共享')
            wait(lambda: (read('state.json') or {}).get('allowLan'))
            lan_ip = None
            if sys.platform == 'darwin':
                route_table = subprocess.run(['/usr/sbin/netstat', '-rn', '-f', 'inet'], capture_output=True, text=True).stdout
                for line in route_table.splitlines():
                    parts = line.split()
                    if len(parts) >= 4 and parts[0] == 'default' and 'U' in parts[2]:
                        iface = parts[3]
                        if not iface.startswith(('utun', 'tun', 'tap', 'wg', 'ppp', 'ipsec', 'lo')):
                            addr = subprocess.run(['/usr/sbin/ipconfig', 'getifaddr', iface], capture_output=True, text=True).stdout.strip()
                            if addr:
                                lan_ip = addr
                                break
            if not lan_ip:
                with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as route:
                    route.connect(('1.1.1.1', 80))
                    lan_ip = route.getsockname()[0]
            fill('混合代理端口', '17891')
            ax('key', '36')
            wait(lambda: (read('state.json') or {}).get('proxyPort') == 17891)
            wait(lambda: any(f'http://{lan_ip}:17891' in str(r) for r in rows()))
            for tab_title in ['zsh', 'PS', 'CMD']:
                press(tab_title)
                buttons = [r for r in rows() if r['role'] == 'AXButton' and '全集' in r['title']]
                for button in buttons:
                    press(button['title'])
                    copied = subprocess.run(['pbpaste'], capture_output=True, text=True, check=True).stdout
                    if '启用' in button['title']:
                        assert f'http://{lan_ip}:17891' in copied and f'socks5h://{lan_ip}:17891' in copied
                        assert '127.0.0.1' not in copied
                    else:
                        assert lan_ip not in copied and '127.0.0.1' not in copied
            record('All terminal groups use the actual LAN IP and auto-saved custom port before connecting')
            press('局域网共享')
            wait(lambda: not (read('state.json') or {}).get('allowLan'))
            fill('混合代理端口', '7890')
            ax('key', '36')
            wait(lambda: (read('state.json') or {}).get('proxyPort') == 7890)
            ax('scroll', '终端代理命令')
            screenshot('terminal-dark')
            command('theme', theme='light')
            ax('resize', '1000', '680')
            ax('scroll', '终端代理命令')
            screenshot('terminal-light-small')
            press('数据与同步')
            assert any(r['title'] == '同步方式' for r in rows())
            record('Single sync timing setting')

            class Handler(http.server.BaseHTTPRequestHandler):
                def do_GET(self):
                    self.send_response(200)
                    self.send_header('Content-Length', str(512 * 1024))
                    self.end_headers()
                    self.wfile.write(b'x' * (512 * 1024))
                def log_message(self, *args):
                    pass

            server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Handler)
            threading.Thread(target=server.serve_forever, daemon=True).start()
            command('start-core')
            proxy = read('core.json')['port']
            transferred = [0]
            errors = []

            def transfer():
                while not stop.is_set():
                    try:
                        connection = http.client.HTTPConnection('127.0.0.1', proxy, timeout=4)
                        connection.request('GET', f'http://127.0.0.1:{server.server_port}/sample')
                        response = connection.getresponse()
                        assert response.status == 200
                        transferred[0] += len(response.read())
                        connection.close()
                    except Exception as error:
                        errors.append(str(error))
                    stop.wait(.25)

            traffic_thread = threading.Thread(target=transfer, daemon=True)
            traffic_thread.start()
            press('概览')
            time.sleep(9)
            previous = samples('traffic-before-navigation')
            assert previous >= 7
            for page in ['连接', '节点', '规则', '订阅', '设置']:
                press(page)
                time.sleep(.4)
                press('概览')
                current = samples('traffic-return-' + page)
                assert current >= previous
                previous = current
            press('设置')
            time.sleep(6)
            press('概览')
            assert samples('traffic-after-away') >= min(60, previous + 5)
            screenshot('traffic-light-small')
            press('设置')
            press('通用')
            ax('focus', '设置显示主窗口快捷键')
            ax('key', '40', 'ctrlshift')
            wait(lambda: (read('shortcuts.json') or {}).get('show') == 'Ctrl+Shift+KeyK')
            press('概览')
            previous = samples('traffic-before-hide')
            command('close')
            wait(lambda: not read('native-state.json')['visible'])
            time.sleep(5)
            ax('keyglobal', '40')
            wait(lambda: read('native-state.json')['visible'])
            assert samples('traffic-after-show') >= min(60, previous + 4)
            assert transferred[0] > 1024 * 1024 and not errors, errors
            record('Real loopback proxy transfer bytes', transferred[0])
            stop.set()
            traffic_thread.join(timeout=5)
            # Use the actual disconnect button; the fixture never applied OS proxy settings.
            disconnect = next(r['title'] for r in rows() if r['role'] == 'AXButton' and r['title'].startswith(('断开', '已连接')))
            press(disconnect)
            wait(lambda: not read('native-state.json')['connected'])
            assert samples('traffic-after-disconnect') == 0
            press('设置')
            press('通用')
            press('清空全部')
            wait(lambda: all(not v for v in read('shortcuts.json').values()))
            record('Disconnect clears session history; temporary shortcut unregistered')
            outcome = 'PASS'
        finally:
            if outcome != 'PASS' and app.poll() is None:
                try:
                    evidence('failure')
                except Exception:
                    pass
            stop.set()
            if traffic_thread:
                traffic_thread.join(timeout=5)
            if server:
                server.shutdown()
                server.server_close()
            if app.poll() is None:
                try:
                    command('exit-for-restart')
                    app.wait(timeout=15)
                except Exception:
                    app.terminate()
                    app.wait(timeout=8)
            report = dict(result=outcome, checks=checks, missingScreenshots=missing_screenshots, data=str(data), scope='Actual macOS Vela WKWebView and real Mihomo; isolated data and loopback traffic. No OS proxy, VPN, sleep or personal cloud changes.')
            (data / 'report.json').write_text(json.dumps(report, ensure_ascii=False, indent=2), encoding='utf-8')
            print('Native report:', data / 'report.json', flush=True)


if __name__ == '__main__':
    main()
