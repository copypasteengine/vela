"""Real pointer input against the tray's actual native Menu/Submenu objects.
The fixture opens them on a test host window; shell notification-area discovery
is deliberately outside this test. No command directly invokes tray actions.
"""
import ctypes
import json
import os
from pathlib import Path
import platform
import socket
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
OUT = Path(os.environ.get('PINROUTE_NATIVE_EVIDENCE', ROOT / 'native-tray-evidence')).resolve()
OUT.mkdir(parents=True, exist_ok=True)
DATA = Path(tempfile.mkdtemp(prefix='fixture-', dir=OUT))
WINDOWS = sys.platform == 'win32'
seq = 0
app = None
checks = []
last_state = {}


def read(path):
    try:
        return json.loads(path.read_text(encoding='utf-8'))
    except (OSError, ValueError):
        return None


def state():
    global last_state
    value = read(DATA / 'native-state.json')
    if value is not None:
        last_state = value
    # The observer replaces its file. Retain the last complete snapshot across
    # a transient sharing violation / rename gap; waits still require new data.
    return last_state


def wait(predicate, description, timeout=25):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        fatal = DATA / 'fatal.txt'
        if fatal.exists():
            raise AssertionError(fatal.read_text(encoding='utf-8'))
        result = predicate()
        if result:
            return result
        if app and app.poll() is not None:
            raise AssertionError(f'app exited unexpectedly ({app.returncode}): {description}')
        time.sleep(.1)
    raise AssertionError(f'timed out: {description}; observer: {read(DATA / "observer-stage.json")}; last state: {state()}')


def command(name, **kwargs):
    global seq
    seq += 1
    temp = DATA / 'request.tmp'
    temp.write_text(json.dumps(dict(id=seq, command=name, **kwargs)), encoding='utf-8')
    deadline = time.monotonic() + 5
    while True:
        try:
            os.replace(temp, DATA / 'request.json')
            break
        except OSError as error:
            # The native reader or Windows scanner may briefly hold the old
            # request without delete sharing. Preserve this exact request/id
            # and retry only that transient replacement failure.
            if not WINDOWS or getattr(error, 'winerror', None) not in (5, 32, 33) or time.monotonic() >= deadline:
                raise
            time.sleep(.02)
    wait(lambda: (read(DATA / 'ack.json') or {}).get('id') == seq, 'ack ' + name)


def item(id, items=None):
    for value in state().get('items', []) if items is None else items:
        if value['id'] == id:
            return value
        found = item(id, value.get('children', []))
        if found:
            return found
    return None


if WINDOWS:
    from ctypes import wintypes
    user = ctypes.windll.user32
    user.SetProcessDPIAware()
    user.GetMenuItemRect.argtypes = [wintypes.HWND, wintypes.HMENU, wintypes.UINT, ctypes.POINTER(wintypes.RECT)]
    user.GetMenuItemCount.argtypes = [wintypes.HMENU]
    user.GetMenuItemID.argtypes = [wintypes.HMENU, ctypes.c_int]
    user.GetMenuItemID.restype = wintypes.UINT
    user.GetSubMenu.argtypes = [wintypes.HMENU, ctypes.c_int]
    user.GetSubMenu.restype = wintypes.HMENU
    user.OpenClipboard.argtypes = [wintypes.HWND]
    user.GetClipboardData.argtypes = [wintypes.UINT]
    user.GetClipboardData.restype = wintypes.HANDLE
    kernel = ctypes.windll.kernel32
    kernel.GlobalLock.argtypes = [wintypes.HANDLE]
    kernel.GlobalLock.restype = ctypes.c_void_p
    kernel.GlobalUnlock.argtypes = [wintypes.HANDLE]
    dwm = ctypes.windll.dwmapi
    dwm.DwmGetWindowAttribute.argtypes = [wintypes.HWND, wintypes.DWORD, ctypes.c_void_p, wintypes.DWORD]
    dwm.DwmGetWindowAttribute.restype = ctypes.c_long


