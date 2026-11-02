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
        samples = []
        for mode, expected in [('disconnected', '未连接'), ('connected', '已连接'),
                               ('working', '正在连接'), ('warning', '已连接'), ('disconnected', '未连接')]:
            native.command('presentation', mode=mode)
            native.wait(lambda: expected in native.item('status')['text'], 'status ' + mode)
            if mode == 'warning':
                native.wait(lambda: '有提示' in native.item('details')['text'], 'warning update')
            sample = native.state()
            image = sample['nativePresentation']
            assert image['template'] is True, (mode, image)
            assert image['imageHash']
            assert len(sample['items']) == 12
            assert image['width'] <= 260, image
            samples.append(dict(mode=mode, **image))
            (native.OUT / f'{mode}.json').write_text(json.dumps(sample, ensure_ascii=False, indent=2))
        assert len({sample['imageHash'] for sample in samples[:4]}) == 4, samples
        assert samples[0]['imageHash'] == samples[-1]['imageHash'], samples
        baseline_width = samples[-1]['width']
        native.command('long-feedback')
        native.wait(lambda: '操作失败' in native.item('activity')['text'], 'long error notice')
        assert native.state()['nativePresentation']['width'] == baseline_width
        assert native.item('activity')['text'].endswith('…')
        checks = ['four different native images retain template rendering through status transitions',
                  'root has 12 rows, stays compact across statuses, and long errors do not widen it']
        report = dict(result='PASS', samples=samples, checks=checks,
                      scope='Actual NSStatusItem NSImage.isTemplate and NSMenu.size; no simulated menu clicks or screenshots.')
        (native.OUT / 'report.json').write_text(json.dumps(report, ensure_ascii=False, indent=2))
        print(json.dumps(report, ensure_ascii=False, indent=2))
    finally:
        if app.poll() is None:
            subprocess.run(['swift', '-module-cache-path', '/private/tmp/pinroute-swift-cache', '-e',
                f'import AppKit; if let app = NSRunningApplication(processIdentifier: {app.pid}) {{ _ = app.terminate() }}'],
                check=True, timeout=30)
            app.wait(timeout=20)
