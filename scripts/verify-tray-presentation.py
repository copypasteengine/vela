"""Inspect actual AppKit menu geometry and image templates after tray updates.
No Accessibility or screen-recording permission is required. This checks native
objects; Windows/Linux pointer input remains in verify-native-tray.py.
"""
import importlib.util
import json
import os
from pathlib import Path
import subprocess
import sys
import time

if sys.platform != 'darwin':
    raise SystemExit('This native presentation check requires macOS')
spec = importlib.util.spec_from_file_location('native_tray', Path(__file__).with_name('verify-native-tray.py'))
native = importlib.util.module_from_spec(spec)
spec.loader.exec_module(native)
checks = []
with (native.OUT / 'app.log').open('w') as log:
    app = subprocess.Popen([str(native.ROOT / 'target/debug/pinroute')],
        env=dict(os.environ, PINROUTE_TRAY_SMOKE_DIR=str(native.DATA)), stdout=log, stderr=log)
    native.app = app
    try:
        native.wait(lambda: native.state().get('nativePresentation'), 'native fixture startup', 40)
        # Keep the actual AppKit popup in its native tracking loop throughout
        # the transition; ordinary framework events may wait for dismissal.
        native.command('presentation', mode='working')
        native.wait(lambda: '正在连接' in native.item('status')['text'], 'connecting status')
        native.command('popup')
        native.wait(lambda: native.state().get('menuTracking'), 'actual AppKit tracking loop')
        opened = native.state()
        (native.OUT / 'live-opening.json').write_text(json.dumps(opened, ensure_ascii=False, indent=2))
        started = time.monotonic()
        native.command('presentation', mode='connected')
        native.wait(lambda: '已连接' in native.item('status')['text'] and native.item('toggle')['text'] == '断开连接' and native.item('toggle')['enabled'], 'live connected status without dismissal', 5)
        connected = native.state()
        (native.OUT / 'live-connected.json').write_text(json.dumps(connected, ensure_ascii=False, indent=2))
        assert connected['menuTracking'] is True
        assert connected['toggleAction'] == 'disconnect'
        assert connected['nativePresentation']['width'] == opened['nativePresentation']['width']
        assert connected['nativePresentation']['height'] == opened['nativePresentation']['height']
        transition_seconds = time.monotonic() - started
        native.command('presentation', mode='failed')
        native.wait(lambda: '需要关注' in native.item('status')['text'] and native.item('toggle')['text'] == '连接' and native.item('toggle')['enabled'], 'live failure/retry state', 5)
        assert native.state()['menuTracking'] is True
        assert native.state()['toggleAction'] == 'connect'
        native.command('dismiss-menu')
        native.wait(lambda: not native.state().get('menuTracking'), 'AppKit menu dismissal')
        samples = []
        for mode, expected in [('disconnected', '未连接'), ('connected', '已连接'),
                               ('working', '正在连接'), ('warning', '需要关注'), ('disconnected', '未连接')]:
            native.command('presentation', mode=mode)
            native.wait(lambda: expected in native.item('status')['text'], 'status ' + mode)
            sample = native.state()
            image = sample['nativePresentation']
            assert image['template'] is True, (mode, image)
            assert image['imageHash']
            assert len(sample['items']) == 11
            assert image['width'] <= 260, image
            samples.append(dict(mode=mode, **image))
            (native.OUT / f'{mode}.json').write_text(json.dumps(sample, ensure_ascii=False, indent=2))
        assert len({sample['imageHash'] for sample in samples[:4]}) == 4, samples
        assert samples[0]['imageHash'] == samples[-1]['imageHash'], samples
        baseline_width = samples[-1]['width']
        native.command('long-feedback')
        native.wait(lambda: '需要关注' in native.item('status')['text'], 'long error notice')
        assert native.state()['nativePresentation']['width'] <= 260
        checks = ['open AppKit menu updates connection, action binding and retry state without dismissal or geometry changes',
                  'four different native images retain template rendering through status transitions',
                  'root has 11 rows, stays compact across statuses, and long errors do not widen it']
        report = dict(result='PASS', transitionSeconds=transition_seconds, samples=samples, checks=checks,
                      scope='Actual NSStatusItem NSImage.isTemplate and NSMenu.size; actual AppKit popup tracking with backend state transitions; no simulated mouse clicks or screenshots.')
        (native.OUT / 'report.json').write_text(json.dumps(report, ensure_ascii=False, indent=2))
        print(json.dumps(report, ensure_ascii=False, indent=2))
    finally:
        if app.poll() is None:
            if native.state().get('menuTracking'):
                try:
                    native.command('dismiss-menu')
                    native.wait(lambda: not native.state().get('menuTracking'), 'dismiss before cleanup', 5)
                except Exception:
                    pass
            subprocess.run(['swift', '-module-cache-path', '/private/tmp/pinroute-swift-cache', '-e',
                f'import AppKit; if let app = NSRunningApplication(processIdentifier: {app.pid}) {{ _ = app.terminate() }}'],
                check=True, timeout=30)
            app.wait(timeout=20)
