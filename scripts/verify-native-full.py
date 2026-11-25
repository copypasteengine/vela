#!/usr/bin/env python3
"""macOS production-startup acceptance through real Accessibility and OS input.

Build a .app with a unique TAURI_CONFIG identifier, pass its bundled executable to --binary,
and supply its unused Application Support directory via --data. No browser,
DOM evaluation, fixture command channel, or direct backend invocation is used.
"""
import argparse
import hashlib
import http.server
import json
import os
import re
from pathlib import Path
import subprocess
import threading
import time
import traceback


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary', type=Path, required=True)
    parser.add_argument('--data', type=Path, required=True)
    parser.add_argument('--out', type=Path, required=True)
    parser.add_argument('--driver', type=Path, required=True)
    parser.add_argument('--soak-seconds', type=int, default=0)
    parser.add_argument('--reuse-data', action='store_true', help='Only for explicitly selected follow-up cases')
    parser.add_argument('--only', help='Run only check names matching this regular expression')
    args = parser.parse_args()
    if args.data.exists() and not (args.reuse_data and args.only):
        parser.error('Production acceptance requires a fresh, isolated application identifier/data directory')
    args.out.mkdir(parents=True, exist_ok=False)
    checks, actions, requests, screenshots = [], [], [], []
    app = None
    subscription_version = [1]
    proxy_before = subprocess.check_output(['/usr/sbin/scutil', '--proxy'], text=True)
    (args.out / 'system-proxy-before.txt').write_text(proxy_before)

    class Handler(http.server.BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass

        def do_GET(self):
            requests.append(dict(path=self.path, at=time.time()))
            if self.path == '/invalid':
                body = b'not a supported subscription'
            elif self.path == '/failed':
                self.send_response(503)
                self.send_header('Content-Length', '0')
                self.end_headers()
                return
            else:
                # A genuine HTTP download of connection parameters. The
                # intentionally closed endpoint must never pass verification.
                body = f'proxies:\n  - {{name: Native-source-{subscription_version[0]}, type: socks5, server: 127.0.0.1, port: 19999}}\n'.encode()
            self.send_response(200)
            self.send_header('Content-Length', str(len(body)))
            self.end_headers()
            self.wfile.write(body)

    server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()

    def state():
        try:
            return json.loads((args.data / 'state.json').read_text())
        except (OSError, ValueError):
            return {}

    def ax(*values):
        actions.append(dict(at=time.time(), action=list(values)))
        result = subprocess.run([str(args.driver), str(app.pid), *values], capture_output=True, text=True, timeout=20)
        if result.returncode:
            raise AssertionError(f'Accessibility {values}: {result.stdout} {result.stderr}')
        time.sleep(.15)
        return result.stdout

    def rows():
        value = json.loads(ax('dump'))
        assert value['trusted'] and value['postEvents'], 'macOS native input permission unavailable'
        return value['rows']

    def find(label):
        controls = [r for r in rows() if r['role'] not in ('AXStaticText', 'AXHeading')]
        exact = next((r for r in controls if label in (r['title'], r['description'])), None)
        if exact:
            return exact
        native_label = {'保存': 'Save', '打开': 'Open', '取消': 'Cancel'}.get(label)
        return next((r for r in controls if native_label and r['title'] == native_label), None) or next((r for r in controls if r['title'].startswith(label + ' ')), None)

    def text(value):
        return any(value in (r['title'] + ' ' + r['value'] + ' ' + r['description']) for r in rows())

    def wait(predicate, timeout=25):
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            assert app.poll() is None, f'client exited: {app.returncode}'
            value = predicate()
            if value:
                return value
            time.sleep(.15)
        raise AssertionError('native UI condition timed out')

    def press(label):
        row = wait(lambda: (value if (value := find(label)) and value.get('enabled') else None))
        ax('press-index', str(row['index']))

    def fill(label, value):
        wait(lambda: find(label))
        ax('fill', label, value)

    def field(prefix, value):
        row = wait(lambda: next((r for r in rows() if r['role'] in ('AXTextField', 'AXTextArea') and (r['title'].startswith(prefix) or r['description'].startswith(prefix))), None))
        ax('fill-index', str(row['index']), value)

    def evidence(name):
        (args.out / f'{name}.json').write_text(json.dumps(rows(), ensure_ascii=False, indent=2))
        windows = ax('window').splitlines()
        if windows:
            capture = subprocess.run(['screencapture', '-x', '-l', windows[0], str(args.out / f'{name}.png')], capture_output=True, text=True)
            screenshots.append(dict(name=name, captured=capture.returncode == 0, error=capture.stderr.strip()))

    def case(name, run):
        if args.only and not re.search(args.only, name):
            return
        started = time.monotonic()
        try:
            run()
            checks.append(dict(check=name, result='PASS', seconds=round(time.monotonic() - started, 2)))
            print('PASS:', name, flush=True)
        except Exception as error:
            checks.append(dict(check=name, result='FAIL', error=str(error), traceback=traceback.format_exc()))
            print('FAIL:', name, error, flush=True)
            try:
                evidence('failure-' + str(len(checks)))
                for _ in range(3):
                    # Native panels can consume or ignore a posted Escape;
                    # press their own cancel control before closing web dialogs.
                    if any(r['role'] == 'AXButton' and r['title'] == 'Cancel' for r in rows()):
                        ax('press', 'Cancel')
                    elif find('取消'):
                        ax('press', '取消')
                    else:
                        ax('key', '53')
            except Exception:
                pass
        save()

    def save():
        (args.out / 'report.json').write_text(json.dumps(dict(
            checks=checks, method='production AppState startup + native macOS AX/keyboard; no fixture channel or browser',
            result='RUNNING' if app and app.poll() is None else 'FINISHED',
            screenshots=screenshots, appData=str(args.data), binary=str(args.binary),
        ), ensure_ascii=False, indent=2))
        (args.out / 'actions.json').write_text(json.dumps(actions, ensure_ascii=False, indent=2))
        (args.out / 'http-requests.json').write_text(json.dumps(requests, ensure_ascii=False, indent=2))

    def launch():
        nonlocal app
        env = dict(os.environ)
        for key in ('VELA_TRAY_SMOKE_DIR', 'VELA_NATIVE_UI', 'VELA_TRAY_SMOKE_PROXY'):
            env.pop(key, None)
        app = subprocess.Popen([str(args.binary)], env=env, stdout=log, stderr=log)
        wait(lambda: find('设置'), timeout=45)

    def quit_app():
        press('设置')
        press('通用')
        press('退出应用')
        wait(lambda: text('退出 Vela'))
        press('退出应用')
        app.wait(timeout=20)
        assert app.returncode == 0

    with (args.out / 'app.log').open('w') as log:
        launch()
        try:
            def startup():
                assert args.data.is_dir(), 'isolated production data directory missing'
                assert not state().get('nodes') and not state().get('subscriptions')
                assert not text('内核缺失'), 'bundled core unavailable during production startup'
                evidence('production-first-launch')
            case('Fresh production startup: real AppState, empty data, bundled core ready', startup)

            for page in ['概览', '连接', '节点', '规则', '订阅', '设置']:
                def navigate(page=page):
                    press(page)
                    wait(lambda: any(r['role'] == 'AXHeading' and r['title'] in ([page, '欢迎使用 Vela'] if page == '概览' else [page]) for r in rows()))
                    evidence('page-' + page)
                case('Navigate actual native page: ' + page, navigate)

            def rules():
                press('规则')
                press('添加规则')
                # Empty values must remain in the form and must not persist.
                press('添加规则')
                wait(lambda: text('请输入要匹配的内容'))
                assert not state().get('rules')
                field('匹配内容', 'https://native-acceptance.example/path')
                press('直连')
                press('添加规则')
                wait(lambda: any(r['value'] == 'native-acceptance.example' for r in state().get('rules', [])))
                fill('搜索规则', 'native-acceptance.example')
                wait(lambda: find('编辑规则'))
                press('native-acceptance.example 规则开关')
                wait(lambda: state()['rules'][0]['enabled'] is False)
                wait(lambda: (find('native-acceptance.example 规则开关') or {}).get('checked') is False)
                time.sleep(.4)  # Wait for the rendered control after persistence.
                press('native-acceptance.example 规则开关')
                wait(lambda: state()['rules'][0]['enabled'] is True)
                press('编辑规则')
                field('匹配内容', 'edited-native.example')
                press('保存规则')
                wait(lambda: state()['rules'][0]['value'] == 'edited-native.example')
                fill('搜索规则', 'edited-native.example')
                wait(lambda: find('删除规则'))
                evidence('rule-crud')
                press('删除规则')
                press('取消')
                assert len(state()['rules']) == 1
                press('删除规则')
                press('删除规则')
                wait(lambda: not state().get('rules'))
                fill('搜索规则', '')
            case('Rule validation, URL normalization, search, toggle, edit and confirmed/cancelled delete', rules)

            def manual_node():
                press('订阅')
                press('手动添加节点')
                press('分享链接')
                fill('分享链接', 'this-is-not-a-node-link')
                press('添加并核验')
                wait(lambda: text('未识别') or text('不支持') or text('无法识别'))
                assert not state().get('nodes')
                press('取消')
                press('手动添加节点')
                press('高级配置（YAML）')
                field('完整单节点配置', 'name: Native-manual\ntype: socks5\nserver: 127.0.0.1\nport: 19998\n')
                press('添加并核验')
                wait(lambda: any(n['name'] == 'Native-manual' for n in state().get('nodes', [])))
                # Saving is independent of verification: a refused endpoint or
                # another active VPN cannot manufacture a verified location.
                wait(lambda: find('编辑Native-manual') or find('取消'))
                if find('取消'):
                    press('取消')
                press('节点')
                fill('搜索节点', 'Native-manual')
                wait(lambda: text('Native-manual'))
                assert not next(n for n in state()['nodes'] if n['name'] == 'Native-manual').get('geo')
                evidence('unreachable-node-remains-unverified')
                fill('搜索节点', '')
                press('订阅')
                press('编辑Native-manual')
                press('高级配置（YAML）')
                field('完整单节点配置', 'name: Native-manual-edited\ntype: socks5\nserver: 127.0.0.1\nport: 19998\n')
                press('保存并核验')
                wait(lambda: any(n['name'] == 'Native-manual-edited' for n in state().get('nodes', [])))
                if find('取消'):
                    press('取消')
            case('Manual node invalid-link validation, YAML save/edit and honest failed verification', manual_node)

            def subscription():
                press('订阅')
                press('添加订阅')
                field('名称', '原生完整验收订阅')
                field('订阅链接', f'http://127.0.0.1:{server.server_port}/subscription')
                press('下载并预览')
                wait(lambda: find('确认导入'), timeout=40)
                assert not state().get('subscriptions'), 'preview unexpectedly persisted subscription'
                assert requests, 'native import made no actual HTTP request'
                evidence('real-http-import-preview')
                press('确认导入')
                wait(lambda: len(state().get('subscriptions', [])) == 1)
                source = state()['subscriptions'][0]
                assert source['name'] == '原生完整验收订阅'
                # Source settings are a real disclosure triangle in WKWebView.
                press('来源设置')
                press('原生完整验收订阅 自动更新')
                wait(lambda: state()['subscriptions'][0].get('autoUpdate') is False)
                press('原生完整验收订阅 自动更新')
                wait(lambda: state()['subscriptions'][0].get('autoUpdate') is True)
                press('原生完整验收订阅 参与出口')
                press('切换直连并停用')
                wait(lambda: state()['subscriptions'][0].get('enabled') is False)
                assert any(n['subscriptionId'] == source['id'] for n in state()['nodes'] if not n.get('manual'))
                press('原生完整验收订阅 参与出口')
                wait(lambda: state()['subscriptions'][0]['enabled'])
                subscription_version[0] = 2
                press('刷新订阅')
                wait(lambda: find('确认更新'), timeout=40)
                assert any(n['name'] == 'Native-source-1' for n in state()['nodes'])
                press('取消')
                assert any(n['name'] == 'Native-source-1' for n in state()['nodes'])
                press('刷新订阅')
                wait(lambda: find('确认更新'), timeout=40)
                press('确认更新')
                wait(lambda: any(n['name'] == 'Native-source-2' for n in state()['nodes']))
                assert not any(n['name'] == 'Native-source-1' for n in state()['nodes'])
                evidence('real-http-refresh-applied')
            case('Real HTTP subscription: preview, confirm, auto-update, pause/resume and cancel/apply refresh', subscription)

            def diagnosis():
                press('设置')
                press('诊断与日志')
                wait(lambda: text('检查于'), timeout=30)
                evidence('real-network-diagnostics')
                press('重新检查')
                wait(lambda: (find('重新检查') or {}).get('enabled'), timeout=30)
                assert not text('网络冲突检查超时')
                press('读取日志')
                wait(lambda: find('日志来源'))
                assert text('助手日志暂不可用'), 'unavailable helper must be explicitly recorded'
                fill('搜索日志', 'native-nonexistent-entry')
                wait(lambda: text('没有匹配的运行日志'))
                evidence('real-logs-filter')
            case('Real network diagnosis/retry and backend log filtering', diagnosis)

            def snapshots():
                press('设置')
                press('数据与同步')
                press('自动快照')
                wait(lambda: find('预览'))
                evidence('production-snapshot-list')
                press('预览')
                wait(lambda: find('保留快照并恢复'))
                evidence('production-restore-preview')
                press('取消')
                # Cancelling preview must leave every active node and source.
                assert state().get('nodes')
            case('Production auto snapshots and restore-preview cancellation', snapshots)

            def export_backup():
                press('设置')
                press('数据与同步')
                press('导出备份')
                press('选择保存位置')
                wait(lambda: text('请输入备份密码') or text('密码至少'))
                field('备份密码或恢复密钥', 'native-backup-20261116')
                field('再次输入密码', 'different-password')
                press('选择保存位置')
                wait(lambda: text('两次密码不一致'))
                field('再次输入密码', 'native-backup-20261116')
                press('选择保存位置')
                wait(lambda: find('保存'))
                evidence('native-backup-save-panel')
                ax('keyglobal', '5', 'cmdshift')  # Go to Folder in the native save panel.
                time.sleep(.4)
                panel = rows()
                entry = next(r for r in reversed(panel) if r['role'] in ('AXTextField', 'AXComboBox') and r['enabled'])
                ax('fill-global-index', str(entry['index']), str(args.out.resolve()))
                ax('keyglobal', '36', 'none')
                time.sleep(.5)
                press('保存')
                wait(lambda: bool(list(args.out.glob('*.velabackup'))))
                archive = next(args.out.glob('*.velabackup'))
                payload = archive.read_bytes()
                assert b'Native-manual' not in payload and b'127.0.0.1' not in payload
                assert len(payload) > 100
                (args.out / 'backup-sha256.txt').write_text(hashlib.sha256(payload).hexdigest())
                original = state()

                def open_archive():
                    press('选择备份并预览')
                    wait(lambda: find('打开'))
                    ax('keyglobal', '5', 'cmdshift')
                    time.sleep(.4)
                    entry = next(r for r in reversed(rows()) if r['role'] in ('AXTextField', 'AXComboBox') and r['enabled'])
                    ax('fill-global-index', str(entry['index']), str(archive.resolve()))
                    ax('keyglobal', '36', 'none')
                    time.sleep(.5)
                    press('打开')

                press('导入备份')
                field('备份密码或恢复密钥', 'incorrect-native-password')
                open_archive()
                wait(lambda: text('密码错误'))
                assert state()['nodes'] == original['nodes']
                evidence('backup-wrong-password-preserves-data')
                field('备份密码或恢复密钥', 'native-backup-20261116')
                open_archive()
                wait(lambda: find('保留快照并恢复'))
                evidence('encrypted-backup-restore-preview')
                press('保留快照并恢复')
                wait(lambda: not find('保留快照并恢复'))
                def portable_records(records, volatile):
                    return [{k: v for k, v in record.items() if k not in volatile} for record in records]
                # Backups deliberately discard runtime probe and refresh metadata.
                restored = state()
                node_volatile = {'geo', 'latencyMs', 'checkedAt', 'probeError'}
                source_volatile = {'usage', 'lastError', 'updatedAt', 'ruleImportNote', 'refresh'}
                assert portable_records(restored['nodes'], node_volatile) == portable_records(original['nodes'], node_volatile)
                assert portable_records(restored['subscriptions'], source_volatile) == portable_records(original['subscriptions'], source_volatile)
                assert restored['rules'] == original['rules']
                evidence('encrypted-backup-restored')
            case('Encrypted backup: native export, wrong-password rejection and actual restore', export_backup)

            def window_lifecycle():
                # Native red close hides the main window without terminating.
                ax('close')
                time.sleep(.5)
                assert app.poll() is None
                second = subprocess.Popen([str(args.binary)], stdout=log, stderr=log)
                second.wait(timeout=15)
                wait(lambda: find('设置'))
                evidence('single-instance-reopens-hidden-window')
                before = state()
                quit_app()
                launch()
                assert state()['nodes'] == before['nodes']
                assert state()['subscriptions'] == before['subscriptions']
                evidence('production-restart-persistence')
            case('Native close/hide, real single-instance reopen, quit/restart and data persistence', window_lifecycle)

            def delete_sources():
                press('订阅')
                press('删除订阅')
                press('取消')
                assert state().get('subscriptions')
                press('删除订阅')
                press('删除订阅')
                wait(lambda: not state().get('subscriptions'))
                assert not any(n.get('subscriptionId') for n in state().get('nodes', []))
                assert any(n.get('manual') for n in state().get('nodes', []))
                press('删除手动节点')
                press('删除节点')
                wait(lambda: not state().get('nodes'))
                evidence('source-and-manual-node-deleted')
            case('Confirmed/cancelled subscription deletion and manual-node deletion', delete_sources)
            if args.soak_seconds:
                print('SOAK:', args.soak_seconds, 'seconds of real process sampling', flush=True)
                subprocess.run([os.sys.executable, str(Path(__file__).with_name('profile-stability.py')),
                    '--pid', str(app.pid), '--hours', str(args.soak_seconds / 3600), '--interval', '2', '--out', str(args.out / 'soak')], check=True)
                case('Native client remains responsive after sampled stability interval', lambda: press('概览'))
        finally:
            if app.poll() is None:
                try:
                    quit_app()
                except Exception as error:
                    checks.append(dict(check='Graceful cleanup', result='FAIL', error=str(error)))
                    app.terminate()
                    app.wait(timeout=10)
            server.shutdown()
            server.server_close()
            proxy_after = subprocess.check_output(['/usr/sbin/scutil', '--proxy'], text=True)
            (args.out / 'system-proxy-after.txt').write_text(proxy_after)
            checks.append(dict(check='Host OS proxy preserved', result='PASS' if proxy_before == proxy_after else 'FAIL'))
            save()
            report = json.loads((args.out / 'report.json').read_text())
            report['result'] = 'PASS' if all(c['result'] == 'PASS' for c in checks) else 'FAIL'
            report['boundaries'] = ['macOS only', 'No privileged TUN install/route takeover or personal cloud writes', 'Closed test node ports intentionally verify failure handling; real successful traffic is tested separately']
            (args.out / 'report.json').write_text(json.dumps(report, ensure_ascii=False, indent=2))
    if any(c['result'] != 'PASS' for c in checks):
        raise SystemExit(1)


if __name__ == '__main__':
    main()