def titlebar_theme():
    dark = wintypes.BOOL()
    result = dwm.DwmGetWindowAttribute(state()['hwnd'], 20, ctypes.byref(dark), ctypes.sizeof(dark))
    assert result == 0, f'DwmGetWindowAttribute failed: {result}'
    return 'dark' if dark.value else 'light'


def verify_windows_themes(exe, env, log):
    global app, last_state

    def assert_theme(preference, startup=False):
        expected = state()['systemTheme'] if preference == 'system' else preference
        wait(lambda: state().get('themePreference') == preference
             and titlebar_theme() == expected,
             f'{preference} native title bar')
        assert read(DATA / 'state.json')['theme'] == preference
        if startup:
            initial = read(DATA / 'startup-theme.json')
            assert initial == dict(preference=preference, theme=expected, visible=False), initial
        screenshot(f'theme-{preference}-' + ('startup' if startup else 'changed'))

    assert_theme('dark', startup=True)
    for preference in ['light', 'system', 'dark']:
        command('theme', theme=preference)
        assert_theme(preference)
        command('exit-for-restart')
        assert app.wait(timeout=30) == 0
        for name in ['request.json', 'ack.json', 'native-state.json', 'startup-theme.json', 'observer-stage.json']:
            (DATA / name).unlink(missing_ok=True)
        last_state = {}
        app = subprocess.Popen([str(exe)], env=env, stdout=log, stderr=log)
        wait(lambda: state().get('visible') and item('policy-split'), 'theme restart', 60)
        assert_theme(preference, startup=True)
    passed('Native theme restored before show; Windows DWM title bar matches saved dark/light/system preference after startup and process restart; manual changes persist')


def verify_windows_core_directories():
    # Observe Explorer itself, then close only the matching fixture directory.
    # A successful launch/ack alone cannot prove the expected folder opened.
    script = r'''
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
$expected = [IO.Path]::GetFullPath($env:PINROUTE_EXPECTED_DIRECTORY).TrimEnd('\')
$shell = New-Object -ComObject Shell.Application
$deadline = [DateTime]::UtcNow.AddSeconds(15)
while ([DateTime]::UtcNow -lt $deadline) {
    foreach ($window in @($shell.Windows())) {
        try {
            $actual = [IO.Path]::GetFullPath($window.Document.Folder.Self.Path).TrimEnd('\')
            if ([string]::Equals($actual, $expected, [StringComparison]::OrdinalIgnoreCase)) {
                $window.Quit()
                @{path=$actual; opened=$true; closed=$true} | ConvertTo-Json -Compress
                exit 0
            }
        } catch {}
    }
    Start-Sleep -Milliseconds 200
}
throw "Explorer did not open the expected directory: $expected"
'''
    evidence = []
    for kind in ['custom', 'current', 'unicode']:
        command('open-core-directory', kind=kind)
        directory = Path(read(DATA / 'opened-directory.json')['path'])
        if kind == 'current':
            assert (directory / 'mihomo.exe').is_file()
        else:
            assert (directory / 'README.txt').is_file()
            assert not (directory / 'mihomo.exe').exists()
        result = subprocess.run(['powershell', '-NoProfile', '-NonInteractive', '-Command', script],
                                env=dict(os.environ, PINROUTE_EXPECTED_DIRECTORY=str(directory)),
                                capture_output=True, encoding='utf-8-sig', timeout=25,
                                creationflags=subprocess.CREATE_NO_WINDOW)
        assert result.returncode == 0, result.stdout + result.stderr
        evidence.append(dict(kind=kind, **json.loads(result.stdout)))
    (OUT / 'opened-core-directories.json').write_text(json.dumps(evidence, ensure_ascii=False, indent=2), encoding='utf-8')
    passed('Explorer opens current core location and empty custom install directory without false errors; Unicode and spaces work; only matching test windows are closed')


def screenshot(name):
    if WINDOWS:
        from PIL import ImageGrab
        ImageGrab.grab(all_screens=True).save(OUT / f'{name}.png')
    else:
        subprocess.run(['scrot', str(OUT / f'{name}.png')], check=True)
    (OUT / f'{name}.json').write_text(json.dumps(state(), ensure_ascii=False, indent=2), encoding='utf-8')


def escape():
    # Windows dismisses one submenu level per Escape. Observe the native
    # tracking state so catalogue assertions start only after the root closes.
    for _ in range(3):
        if WINDOWS:
            user.keybd_event(0x1b, 0, 0, 0)
            user.keybd_event(0x1b, 0, 2, 0)
        else:
            subprocess.run(['xdotool', 'key', 'Escape'], check=True)
        time.sleep(.4)
        if state().get('menuTracking') is False:
            return
    wait(lambda: state().get('menuTracking') is False, 'native menus fully dismissed', 3)


def rect(id, group, native_handle=None):
    snapshot = state()
    value = item(id, snapshot.get('items', []))
    if not value:
        return None
    if WINDOWS:
        hmenu = native_handle or (user.GetSubMenu(snapshot['hmenu'], item(group, snapshot['items'])['index']) if group else snapshot['hmenu'])
        box = wintypes.RECT()
        if user.GetMenuItemRect(None, hmenu, value['index'], ctypes.byref(box)) and box.right > box.left:
            return ((box.left + box.right) // 2, (box.top + box.bottom) // 2)
    else:
        label = value.get('text', '').replace('&&', '&')
        # Read labels and widget geometry from the same UI observation. The
        # separate faster geometry file can still contain the previous label.
        for row in snapshot.get('rows', []):
            if (row.get('text') or '').replace('_', '') == label and row['width'] > 0:
                return (row['x'] + row['width'] // 2, row['y'] + row['height'] // 2)
    return None


def open_root():
    wait(lambda: state().get('menuTracking') is False, 'previous native menu dismissed')
    # Repeatedly opening the same submenu leaves the cursor at the same point.
    # Move away before opening, then wait for actual tracking before hovering;
    # GetMenuItemRect can still return cached geometry for a closed popup.
    if WINDOWS:
        user.SetCursorPos(0, 0)
    else:
        subprocess.run(['xdotool', 'mousemove', '--sync', '0', '0'], check=True)
    command('popup')
    wait(lambda: state().get('menuTracking') is True, 'native tracking loop')


def popup_path(path):
    # Open the root and hover its real children, as a tray user does. Standalone
    # submenu popups hold an extra Muda borrow for the entire tracking loop.
    open_root()
    parent = ''
    native_handle = state()['hmenu'] if WINDOWS else None
    for child in path:
        x, y = wait(lambda: rect(child, parent, native_handle), 'submenu entry ' + child)
        if WINDOWS:
            user.SetCursorPos(x, y)
        else:
            subprocess.run(['xdotool', 'mousemove', '--sync', str(x), str(y)], check=True)
        time.sleep(.7)
        if WINDOWS:
            # Muda has separate handles for a submenu attached to its parent
            # and for that submenu opened as an independent context popup.
            native_handle = user.GetSubMenu(native_handle, item(child)['index'])
            assert native_handle, 'missing attached submenu ' + child
        parent = child
    return native_handle


def click(id, group='', capture=None, path=None):
    native_handle = popup_path(path or ([group] if group else []))
    xy = wait(lambda: rect(id, group, native_handle), 'native rectangle ' + id)
    time.sleep(.35)
    if capture:
        screenshot(capture)
    click_position(xy)


def click_position(xy):
    x, y = xy
    if WINDOWS:
        user.SetCursorPos(x, y)
        user.mouse_event(2, 0, 0, 0, 0)
        user.mouse_event(4, 0, 0, 0, 0)
    else:
        subprocess.run(['xdotool', 'mousemove', '--sync', str(x), str(y), 'click', '1'], check=True)
    time.sleep(.4)


def native_structure(group):
    snapshot = state()
    if WINDOWS:
        handle = user.GetSubMenu(snapshot['hmenu'], item(group, snapshot['items'])['index'])
        return [user.GetMenuItemID(handle, i) for i in range(user.GetMenuItemCount(handle))]
    return [(v['text'], v['x'], v['y'], v['width'], v['height']) for v in snapshot.get('rows', [])]


def root_width():
    snapshot = state()
    show = item('show', snapshot.get('items', []))
    if not show:
        return None
    if WINDOWS:
        box = wintypes.RECT()
        if user.GetMenuItemRect(None, snapshot['hmenu'], show['index'], ctypes.byref(box)):
            return box.right - box.left
    else:
        for row in snapshot.get('rows', []):
            if row.get('text') == show['text']:
                return row['width']
    return None


def passed(name):
    checks.append(name)
    print('PASS:', name, flush=True)


def clipboard():
    if WINDOWS:
        if not user.OpenClipboard(None):
            return None
        try:
            handle = user.GetClipboardData(13)
            if not handle:
                return None
            pointer = kernel.GlobalLock(handle)
            try:
                return ctypes.wstring_at(pointer) if pointer else None
            finally:
                kernel.GlobalUnlock(handle)
        finally:
            user.CloseClipboard()
    try:
        return subprocess.check_output(['xclip', '-selection', 'clipboard', '-o'], text=True,
                                       stderr=subprocess.DEVNULL, timeout=3)
    except (subprocess.CalledProcessError, subprocess.TimeoutExpired):
        return None


def process_exists(pid):
    if WINDOWS:
        kernel.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
        kernel.OpenProcess.restype = wintypes.HANDLE
        kernel.CloseHandle.argtypes = [wintypes.HANDLE]
        kernel.GetExitCodeProcess.argtypes = [wintypes.HANDLE, ctypes.POINTER(wintypes.DWORD)]
        handle = kernel.OpenProcess(0x1000, False, pid)
        if not handle:
            return False
        code = wintypes.DWORD()
        if not kernel.GetExitCodeProcess(handle, ctypes.byref(code)):
            kernel.CloseHandle(handle)
            raise ctypes.WinError()
        kernel.CloseHandle(handle)
        return code.value == 259
    try:
        os.kill(pid, 0)
        return True
    except ProcessLookupError:
        return False


def proxy_settings():
    if WINDOWS:
        import winreg
        result = {}
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, r'Software\Microsoft\Windows\CurrentVersion\Internet Settings') as key:
            for name in ['ProxyEnable', 'ProxyServer', 'ProxyOverride', 'AutoConfigURL', 'AutoDetect']:
                try:
                    result[name] = winreg.QueryValueEx(key, name)
                except FileNotFoundError:
                    result[name] = None
        return result
    return sorted(subprocess.check_output(['gsettings', 'list-recursively', 'org.gnome.system.proxy'], text=True).splitlines())


def run():
    global app
    if not WINDOWS:
        # Same isolated settings for the fixture and the external observer.
        os.environ.setdefault('XDG_CONFIG_HOME', str(OUT / 'os-config'))
        os.environ.setdefault('XDG_RUNTIME_DIR', str(OUT / 'os-runtime'))
        Path(os.environ['XDG_RUNTIME_DIR']).mkdir(mode=0o700, exist_ok=True)
    original_proxy = proxy_settings()
    exe = ROOT / 'target' / 'debug' / ('pinroute.exe' if WINDOWS else 'pinroute')
    env = dict(os.environ, PINROUTE_TRAY_SMOKE_DIR=str(DATA))
    with (OUT / 'app.log').open('w', encoding='utf-8') as log:
        app = subprocess.Popen([str(exe)], env=env, stdout=log, stderr=log)
        try:
            wait(lambda: state().get('visible') and item('policy-split'), 'fixture startup', 60)
            if WINDOWS:
                verify_windows_themes(exe, env, log)
                verify_windows_core_directories()
            assert len(state()['items']) == 11
            command('presentation', mode='working')
            wait(lambda: '正在连接' in item('status')['text'], 'connecting before popup')
            open_root()
            before_toggle = wait(lambda: rect('toggle', ''), 'connecting action rectangle')
            before_width = root_width()
            screenshot('live-connecting-menu')
            command('presentation', mode='connected')
            wait(lambda: '已连接' in item('status')['text'] and item('toggle')['text'] == '断开连接' and item('toggle')['enabled'], 'connection completes while menu remains open', 8)
            assert state()['menuTracking'] is True
            assert state()['toggleAction'] == 'disconnect'
            assert rect('toggle', '') == before_toggle, (before_toggle, rect('toggle', ''))
            assert root_width() == before_width, (before_width, root_width())
            screenshot('live-connected-menu')
            click_position(before_toggle)
            wait(lambda: state().get('connected') is False, 'live action actually disconnects')
            passed('open menu follows connection completion without moving rows; updated action really disconnects')
            open_root()
            before_width = wait(root_width, 'native compact menu width')
            command('long-feedback')
            time.sleep(2)
            assert root_width() == before_width
            screenshot('compact-root-stable')
            escape()
            wait(lambda: '需要关注' in item('status')['text'], 'short notice after dismissal')
            open_root()
            assert wait(root_width, 'menu width with long notice') <= 320
            wait(lambda: rect('status', ''), 'actual status heading')
            screenshot('long-notice-root')
            escape()
            passed('compact root keeps 11 rows; long notices cannot resize the open menu')
            for policy in ['global', 'direct', 'split']:
                click('policy-' + policy, 'policies', 'policy-' + policy, path=['policies'])
                def synced():
                    s = state()
                    return (s.get('directOnly') == (policy == 'direct') and
                            s.get('globalProxy') == (policy == 'global') and
                            all(item('policy-' + p).get('checked') == (p == policy) for p in ['global', 'direct', 'split']))
                wait(synced, 'native checkbox + backend ' + policy)
                persisted = read(DATA / 'state.json')
                assert persisted['directOnly'] == (policy == 'direct'), persisted
                assert persisted['globalProxy'] == (policy == 'global'), persisted
                # Clicking an already selected native check must not deselect it.
                click('policy-' + policy, 'policies')
                wait(synced, 'selected choice remains checked ' + policy)
            passed('pointer clicks, exclusive native checkboxes and persisted routing settings')
            assert all(not child.get('children') for row in state()['items'] for child in row.get('children') or [])
            passed('every tray choice uses at most one submenu level')

            for _ in range(4):
                click('exit-auto', 'regions')
                wait(lambda: state().get('defaultExitMode') == 'auto' and item('exit-auto').get('checked') and not item('region:US').get('checked'), 'all-node automatic choice')
                assert item('lines-auto')
                click('region:US', 'regions')
                wait(lambda: state().get('defaultExitMode') == 'region' and item('region:US').get('checked') and not item('exit-auto').get('checked'), 'restore country choice')
            passed('all-node auto and regional default remain exclusive after native pointer clicks')

            pins = [v for v in item('lines')['children'] if v['id'].startswith('pin:')]
            pin = pins[0]['id']
            click(pin, 'lines')
            wait(lambda: item(pin).get('checked') and not item('auto:US').get('checked'), 'fixed node check')
            command('quarantine')
            wait(lambda: not item(pin).get('enabled') and item(pin).get('checked'), 'quarantined fixed node retained')
            click('auto:US', 'lines', 'quarantined-pin')
            wait(lambda: item('auto:US').get('checked') and state().get('selectedRegionPin') is None, 'release stale pin')
            passed('fixed node check, quarantine disables selection, auto selection releases stale pin')

            popup_path(['lines'])
            wait(lambda: rect('auto:US', 'lines'), 'open lines menu')
            # Structure must remain stable while user is pointing at the menu.
            before = native_structure('lines')
            position = rect('auto:US', 'lines')
            command('catalogue')
            time.sleep(2)
            assert native_structure('lines') == before
            assert rect('auto:US', 'lines') == position
            screenshot('open-menu-stable')
            escape()
            wait(lambda: any('native-added-node' in v['id'] for v in item('lines')['children']), 'closed menu reconciles catalogue')
            passed('open menu structure frozen; changes reconcile after dismissal')

            command('close')
            wait(lambda: state().get('visible') is False, 'hide before failing action')
            command('reject-pin')
            click('pin:US:native-added-node', 'lines')
            wait(lambda: '需要关注' in item('status').get('text', ''), 'failed action feedback')
            assert not item('pin:US:native-added-node')['checked']
            assert item('auto:US')['checked']
            time.sleep(6)
            assert '需要关注' in item('status')['text']
            assert state()['visible'] is False
            passed('rejected stale choice rolls back native check; error persists without restoring window')

            open_root()
            wait(lambda: rect('show', ''), 'compact root menu')
            screenshot('root-menu')
            escape()
            click('status')
            wait(lambda: state().get('visible') and not state().get('minimized'), 'status opens overview')
            passed('status click opens the overview for actionable details')
            command('close')
            wait(lambda: state().get('visible') is False, 'close hides main window')
            assert app.poll() is None
            click('show')
            wait(lambda: state().get('visible') and not state().get('minimized'), 'restore closed window')
            command('minimize')
            wait(lambda: state().get('minimized'), 'minimized main window')
            click('show')
            wait(lambda: state().get('visible') and not state().get('minimized'), 'restore minimized window')
            screenshot('restored-window')
            if WINDOWS:
                assert titlebar_theme() == 'dark', 'restored window lost its saved native theme'
            passed('close hides app; native Show click restores hidden and minimized main window')

            command('start-core')
            core = read(DATA / 'core.json')
            if os.environ.get('PINROUTE_TRAY_SMOKE_PROXY') == '1':
                assert proxy_settings() != original_proxy, 'system proxy was not applied'
                assert list(DATA.glob('*proxy*backup*')), 'missing proxy recovery backup'
            assert process_exists(core['pid'])
            with socket.create_connection(('127.0.0.1', core['port']), timeout=2):
                pass
            click('quit', capture='quit-menu')
            assert app.wait(timeout=30) == 0
            assert not process_exists(core['pid']), 'Mihomo survived app exit'
            assert not (DATA / 'runtime' / 'local-core.pid').exists()
            try:
                socket.create_connection(('127.0.0.1', core['port']), timeout=1).close()
                raise AssertionError('core listener still open')
            except OSError:
                pass
            assert not list(DATA.glob('*proxy*backup*'))
            assert proxy_settings() == original_proxy, 'native Quit did not restore OS proxy settings'
            passed('native Quit exits cleanly, restores OS proxy settings, stops real Mihomo, removes PID and closes listener')
        except BaseException:
            screenshot('failure')
            raise
        finally:
            if app.poll() is None:
                app.terminate()
                try:
                    app.wait(timeout=8)
                except subprocess.TimeoutExpired:
                    app.kill()
    report = dict(platform=platform.platform(), checks=checks, result='PASS',
                  scope='Actual tray menu object via native context popup; OS pointer input; isolated app settings; real core; system proxy apply/restore on disposable CI runner. Notification-area icon discovery is outside this fixture.')
    (OUT / 'report.json').write_text(json.dumps(report, ensure_ascii=False, indent=2), encoding='utf-8')


if __name__ == '__main__':
    run()
