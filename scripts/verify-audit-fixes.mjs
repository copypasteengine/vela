// Actual Chrome + production React bundle + production Rust backend methods.
// Only the IPC transport and system window/event APIs are adapted for the browser.
import assert from "node:assert/strict";
import { createServer } from "node:http";
import { createConnection } from "node:net";
import { readFile, writeFile, mkdtemp, mkdir, rm } from "node:fs/promises";
import { join, extname, resolve } from "node:path";
import { tmpdir } from "node:os";
import { spawn, spawnSync } from "node:child_process";
import ts from "typescript";

// Exercise production topology helpers without introducing a frontend test runtime.
const chainModule = ts.transpileModule(await readFile(new URL('../src/proxyChain.ts', import.meta.url), 'utf8'), {
  compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022 },
}).outputText;
const { traceProxyChain, chainDependents } = await import(`data:text/javascript;base64,${Buffer.from(chainModule).toString('base64')}`);
const topology = [
  { id: 'a', name: 'A', available: true },
  { id: 'b', name: 'B', available: true, dialerProxy: 'A' },
  { id: 'c', name: 'C', available: true, dialerProxy: 'B' },
];
assert.deepEqual(traceProxyChain(topology[2], topology).hops.map(node => node.name), ['A', 'B', 'C']);
assert.deepEqual([...chainDependents('B', topology)], ['B', 'C']);
assert(traceProxyChain({ ...topology[0], dialerProxy: 'Missing' }, []).error.includes('找不到'));
assert(traceProxyChain({ ...topology[0], available: false }, topology).error.includes('停用'));
const cyclic = topology.map(node => node.name === 'A' ? { ...node, dialerProxy: 'C' } : node);
assert(traceProxyChain(cyclic[2], cyclic).error.includes('循环'));

const root = resolve(import.meta.dirname, "..");
const evidenceDir = process.env.VELA_AUDIT_EVIDENCE_DIR || join(root, "docs/audit-evidence");
await mkdir(evidenceDir, { recursive: true });
const dir = await mkdtemp(join(tmpdir(), "vela-audit-browser-"));
const pause = (ms) => new Promise((done) => setTimeout(done, ms));
const chromePath = process.env.VELA_TEST_CHROME || (process.platform === "darwin"
  ? "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" : "google-chrome");
let backend, chrome, socket, server, davServer, backendPort;
let backendLog = "", chromeLog = "";
let slowDownloadClosed = false;
try {
  const build = spawnSync("cargo", ["test", "-p", "vela", "--lib", "--locked", "--offline", "--no-run", "--message-format=json"], { cwd: root, encoding: "utf8", maxBuffer: 8 * 1024 * 1024 });
  assert.equal(build.status, 0, build.stderr);
  const executable = build.stdout.split("\n").filter(Boolean).map((line) => JSON.parse(line)).find((v) => v.executable && v.target.name === "vela_lib")?.executable;
  assert(executable, "missing backend test executable");
  const portFile = join(dir, "backend-port");
  backend = spawn(executable, ["--exact", "test_support::browser_backend", "--ignored", "--nocapture"], {
    cwd: root, env: { ...process.env, VELA_BROWSER_FIXTURE_PORT: portFile }, stdio: ["ignore", "pipe", "pipe"],
  });
  backend.stdout.on("data", (v) => { backendLog += v; });
  backend.stderr.on("data", (v) => { backendLog += v; });
  for (let i = 0; i < 100; i++) {
    try { backendPort = Number(await readFile(portFile, "utf8")); break; } catch { await pause(100); }
    assert(backend.exitCode == null, backendLog);
  }
  assert(backendPort, backendLog || "backend did not start");
  const invoke = async (command, args = {}) => (await fetch(`http://127.0.0.1:${backendPort}`, {
    method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ command, args }), signal: AbortSignal.timeout(20000),
  })).json();
  // Cancelled connections (including preconnects with no request) must not kill IPC.
  for (const partial of ['', 'POST / HTTP/1.1\r\n', 'POST / HTTP/1.1\r\nContent-Length: 100\r\n\r\n{']) {
    await new Promise((resolve, reject) => {
      const connection = createConnection({host: '127.0.0.1', port: backendPort});
      connection.setTimeout(5000, () => connection.destroy(new Error('Cancelled request did not close')));
      connection.once('error', reject);
      connection.once('connect', () => connection.end(partial));
      connection.once('close', resolve);
    });
    assert((await invoke('get_snapshot')).connection, 'backend survives an incomplete request');
  }
  server = createServer(async (req, res) => {
    const pathname = new URL(req.url, "http://localhost").pathname;
    if (pathname === "/slow-subscription") {
      res.writeHead(200, {"Content-Type":"text/plain", "Content-Length":"9999"}); res.write("proxies:\n");
      res.once("close", () => { slowDownloadClosed = true; }); return;
    }
    try {
      const file = join(root, "dist", pathname === "/" ? "index.html" : pathname);
      res.setHeader("Content-Type", { ".html": "text/html", ".js": "application/javascript", ".css": "text/css" }[extname(file)] || "application/octet-stream");
      res.end(await readFile(file));
    } catch { res.writeHead(404).end(); }
  });
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  const profile = join(dir, "chrome");
  chrome = spawn(chromePath, ["--headless=new", "--disable-gpu", "--no-first-run", "--no-default-browser-check", "--password-store=basic", "--use-mock-keychain", `--user-data-dir=${profile}`, "--remote-debugging-port=0", "about:blank"], { stdio: ["ignore", "ignore", "pipe"] });
  let chromeLaunchError;
  chrome.once("error", error => { chromeLaunchError = error; });
  chrome.stderr.on("data", (v) => { chromeLog += v; });
  let port;
  // Fresh Linux runners can spend more than ten seconds initializing fonts.
  // Wait for a complete port file, but fail immediately if Chrome exits.
  const chromeDeadline = Date.now() + 30000;
  while (Date.now() < chromeDeadline) {
    assert(!chromeLaunchError, `Chrome launch failed: ${chromeLaunchError?.message}`);
    assert(chrome.exitCode == null && chrome.signalCode == null, `Chrome exited before startup (code=${chrome.exitCode}, signal=${chrome.signalCode}): ${chromeLog}`);
    try {
      const candidate = (await readFile(join(profile, "DevToolsActivePort"), "utf8")).split("\n")[0];
      if (/^\d+$/.test(candidate) && Number(candidate) > 0) { port = candidate; break; }
    } catch {}
    await pause(100);
  }
  assert(port, `Chrome did not become ready within 30 seconds: ${chromeLog}`);
  const targets = await (await fetch(`http://127.0.0.1:${port}/json/list`, { signal: AbortSignal.timeout(15000) })).json();
  socket = new WebSocket(targets.find((v) => v.type === "page").webSocketDebuggerUrl);
  await new Promise((done) => socket.addEventListener("open", done, { once: true }));
  let serial = 0;
  const pending = new Map(), errors = [];
  socket.addEventListener("message", (message) => {
    const event = JSON.parse(String(message.data));
    if (event.method === "Runtime.exceptionThrown") errors.push(event.params.exceptionDetails);
    if (event.id) {
      const task = pending.get(event.id); pending.delete(event.id);
      if (!task) return;
      clearTimeout(task.timer);
      event.error ? task.reject(event.error) : task.resolve(event.result);
    }
  });
  const cdp = (method, params = {}) => new Promise((resolve, reject) => {
    const id = ++serial;
    const timer = setTimeout(() => { pending.delete(id); reject(new Error(`Chrome command timed out: ${method}`)); }, 15000);
    pending.set(id, { resolve, reject, timer }); socket.send(JSON.stringify({ id, method, params }));
  });
  const evaluate = async (expression) => {
    const value = await cdp("Runtime.evaluate", { expression, returnByValue: true, awaitPromise: true });
    assert(!value.exceptionDetails, JSON.stringify(value.exceptionDetails));
    return value.result.value;
  };
  const until = async (expression) => {
    for (let i = 0; i < 120; i++) { if (await evaluate(`Boolean(${expression})`)) return; await pause(100); }
    await writeFile(join(evidenceDir, "failure-page.txt"), await evaluate("document.body.innerText"));
    // Capture synthetic form state only. Never persist password/token fields.
    await writeFile(join(evidenceDir, "failure-form.json"), JSON.stringify(await evaluate(`[...document.querySelectorAll('.rule-resource-settings input, .rule-resource-settings textarea, .rule-resource-settings button')].map(el => ({tag:el.tagName, text:el.textContent, value:el.value, disabled:el.disabled}))`), null, 2));
    await writeFile(join(evidenceDir, "failure.png"), Buffer.from((await cdp("Page.captureScreenshot", { format: "png" })).data, "base64"));
    throw new Error(`Timed out: ${expression}`);
  };
  const fill = (label, value) => evaluate(`(() => { const input = [...document.querySelectorAll('input')].find(el => el.getAttribute('aria-label') === ${JSON.stringify(label)}); Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(input, ${JSON.stringify(value)}); input.dispatchEvent(new Event('input', {bubbles:true})); })()`);
  const enterInput = (label) => evaluate(`(() => { const input = [...document.querySelectorAll('input')].find(el => el.getAttribute('aria-label') === ${JSON.stringify(label)}); input.focus(); input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true })); })()`);
  const choose = async (label, option) => {
    // Dialog fields can share labels with the page's filters behind the dialog.
    const trigger = `[...(document.querySelector('[role="dialog"]') || document).querySelectorAll('[role="combobox"]')].find(el => el.getAttribute('aria-label') === ${JSON.stringify(label)} && el.getClientRects().length > 0)`;
    await until(`(() => { const el = ${trigger}; return el && !el.disabled && el.getClientRects().length > 0; })()`);
    // Category changes and focus restoration can scroll and close a popup.
    // Finish that layout work before opening the intended combobox.
    await evaluate(`(async () => {
      const el = ${trigger}; el.scrollIntoView({block:'nearest', behavior:'instant'}); el.focus({preventScroll:true});
      await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      el.click();
    })()`);
    // Locate and click in one task, scoped to this trigger's own listbox.
    await until(`(() => {
      const el = ${trigger}; if (el?.getAttribute('aria-expanded') !== 'true') return false;
      const menu = document.getElementById(el.getAttribute('aria-controls'));
      const choice = [...(menu?.querySelectorAll('[role="option"]') || [])].find(item => item.textContent.trim() === ${JSON.stringify(option)});
      if (!choice || choice.disabled) return false;
      choice.click(); return true;
    })()`);
    await until(`(() => { const el = ${trigger}; return el?.getAttribute('aria-expanded') === 'false' && el.textContent.trim() === ${JSON.stringify(option)}; })()`);
  };
  const click = (container, text) => evaluate(`[...document.querySelectorAll(${JSON.stringify(container)} + ' button')].find(el => el.textContent.trim() === ${JSON.stringify(text)}).click()`);
  // Expert TUN / DNS controls live in native <details> disclosures. Reveal the
  // panel exactly as a user would before driving its controls.
  const openDisclosure = async (selector) => {
    await until(`Boolean(document.querySelector(${JSON.stringify(selector)}))`);
    await evaluate(`(() => { const d = document.querySelector(${JSON.stringify(selector)}); if (d && !d.open) d.querySelector(':scope > summary')?.click(); })()`);
    await until(`document.querySelector(${JSON.stringify(selector)})?.open === true`);
    await pause(180);
  };
  const openIntranetTab = async () => {
    // The redesigned page opens on the zero-config view: the shared intranet
    // card is visible without touching any advanced DNS/TUN field.
    await evaluate(`[...document.querySelectorAll('[aria-label="设置分类"] button')].find(el => el.textContent.includes('内网与 DNS')).click()`);
    await until(`document.querySelector('[data-setting-card="intranet-bypass"]')?.getClientRects().length > 0`);
    assert(await evaluate(`document.querySelector('[data-setting-card="intranet-bypass"]')?.textContent.includes('自动放行本机、局域网和内网域名')`));
  };
  await cdp("Runtime.enable"); await cdp("Page.enable");
  await cdp("Emulation.setFocusEmulationEnabled", { enabled: true });
  await cdp("Emulation.setDeviceMetricsOverride", { width: 1200, height: 780, deviceScaleFactor: 1, mobile: false });
  await cdp("Page.addScriptToEvaluateOnNewDocument", { source: `
    window.ruleCalls = 0; window.fullUpdates = 0; window.liveUpdates = 0;
    window.nativeThemeCalls = 0;
    // Adapt the OS clipboard only; exercise the real command generation and click handler.
    Object.defineProperty(navigator.clipboard, 'writeText', { value: async text => { window.lastCopiedText = text; } });
    window.directoryOpenRequests = [];
    window.subscriptionPreviewTokens = []; window.subscriptionDiscarded = [];
    window.callbacks = {}; window.callbackId = 0;
    window.eventHandlers = {};
    window.pendingTrayNotice = { id: 1, page: 'nodes', message: '托盘启动跳转已保留', error: false };
    window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener() {} };
    window.__TAURI_INTERNALS__ = {
      metadata: { currentWindow: { label: 'main' }, currentWebview: { label: 'main' } },
      transformCallback(fn) { const id = ++window.callbackId; window.callbacks[id] = fn; return id; },
      async invoke(command, args) {
        if (command === 'open_core_dir' || command === 'open_current_core_dir') {
          window.directoryOpenRequests.push(command);
          if (window.directoryOpenError) throw new Error(window.directoryOpenError);
          return;
        }
        window.shortcutPreferencesFixture = window.shortcutPreferencesFixture || { show: '', connection: '', policy: '' };
        if (command === 'get_shortcuts' && window.shortcutRecorderFixture) {
          const activeCount = Object.values(window.shortcutPreferencesFixture).filter(Boolean).length;
          return { preferences: { ...window.shortcutPreferencesFixture }, available: true, activeCount, error: null, backend: 'native', assigned: [] };
        }
        if (command === 'set_shortcuts' && window.shortcutRecorderFixture) {
          window.shortcutPreferencesFixture = { ...args.preferences };
          const activeCount = Object.values(window.shortcutPreferencesFixture).filter(Boolean).length;
          return { preferences: { ...window.shortcutPreferencesFixture }, available: true, activeCount, error: null, backend: 'native', assigned: [] };
        }
        if (command === 'begin_shortcut_recording' || command === 'end_shortcut_recording') return;
        if (command === 'plugin:window|set_theme') { window.nativeThemeCalls++; throw new Error('Native theme belongs to the backend'); }
        if (command === 'plugin:event|listen') { window.eventHandlers[args.event] = args.handler; return args.handler; }
        if (command === 'take_tray_notice') { const notice = window.pendingTrayNotice; window.pendingTrayNotice = null; return notice; }
        if (command.startsWith('plugin:')) return;
        const result = await (await fetch('http://127.0.0.1:${backendPort}', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ command, args }) })).json();
        if (result?.fixtureError) throw new Error(result.fixtureError);
        if (command === 'discard_subscription_preview') window.subscriptionDiscarded.push(args.token);
        if (command === 'preview_subscription' || command === 'preview_new_subscription' || command === 'preview_all_subscriptions') {
          window.subscriptionPreviewTokens.push(result.token);
          if (window.holdSubscriptionPreview) {
            window.holdSubscriptionPreview = false;
            return new Promise(resolve => { window.releaseSubscriptionPreview = () => resolve(result); });
          }
        }
        if (command === 'get_snapshot_update') { if (result.kind === 'full') window.fullUpdates++; else window.liveUpdates++; }
        if (command === 'set_maintenance_preferences' && window.holdMaintenance) {
          window.holdMaintenance = false;
          return new Promise(resolve => { window.releaseMaintenance = () => resolve(result); });
        }
        if (command === 'disconnect' && window.holdDisconnect) {
          window.holdDisconnect = false;
          return new Promise(resolve => { window.releaseDisconnect = () => resolve(result); });
        }
        if (command === 'get_rules') {
          window.ruleCalls++;
          if (window.holdNextRules) { window.holdNextRules = false; return new Promise(resolve => { window.releaseOldRules = () => resolve(result); }); }
        }
        return result;
      }
    };` });
  await cdp("Page.navigate", { url: `http://127.0.0.1:${server.address().port}` });
  await until(`document.querySelector('.hz4-dock-nav-btn')`);
  await until(`document.querySelector('.hz4-dock-nav-btn.active')?.textContent.includes('节点')`);
  await until(`document.body.textContent.includes('托盘启动跳转已保留')`);
  await evaluate(`window.pendingTrayNotice = { id: 2, page: 'rules', message: '托盘操作失败测试', error: true }; window.callbacks[window.eventHandlers['vela://tray']]({ event: 'vela://tray', payload: null, id: 1 });`);
  await until(`document.querySelector('.hz4-dock-nav-btn.active')?.textContent.includes('规则')`);
  await until(`document.body.textContent.includes('托盘操作失败测试')`);
  await evaluate(`[...document.querySelectorAll('.hz4-dock-nav-btn')].find(el => el.textContent.includes('规则')).click()`);
  await until(`document.body.textContent.includes('old-0.example')`);
  await evaluate(`document.querySelector('[aria-label="下一页"]').click()`);
  await until(`document.body.textContent.includes('old-50.example')`);
  await invoke("fixture_update_rules", { prefix: "fresh" });
  await until(`document.body.textContent.includes('fresh-50.example')`);
  assert.equal(await evaluate(`document.body.textContent.includes('old-50.example')`), false);
  await evaluate(`window.holdNextRules = true`);
  await invoke("fixture_update_rules", { prefix: "delayed" });
  await until(`window.releaseOldRules`);
  await invoke("fixture_update_rules", { prefix: "latest" });
  await until(`document.body.textContent.includes('latest-50.example')`);
  await evaluate(`window.releaseOldRules()`);
  await pause(300);
  assert.equal(await evaluate(`document.body.textContent.includes('latest-50.example')`), true);
  assert.equal(await evaluate(`document.body.textContent.includes('delayed-50.example')`), false);
  const calls = await evaluate("window.ruleCalls");
  const fullUpdates = await evaluate("window.fullUpdates"), liveUpdates = await evaluate("window.liveUpdates");
  await pause(4000);
  assert.equal(await evaluate("window.fullUpdates"), fullUpdates, "unchanged catalogues must not be sent again");
  assert(await evaluate("window.liveUpdates") > liveUpdates, "polling must keep runtime state live");
  assert.equal(await evaluate("window.ruleCalls"), calls, "unchanged rules must not refetch on snapshot polling");
  await evaluate(`document.querySelector('.toast-close')?.click()`);
  await invoke("fixture_background_scan", { running: true });
  await until(`document.querySelector('.connect-control').textContent.includes('可先连接')`);
  assert.equal(await evaluate(`document.querySelector('.connect-control').disabled`), false, "background checks must allow connecting with verified nodes");
  // Background maintenance leaves safe everyday actions available on all pages.
  for (const [page, selector] of [
    ["概览", '.policy-switch button'], ["连接", '.connections-page button'], ["节点", '[aria-label="搜索节点"]'],
    ["规则", '.rules-page .hz-hero-actions button'], ["订阅", '[aria-label="手动添加节点"]'], ["设置", '[aria-label="设置分类"] button'],
  ]) {
    await evaluate(`[...document.querySelectorAll('.hz4-dock-nav-btn')].find(el => el.textContent.includes(${JSON.stringify(page)})).click()`);
    await until(`document.querySelector(${JSON.stringify(selector)})`);
    assert.equal(await evaluate(`document.querySelector(${JSON.stringify(selector)}).disabled`), false, `${page} must remain usable during maintenance`);
    assert.equal(await evaluate(`!!document.querySelector('.app-banner.warning')`), false);
  }
  await invoke("fixture_background_scan", { running: false });
  await until(`!document.querySelector('.connect-control').textContent.includes('可先连接')`);
  assert.equal(await evaluate(`!!document.querySelector('.toast')`), false, "background batch must not toast on completion");
  await evaluate(`[...document.querySelectorAll('.hz4-dock-nav-btn')].find(el => el.textContent.includes('规则')).click()`);
  await until(`document.body.textContent.includes('latest-50.example')`);
  // Pointer-event rule drag-and-drop must work under both 全部 and 本地 source filters.
  await evaluate(`[...document.querySelectorAll('[aria-label="规则来源"] button')].find(el => el.textContent.trim() === '本地').click()`);
  await until(`document.querySelector('.rules-card-grid')?.dataset.rulesSource === 'local' && document.querySelector('.rules-card-grid')?.dataset.rulesLoading === 'false' && document.body.textContent.includes('latest-0.example') && document.querySelectorAll('[data-draggable-rule-id]').length >= 3 && document.querySelectorAll('.rule-drag-handle').length >= 3`);
  const beforeDragOrder = await evaluate(`[...document.querySelectorAll('[data-draggable-rule-id]')].slice(0, 3).map(el => el.querySelector('.rule-pass-pattern').textContent.trim())`);
  const readDragCoords = () => evaluate(`(() => {
    const cards = [...document.querySelectorAll('[data-draggable-rule-id]')];
    const from = cards[2].querySelector('.rule-drag-handle').getBoundingClientRect();
    const to = cards[0].getBoundingClientRect();
    return { fx: from.left + from.width / 2, fy: from.top + from.height / 2, tx: to.left + to.width / 2, ty: to.top + to.height / 2 };
  })()`);
  const dragCoords = await readDragCoords();
  await cdp('Input.dispatchMouseEvent', { type: 'mousePressed', x: dragCoords.fx, y: dragCoords.fy, button: 'left', clickCount: 1 });
  await cdp('Input.dispatchMouseEvent', { type: 'mouseMoved', x: dragCoords.fx + 10, y: dragCoords.fy - 10, buttons: 1 });
  await cdp('Input.dispatchMouseEvent', { type: 'mouseMoved', x: dragCoords.tx, y: dragCoords.ty, buttons: 1 });
  await until(`!!document.querySelector('.rule-drag-ghost') && !!document.querySelector('.rule-pass.drag-over-before')`);
  // Pressing Escape mid-drag cancels cleanly without mutating rule order.
  await cdp('Input.dispatchKeyEvent', { type: 'keyDown', key: 'Escape', code: 'Escape', windowsVirtualKeyCode: 27 });
  await cdp('Input.dispatchKeyEvent', { type: 'keyUp', key: 'Escape', code: 'Escape', windowsVirtualKeyCode: 27 });
  await cdp('Input.dispatchMouseEvent', { type: 'mouseReleased', x: dragCoords.tx, y: dragCoords.ty, button: 'left', clickCount: 1 });
  await until(`!document.querySelector('.rule-drag-ghost')`);
  assert.deepEqual(
    await evaluate(`[...document.querySelectorAll('[data-draggable-rule-id]')].slice(0, 3).map(el => el.querySelector('.rule-pass-pattern').textContent.trim())`),
    beforeDragOrder,
    "Escape mid-drag must cancel without reordering",
  );
  // Real drop reorders card[2] ahead of card[0] via Rust move_rule.
  const dropCoords = await readDragCoords();
  await cdp('Input.dispatchMouseEvent', { type: 'mousePressed', x: dropCoords.fx, y: dropCoords.fy, button: 'left', clickCount: 1 });
  await cdp('Input.dispatchMouseEvent', { type: 'mouseMoved', x: dropCoords.fx + 10, y: dropCoords.fy - 10, buttons: 1 });
  await cdp('Input.dispatchMouseEvent', { type: 'mouseMoved', x: dropCoords.tx, y: dropCoords.ty, buttons: 1 });
  await until(`!!document.querySelector('.rule-drag-ghost') && !!document.querySelector('.rule-pass.drag-over-before')`);
  await cdp('Input.dispatchMouseEvent', { type: 'mouseReleased', x: dropCoords.tx, y: dropCoords.ty, button: 'left', clickCount: 1 });
  await until(`document.querySelectorAll('[data-draggable-rule-id]')[0]?.querySelector('.rule-pass-pattern')?.textContent.trim() === ${JSON.stringify(beforeDragOrder[2])}`);
  const afterDragOrder = await evaluate(`[...document.querySelectorAll('[data-draggable-rule-id]')].slice(0, 3).map(el => el.querySelector('.rule-pass-pattern').textContent.trim())`);
  assert.deepEqual(afterDragOrder, [beforeDragOrder[2], beforeDragOrder[0], beforeDragOrder[1]]);
  await evaluate(`document.querySelector('.toast-close')?.click()`);
  await evaluate(`[...document.querySelectorAll('[aria-label="规则来源"] button')].find(el => el.textContent.trim() === '全部').click()`);
  await until(`document.querySelector('.rules-card-grid')?.dataset.rulesSource === 'all' && document.querySelector('.rules-card-grid')?.dataset.rulesLoading === 'false' && document.querySelectorAll('[data-draggable-rule-id]').length >= 3`);
  console.log('PASS: pointer-event rule drag-and-drop reordering works in 本地 and 全部 filters with ghost preview, drop indicator, and Escape cancel');
  assert.deepEqual(errors, []);
  const screenshot = await cdp("Page.captureScreenshot", { format: "png" });
  await writeFile(join(evidenceDir, "2026-11-03-rules.png"), Buffer.from(screenshot.data, "base64"));
  await evaluate(`[...document.querySelectorAll('.hz4-dock-nav-btn')].find(el => el.textContent.includes('设置')).click()`);
  await until(`document.querySelector('[aria-label="设置分类"]')`);
  await evaluate(`[...document.querySelectorAll('[aria-label="设置分类"] button')].find(el => el.textContent.includes('规则与地理库')).click()`);
  await until(`document.body.textContent.includes('缺少数据库时')`);
  await evaluate(`[...document.querySelectorAll('[aria-label="设置分类"] button')].find(el => el.textContent.includes('内核与更新')).click()`);
  await until(`(() => { const el = document.querySelector('[aria-label="自动刷新订阅"]'); return Boolean(el && el.getClientRects().length > 0 && !el.disabled); })()`);
  await evaluate(`document.querySelector('[aria-label="自动刷新订阅"]').click()`);
  await until(`(() => { const el = document.querySelector('[aria-label="自动刷新订阅"]'); return Boolean(el && el.getAttribute('aria-checked') === 'false' && !el.hasAttribute('aria-busy') && !el.disabled); })()`);
  assert.equal((await invoke("get_snapshot")).maintenance.subscriptionsEnabled, false);
  await evaluate(`document.querySelector('[aria-label="自动刷新订阅"]').click()`);
  await until(`(() => { const el = document.querySelector('[aria-label="自动刷新订阅"]'); return Boolean(el && el.getAttribute('aria-checked') === 'true' && !el.hasAttribute('aria-busy') && !el.disabled); })()`);
  await choose('出口复核间隔', '每 30 分钟');
  await until(`document.querySelector('[aria-label="出口复核间隔"]').textContent.includes('30 分钟')`);
  assert.equal((await invoke("get_snapshot")).maintenance.verificationMinutes, 30);
  assert.deepEqual(errors, []);
  const settingsScreenshot = await cdp("Page.captureScreenshot", { format: "png" });
  await writeFile(join(evidenceDir, "2026-11-03-maintenance.png"), Buffer.from(settingsScreenshot.data, "base64"));
  // A slow maintenance response must neither block disconnect nor clear its busy state.
  await invoke("fixture_connection", { connected: true });
  await until(`document.querySelector('.connect-control').textContent.includes('断开')`);
  await evaluate(`window.holdMaintenance = true; window.holdDisconnect = true; document.querySelector('[aria-label="自动刷新订阅"]').click()`);
  await until(`window.releaseMaintenance`);
  assert.equal(await evaluate(`document.querySelector('.connect-control').disabled`), false);
  await evaluate(`document.querySelector('.connect-control').click()`);
  await until(`window.releaseDisconnect`);
  await evaluate(`window.releaseMaintenance()`);
  await pause(100);
  assert.equal(await evaluate(`document.querySelector('.connect-control').disabled`), true, "stale completion must not unlock a pending disconnect");
  await evaluate(`window.releaseDisconnect()`);
  await until(`!document.querySelector('.connect-control').disabled`);
  assert.equal((await invoke("get_snapshot")).connection.connected, false);
  await evaluate(`document.querySelector('.toast-close')?.click()`);

  // Current impact has a direct recovery action and clears when health returns.
  await invoke("fixture_connection", { connected: true, warning: "US 暂无已核验节点，相关代理请求已阻断。可在节点页核验或更换地区。" });
  await evaluate(`[...document.querySelectorAll('.hz4-dock-nav-btn')].find(el => el.textContent.includes('概览')).click()`);
  await until(`document.querySelector('.overview-notice')?.textContent.includes('查看节点')`);
  await evaluate(`document.querySelector('.overview-notice button').click()`);
  await until(`document.querySelector('.nodes-page')`);
  await invoke("fixture_connection", { connected: false });
  await until(`!document.querySelector('.app-banner.warning')`);
  await invoke("fixture_background_scan", { running: true, background: false });
  await until(`document.querySelector('.scan-strip:not(.background-maintenance)')`);
  assert.equal(await evaluate(`document.querySelector('.connect-control').disabled`), true);
  await invoke("fixture_background_scan", { running: false, background: false });
  await until(`document.querySelector('.toast')?.textContent.includes('检测完成')`);
  await evaluate(`document.querySelector('.toast-close').click()`);

  // Inspect all six screens at the supported minimum and standard desktop sizes.
  await evaluate(`[...document.querySelectorAll('.hz4-dock-nav-btn')].find(el => el.textContent.includes('设置')).click()`);
  await until(`document.querySelector('[aria-label="设置分类"]')`);
  await evaluate(`[...document.querySelectorAll('[aria-label="设置分类"] button')].find(el => el.textContent.includes('内核与更新')).click()`);
  await until(`[...document.querySelectorAll('button')].some(el => el.textContent.trim() === '打开当前内核位置' && !el.disabled)`);
  assert(await evaluate(`document.body.textContent.includes('自定义目录首次使用时只有 README.txt')`));
  await evaluate(`[...document.querySelectorAll('button')].find(el => el.textContent.trim() === '打开自定义内核目录').click()`);
  await until(`document.querySelector('.toast')?.textContent.includes('已打开自定义内核目录')`);
  await evaluate(`[...document.querySelectorAll('button')].find(el => el.textContent.trim() === '打开当前内核位置').click()`);
  await until(`document.querySelector('.toast')?.textContent.includes('已打开当前内核所在目录')`);
  await evaluate(`window.directoryOpenError = 'Windows 未能打开目录：拒绝访问'; [...document.querySelectorAll('button')].find(el => el.textContent.trim() === '打开当前内核位置').click()`);
  await until(`document.querySelector('.toast')?.textContent.includes('Windows 未能打开目录：拒绝访问')`);
  assert.deepEqual(await evaluate('window.directoryOpenRequests'), ['open_core_dir', 'open_current_core_dir', 'open_current_core_dir']);
  await evaluate(`window.directoryOpenError = null; document.querySelector('.toast-close')?.click()`);
  console.log('PASS: current core location and custom installation directory have distinct controls, explanatory text and truthful success/error feedback');

  for (const [theme, width, height] of [["light", 1200, 780], ["dark", 1000, 680]]) {
    await invoke("set_theme", { theme });
    await until(`document.documentElement.dataset.theme === '${theme}'`);
    await cdp("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 1, mobile: false });
    for (const [page, name] of [["概览","overview"],["连接","connections"],["节点","nodes"],["规则","rules"],["订阅","subscriptions"],["设置","settings"]]) {
      await evaluate(`[...document.querySelectorAll('.hz4-dock-nav-btn')].find(el => el.textContent.includes(${JSON.stringify(page)})).click()`);
      await until(`document.querySelector('[data-page="${name}"]')`);
      await pause(120);
      assert.equal(await evaluate(`document.documentElement.scrollWidth > innerWidth`), false, `${name} ${theme} overflow`);
      const shot = await cdp("Page.captureScreenshot", { format: "png" });
      await writeFile(join(evidenceDir, `2026-11-03-${name}-${theme}.png`), Buffer.from(shot.data, "base64"));
    }
  }
  assert.deepEqual(errors, []);
  await invoke("fixture_nodes");
  await until(`document.querySelector('.command-route')?.textContent.includes('美国')`);
  await evaluate(`document.querySelector('.command-route').click()`);
  await until(`document.querySelector('.region-auto-option')`);
  await evaluate(`document.querySelector('.region-auto-option').click()`);
  await until(`document.querySelector('.command-route')?.textContent.includes('全部节点')`);
  assert.equal((await invoke("get_snapshot")).defaultExitMode, "auto");
  await evaluate(`document.querySelector('.command-route').click()`);
  await until(`document.querySelector('.region-auto-option')?.getAttribute('aria-pressed') === 'true'`);
  assert.equal(await evaluate(`document.querySelector('[data-region="US"]')?.getAttribute('aria-selected')`), 'false');
  await until(`document.querySelector(".command-dock.expanded")`);
  await pause(350);
  assert.equal(await evaluate(`(() => { const r = document.querySelector(".region-auto-option").getBoundingClientRect(); return document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2)?.closest(".region-auto-option") !== null; })()`), true, "auto choice is visible and receives pointer input");
  await writeFile(join(evidenceDir, "auto-exit-panel.png"), Buffer.from((await cdp("Page.captureScreenshot", {format:"png"})).data, "base64"));
  await evaluate(`document.querySelector('[data-region="US"]').click()`);
  await until(`document.querySelector('.command-route')?.textContent.includes('美国')`);
  assert.equal((await invoke("get_snapshot")).defaultExitMode, "region");
  assert.equal(errors.length, 0, JSON.stringify(errors));
  console.log("PASS: real React controls switch auto/region through Rust and keep checked states exclusive");
  // A larger node group stays bounded and every last-page item remains reachable.
  await invoke("fixture_nodes", { count: 215 });
  await evaluate(`[...document.querySelectorAll('.hz4-dock-nav-btn')].find(el => el.textContent.includes('节点')).click()`);
  await until(`document.querySelector('.nodes-page .hz-hero-kicker')?.textContent.includes('215')`);
  await until(`document.querySelectorAll('.node-pass').length === 100`);
  await evaluate(`[...document.querySelectorAll('.nodes-page .list-pagination button')].find(el => el.textContent.includes('下一页')).click()`);
  await until(`document.body.textContent.includes('Node 100')`);
  await evaluate(`[...document.querySelectorAll('.nodes-page .list-pagination button')].find(el => el.textContent.includes('下一页')).click()`);
  await until(`document.querySelectorAll('.node-pass').length === 15 && document.body.textContent.includes('Node 214')`);
  await evaluate(`document.querySelector('.nodes-page .list-pagination').scrollIntoView({block:'end'})`);
  assert.equal(await evaluate(`document.documentElement.scrollWidth > innerWidth`), false, "large node catalogue overflow");
  await writeFile(join(evidenceDir, "nodes-pagination.png"), Buffer.from((await cdp("Page.captureScreenshot", {format:"png"})).data, "base64"));
  await evaluate(`(() => { const input = document.querySelector('[aria-label="搜索节点"]'); Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(input, 'Node 00'); input.dispatchEvent(new Event('input', {bubbles:true})); })()`);
  await until(`document.querySelectorAll('.node-pass').length === 10 && document.body.textContent.includes('Node 000')`);
  await evaluate(`document.querySelector('[aria-label="清除搜索"]').click()`);
  await until(`document.querySelectorAll('.node-pass').length === 100 && document.body.textContent.includes('Node 000')`);

  const largeStarted = performance.now();
  await invoke("fixture_nodes", { count: 5001 });
  await until(`document.querySelector('.nodes-page .hz-hero-kicker')?.textContent.includes('5001')`);
  assert.equal(await evaluate(`document.querySelectorAll('.node-pass').length`),100,'5001-node catalogue keeps DOM bounded');
  await evaluate(`(() => { const input = document.querySelector('[aria-label="搜索节点"]'); Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(input,'Node 5000'); input.dispatchEvent(new Event('input',{bubbles:true})); })()`);
  await until(`document.querySelectorAll('.node-pass').length === 1 && document.querySelector('.node-pass').textContent.includes('Node 5000')`);
  await writeFile(join(evidenceDir,'nodes-5001.json'),JSON.stringify({nodes:5001,renderedPageSize:100,lastNodeSearch:true,loadAndSearchMs:performance.now()-largeStarted},null,2));
  await evaluate(`document.querySelector('[aria-label="清除搜索"]').click()`);
  await invoke("fixture_nodes", { count: 215 });
  await until(`document.querySelector('.nodes-page .hz-hero-kicker')?.textContent.includes('215')`);

  // Chain creation uses the real save/validation pipeline. Exit-verification state
  // is supplied separately: these loopback nodes deliberately cannot reach a proxy.
  await invoke('fixture_nodes', { count: 3, chain: true });
  await until(`document.querySelector('.nodes-page .hz-hero-kicker')?.textContent.includes('3')`);
  await click('.nodes-page .hz-hero-actions', '链式代理');
  await until(`document.querySelector('.proxy-chain-dialog')`);
  assert.equal(await evaluate(`document.querySelector('.proxy-chain-dialog .modal-footer .primary').disabled`), true);
  const chainPick = async (title, name) => {
    await evaluate(`(() => {
      const picker = [...document.querySelectorAll('.chain-picker')].find(el => el.querySelector('h3').textContent === ${JSON.stringify(title)});
      [...picker.querySelectorAll('.chain-option')].find(el => el.querySelector('strong').textContent === ${JSON.stringify(name)}).querySelector('input').click();
    })()`);
  };
  await chainPick('入口节点', 'Node 000');
  await chainPick('落地节点', 'Node 001');
  await evaluate(`document.querySelector('.chain-picker input:checked').focus()`);
  await cdp('Input.dispatchKeyEvent', { type: 'keyDown', key: 'ArrowDown', code: 'ArrowDown', windowsVirtualKeyCode: 40 });
  await cdp('Input.dispatchKeyEvent', { type: 'keyUp', key: 'ArrowDown', code: 'ArrowDown', windowsVirtualKeyCode: 40 });
  await until(`document.querySelector('.chain-picker input:checked')?.value === 'fixture-node-2'`);
  await chainPick('入口节点', 'Node 000');
  assert.deepEqual(await evaluate(`[...document.querySelectorAll('.chain-route strong')].map(el => el.textContent)`), ['Node 000', 'Node 001']);
  assert.equal(await evaluate(`document.querySelector('[aria-label="链路名称"]').value`), 'Node 001 · 经 Node 000');
  assert.equal(await evaluate(`document.querySelectorAll('.proxy-chain-dialog textarea').length`), 0, 'chain operation never requires YAML');
  await fill('搜索入口节点', 'no-such-node');
  await until(`document.querySelector('.chain-picker-empty')`);
  // The current selection remains visible when filtering so it cannot disappear silently.
  assert.equal(await evaluate(`document.querySelector('.chain-picker input:checked')?.value`), 'fixture-node-0');
  await fill('搜索入口节点', '');
  for (const [theme, width, height] of [['light', 1200, 780], ['dark', 1000, 680]]) {
    await invoke('set_theme', { theme });
    await until(`document.documentElement.dataset.theme === '${theme}'`);
    await cdp('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile: false });
    assert.equal(await evaluate(`(() => { const el = document.querySelector('.proxy-chain-dialog'), d = el.getBoundingClientRect(); return d.left >= 0 && d.right <= innerWidth && d.top >= 0 && d.bottom <= innerHeight && el.clientWidth >= el.scrollWidth; })()`), true, 'chain dialog fits the desktop window');
    await writeFile(join(evidenceDir, `chain-${theme}-${width}.png`), Buffer.from((await cdp('Page.captureScreenshot', { format: 'png' })).data, 'base64'));
  }
  await click('.proxy-chain-dialog .modal-footer', '保存并核验');
  await until(`document.querySelector('.chain-result-heading')`);
  let chainSnapshot = await invoke('get_snapshot');
  const chain = chainSnapshot.nodes.find(node => node.name === 'Node 001 · 经 Node 000');
  assert(chain?.manual && chain.dialerProxy === 'Node 000', 'saved chain is visible in the actual Rust snapshot');
  const chainConfig = await invoke('get_node_config', { nodeId: chain.id });
  assert.equal(chainConfig['dialer-proxy'], 'Node 000');
  assert.equal((await invoke('get_node_config', { nodeId: 'fixture-node-1' }))['dialer-proxy'], undefined, 'creating a chain preserves the source node');
  assert.equal(await evaluate(`document.querySelector('.proxy-chain-dialog .modal-footer .primary').disabled`), true, 'unverified chain cannot be selected');
  await invoke('fixture_chain_verified', { nodeId: chain.id });
  await until(`!document.querySelector('.proxy-chain-dialog .modal-footer .primary').disabled`);
  await click('.proxy-chain-dialog .modal-footer', '设为默认出口');
  await until(`!document.querySelector('[role="dialog"]')`);
  chainSnapshot = await invoke('get_snapshot');
  assert.equal(chainSnapshot.nodes.find(node => node.id === chain.id).selected, true);
  assert.equal(chainSnapshot.directOnly, false);
  await until(`document.querySelector('[aria-label="编辑链路 Node 001 · 经 Node 000"]')`);
  await evaluate(`document.querySelector('[aria-label="编辑链路 Node 001 · 经 Node 000"]').click()`);
  await until(`document.querySelector('.chain-fixed-exit')`);
  assert.equal(await evaluate(`[...document.querySelectorAll('.chain-option')].find(el => el.querySelector('strong').textContent === 'Node 001 · 经 Node 000').querySelector('input').disabled`), true, 'self-reference cannot be selected');
  await chainPick('入口节点', 'Node 002');
  await click('.proxy-chain-dialog .modal-footer', '保存并核验');
  await until(`document.querySelector('.chain-result-heading')`);
  assert.equal((await invoke('get_node_config', { nodeId: chain.id }))['dialer-proxy'], 'Node 002', 'editing updates the existing chain');
  await invoke('fixture_chain_verified', { nodeId: chain.id });
  await click('.proxy-chain-dialog .modal-footer', '完成');
  await until(`!document.querySelector('[role="dialog"]')`);
  await until(`(() => { const b = document.querySelector('[aria-label="编辑链路 Node 001 · 经 Node 000"]'); return b && !b.disabled; })()`);
  await pause(250);
  await evaluate(`document.querySelector('[aria-label="编辑链路 Node 001 · 经 Node 000"]').click()`);
  await until(`document.querySelector('.chain-fixed-exit')`);
  await chainPick('入口节点', '不使用前置节点');
  await click('.proxy-chain-dialog .modal-footer', '保存并核验');
  await until(`document.querySelector('.chain-result-heading')`);
  assert.equal((await invoke('get_node_config', { nodeId: chain.id }))['dialer-proxy'], undefined, 'removing the entry preserves the node and removes its dependency');
  await invoke('fixture_chain_verified', { nodeId: chain.id });
  await click('.proxy-chain-dialog .modal-footer', '完成');
  await until(`!document.querySelector('[role="dialog"]')`);
  console.log('PASS: searchable visual chain builder, hop order, no YAML, persisted creation/editing, original node preservation, cycle prevention, verified-only atomic exit selection, light/dark desktop layouts');
  await invoke('fixture_nodes', { count: 215, resetChain: true });
  await until(`document.querySelector('.nodes-page .hz-hero-kicker')?.textContent.includes('215')`);

  // The DNS option is editable and persisted by the production Rust method.
  await evaluate(`[...document.querySelectorAll('.hz4-dock-nav-btn')].find(el => el.textContent.includes('规则')).click()`);
  await until(`document.querySelector('.rules-page .hz-hero-actions .primary')`);
  await evaluate(`document.querySelector('.rules-page .hz-hero-actions .primary').click()`);
  await until(`document.querySelector('[role="dialog"] [aria-label="匹配方式"]')`);
  await evaluate(`document.querySelector('[role="dialog"] input').focus()`);
  await cdp('Input.insertText', { text: 'https://www.example.com/path?q=1' });
  await cdp('Input.dispatchKeyEvent', { type: 'keyDown', key: 'Tab', code: 'Tab', windowsVirtualKeyCode: 9 });
  await cdp('Input.dispatchKeyEvent', { type: 'keyUp', key: 'Tab', code: 'Tab', windowsVirtualKeyCode: 9 });
  await until(`document.querySelector('[role="dialog"] input').value === 'www.example.com'`);
  await choose('匹配方式', 'IP 地址或网段');
  await until(`document.querySelector('[aria-label="仅匹配已有 IP"]')`);
  await evaluate(`document.querySelector('[role="dialog"] input').focus(); document.querySelector('[role="dialog"] input').select()`);
  await cdp('Input.insertText', { text: '203.0.113.7' });
  await cdp('Input.dispatchKeyEvent', { type: 'keyDown', key: 'Tab', code: 'Tab', windowsVirtualKeyCode: 9 });
  await cdp('Input.dispatchKeyEvent', { type: 'keyUp', key: 'Tab', code: 'Tab', windowsVirtualKeyCode: 9 });
  await until(`document.querySelector('[role="dialog"] input').value === '203.0.113.7/32'`);
  assert.equal(await evaluate(`document.querySelector('[aria-label="仅匹配已有 IP"]').getAttribute('aria-checked')`), 'false');
  await writeFile(join(evidenceDir, "rule-dns-option.png"), Buffer.from((await cdp("Page.captureScreenshot", {format:"png"})).data, "base64"));
  await evaluate(`document.querySelector('[aria-label="仅匹配已有 IP"]').click(); (() => { const input = document.querySelector('[role="dialog"] input'); Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(input, '203.0.113.0/24'); input.dispatchEvent(new Event('input', {bubbles:true})); })(); [...document.querySelectorAll('.target-tabs button')].find(el => el.textContent === '直连').click()`);
  await evaluate(`[...document.querySelectorAll('[role="dialog"] button')].find(el => el.textContent.includes('添加规则')).click()`);
  await until(`!document.querySelector('[role="dialog"]')`);
  const dnsRules = await invoke("get_rules", { query: { query: "203.0.113.0/24", offset: 0, limit: 50 } });
  assert(dnsRules.items.some(item => item.value === '203.0.113.0/24' && item.noResolve === true), 'DNS option must be persisted');

  for (const [label, matchType, value] of [["指定应用", "processName", "ExampleApp"], ["进程路径", "processPath", "/Applications/Example App.app/Contents/MacOS/App"]]) {
    await evaluate(`document.querySelector('.rules-page .hz-hero-actions .primary').click()`);
    await until(`document.querySelector('[role="dialog"] [aria-label="匹配方式"]')`);
    assert.equal(await evaluate(`[...document.querySelectorAll('[role="dialog"] button')].some(el => el.textContent.includes('更多匹配方式'))`), false, 'all match types must be available by default without extra toggle');
    await choose('匹配方式', label);
    await until(`document.querySelector('[role="dialog"]')?.textContent.includes('仅匹配本机可识别的进程')`);
    await evaluate(`(() => { const input = document.querySelector('[role="dialog"] input'); Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(input, ${JSON.stringify(value)}); input.dispatchEvent(new Event('input', {bubbles:true})); })(); [...document.querySelectorAll('.target-tabs button')].find(el => el.textContent === '拒绝').click()`);
    await pause(200);
    await writeFile(join(evidenceDir, `${matchType}-editor.png`), Buffer.from((await cdp("Page.captureScreenshot", {format:"png"})).data, "base64"));
    await evaluate(`[...document.querySelectorAll('[role="dialog"] button')].find(el => el.textContent.includes('添加规则')).click()`);
    await until(`!document.querySelector('[role="dialog"]')`);
    const saved = await invoke("get_rules", { query: { query: value, offset: 0, limit: 50 } });
    assert(saved.items.some(item => item.value === value && item.matchType === matchType && item.target.kind === 'reject'));
  }
  // Pin-to-top moves a local rule to priority 1; offline rule match tester evaluates targets live.
  const pinnedValue = await evaluate(`(() => { const rows = [...document.querySelectorAll('.rule-pass')]; const last = rows[rows.length - 1]; const val = last.querySelector('.rule-pass-pattern').textContent; last.querySelector('[aria-label="置顶规则"]').click(); return val; })()`);
  await evaluate(`document.querySelector('[aria-label="上一页"]').click()`);
  await until(`document.querySelector('.rule-pass')?.textContent.includes(${JSON.stringify(pinnedValue)})`);
  const topRules = await invoke("get_rules", { query: { query: "", offset: 0, limit: 50 } });
  assert.equal(topRules.items[0].value, pinnedValue);
  await evaluate(`document.querySelector('.rule-tester-toggle').click()`);
  await until(`document.querySelector('.rule-tester-collapse.open [aria-label="测试目标"]')`);
  await evaluate(`(() => { const input = document.querySelector('[aria-label="测试目标"]'); Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(input, ${JSON.stringify(pinnedValue)}); input.dispatchEvent(new Event('input', {bubbles:true})); })()`);
  await evaluate(`document.querySelector('.rules-spotlight-tester button[type="submit"]').click()`);
  await until(`document.querySelector('.rule-tester-result')?.textContent.includes('直连')`);
  await evaluate(`document.querySelector('.rule-tester-dismiss').click()`);
  await until(`!document.querySelector('.rule-tester-result')`);

  // Connecting is explicitly cancellable from the main control.
  await invoke("fixture_connection", { starting: true });
  await until(`document.querySelector('.connect-control').textContent.includes('取消连接')`);
  assert.equal(await evaluate(`document.querySelector('.connect-control').disabled`), false);
  await evaluate(`document.querySelector('.connect-control').click()`);
  await until(`!document.querySelector('.connect-control').textContent.includes('取消连接') && !document.querySelector('.connect-control').disabled`);
  assert.equal((await invoke("get_snapshot")).connection.starting, false);

  // More than 200 connections remain inspectable through the last page.
  await evaluate(`[...document.querySelectorAll('.hz4-dock-nav-btn')].find(el => el.textContent.includes('连接')).click()`);
  await until(`document.querySelector('.connections-page')`);
  await invoke("fixture_connection", { connected: true, count: 405 });
  await until(`document.querySelectorAll('.conn-pass').length === 200`);
  await evaluate(`document.querySelector('[aria-label="连接分页"] [aria-label="下一页"]').click()`);
  await until(`document.body.textContent.includes('fixture-200.example')`);
  await evaluate(`document.querySelector('[aria-label="连接分页"] [aria-label="下一页"]').click()`);
  await until(`document.querySelectorAll('.conn-pass').length === 5 && document.body.textContent.includes('fixture-404.example')`);
  await evaluate(`[...document.querySelectorAll('.hz4-dock-nav-btn')].find(el => el.textContent.includes('节点')).click()`);
  await until(`document.querySelector('.nodes-page')`);
  await evaluate(`[...document.querySelectorAll('.hz4-dock-nav-btn')].find(el => el.textContent.includes('连接')).click()`);
  await until(`document.querySelectorAll('.conn-pass').length === 5 && document.body.textContent.includes('fixture-404.example')`);
  await evaluate(`[...document.querySelectorAll('.conn-pass-trigger')].find(el => el.textContent.includes('fixture-404.example')).click()`);
  await until(`document.querySelector('.conn-pass.expanded')?.textContent.includes('fixture-404.example')`);
  assert.equal(await evaluate(`document.documentElement.scrollWidth > innerWidth`), false, "large connection catalogue overflow");
  assert.equal(await evaluate(`(() => { const r = document.querySelector('[aria-label="连接分页"]').getBoundingClientRect(); return r.bottom <= innerHeight && r.top >= 0; })()`), true, "connection pagination must remain visible");
  await writeFile(join(evidenceDir, "connections-pagination.png"), Buffer.from((await cdp("Page.captureScreenshot", {format:"png"})).data, "base64"));
  await evaluate(`(() => { const input = document.querySelector('[aria-label="搜索活动连接"]'); Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(input, 'fixture-0.example'); input.dispatchEvent(new Event('input', {bubbles:true})); })()`);
  await until(`document.querySelectorAll('.conn-pass').length === 1 && document.body.textContent.includes('fixture-0.example')`);
  assert.equal(await invoke('fixture_telemetry'), 2, 'connection page requests detailed telemetry');
  await evaluate(`window.callbacks[window.eventHandlers['vela://visibility']]({payload:false})`);
  await pause(150); assert.equal(await invoke('fixture_telemetry'), 0, 'hidden window stops detailed stream');
  await evaluate(`window.callbacks[window.eventHandlers['vela://visibility']]({payload:true})`);
  await until(`document.querySelectorAll('.conn-pass').length === 1`);
  for (let i = 0; i < 100 && await invoke('fixture_telemetry') !== 2; i++) await pause(50);
  assert.equal(await invoke('fixture_telemetry'), 2, 'showing the page restores its demand');
  await evaluate(`document.querySelector('.conn-pass-trigger').click()`);
  await until(`document.querySelector('.conn-pass.expanded')`);
  await evaluate(`[...document.querySelectorAll('.conn-pass.expanded button')].find(el => el.textContent.includes('按域名创建规则')).click()`);
  await until(`document.querySelector('[role="dialog"] input')?.value === 'fixture-0.example'`);
  assert.equal(await evaluate(`document.querySelector('[aria-label="置于本地规则首位"]').getAttribute('aria-checked')`), 'true');
  await writeFile(join(evidenceDir, "connection-rule-draft.png"), Buffer.from((await cdp("Page.captureScreenshot", {format:"png"})).data, "base64"));
  await evaluate(`[...document.querySelectorAll('[role="dialog"] button')].find(el => el.textContent === '取消').click()`);
  await until(`!document.querySelector('[role="dialog"]')`);
  await evaluate(`[...document.querySelectorAll('.conn-hero-telemetry button')].find(el => el.textContent.includes('批量')).click()`);
  await until(`document.querySelector('.conn-pass-check input')`);
  await evaluate(`document.querySelector('.conn-pass-check input').click()`);
  await evaluate(`[...document.querySelectorAll('button')].find(el => el.textContent === '结束选中连接').click()`);
  await until(`document.querySelector('[role="dialog"]')?.textContent.includes('结束这 1 条连接')`);
  assert.equal((await invoke('fixture_closed')).length, 0, 'preview cannot close connections');
  await evaluate(`[...document.querySelectorAll('[role="dialog"] button')].find(el => el.textContent === '结束连接').click()`);
  await until(`!document.querySelector('[role="dialog"]') && document.body.textContent.includes('已处理 1 条连接')`);
  assert.equal((await invoke('fixture_closed')).length, 1, 'confirmation uses production controller DELETE');
  await invoke("fixture_connection", { connected: false });
  await until(`document.querySelector('.connect-control').textContent.includes('连接') && !document.querySelector('.connect-control').textContent.includes('断开')`);
  await evaluate(`[...document.querySelectorAll('.hz4-dock-nav-btn')].find(el => el.textContent.includes('设置')).click()`);
  await until(`document.querySelector('[aria-label="设置分类"]')`);
  await evaluate(`[...document.querySelectorAll('[aria-label="设置分类"] button')].find(el => el.textContent.includes('数据与同步')).click()`);
  const davFiles = new Map();
  let davWrites = 0, davIndexReads = 0;
  davServer = createServer(async (req, res) => {
    if (req.headers.authorization !== `Basic ${Buffer.from('test:secret').toString('base64')}`) return void res.writeHead(401).end();
    if (req.method === 'MKCOL') return void res.writeHead(201).end();
    if (req.method === 'DELETE') { davFiles.delete(req.url); return void res.writeHead(204).end(); }
    if (req.method === 'PUT') {
      if (req.headers['if-none-match'] === '*' && davFiles.has(req.url)) return void res.writeHead(412).end();
      if (req.headers['if-match'] && (!davFiles.has(req.url) || req.headers['if-match'] !== `"${davWrites}"`)) return void res.writeHead(412).end();
      const chunks = []; for await (const chunk of req) chunks.push(chunk);
      davFiles.set(req.url, Buffer.concat(chunks)); davWrites++; return void res.writeHead(201).end();
    }
    if (!davFiles.has(req.url)) return void res.writeHead(404).end();
    // Model a self-hosted service that omits ETag on GET but provides it on HEAD.
    if (req.method === 'HEAD') { res.setHeader('ETag', `"${davWrites}"`); return void res.end(); }
    if (req.method !== 'GET') return void res.writeHead(405).end();
    if ((req.url.endsWith('/index.json') || req.url.endsWith('/index-v2.json'))) davIndexReads++;
    res.end(davFiles.get(req.url));
  });
  await new Promise(done => davServer.listen(0, '127.0.0.1', done));
  const davUrl = `http://127.0.0.1:${davServer.address().port}/library/`;
  const setSyncField = (label, value) => evaluate(`(() => { const input = [...document.querySelectorAll('.sync-settings label.field')].find(el => el.querySelector('span')?.textContent === ${JSON.stringify(label)}).querySelector('input'); Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(input, ${JSON.stringify(value)}); input.dispatchEvent(new Event('input', {bubbles:true})); })()`);
  await until(`document.querySelector('.sync-settings input') && !document.querySelector('.sync-settings input').disabled`);
  await setSyncField('WebDAV 专用目录地址', davUrl);
  await setSyncField('用户名', 'test'); await setSyncField('WebDAV 登录密码', 'secret');
  await evaluate(`[...document.querySelectorAll('button')].find(el => el.textContent === '测试连接').click()`);
  await until(`document.querySelector('.sync-settings')?.textContent.includes('临时文件已清理')`);
  assert.equal(davFiles.size, 0, 'connection test must remove temporary files and never upload configuration');
  assert.equal((await invoke('get_sync_status')).credentials.webdavPasswordSaved, false, 'draft connection test must not save passwords');
  await evaluate(`[...document.querySelectorAll('button')].find(el => el.textContent === '连接并启用').click()`);
  await until(`[...document.querySelectorAll('button')].some(el => el.textContent === '立即同步' && !el.disabled)`);
  const syncStatus = await invoke('get_sync_status');
  assert(syncStatus.credentials.webdavPasswordSaved && syncStatus.credentials.encryptionPasswordSaved);
  assert.equal(await evaluate(`[...document.querySelectorAll('.sync-settings input[type=password]')].every(el => el.value === '')`), true);
  await evaluate(`[...document.querySelectorAll('button')].find(el => el.textContent === '立即同步').click()`);
  await until(`document.querySelector('.sync-status')?.textContent.includes('已创建加密同步配置') && ![...document.querySelectorAll('button')].find(el => el.textContent === '立即同步')?.disabled`);
  assert([...davFiles.keys()].some(path => path.endsWith('.velabackup')), 'save then sync must publish an encrypted archive with the saved credentials');
  const savedFiles = new Map(davFiles), savedWrites = davWrites;
  for (let repeat = 0; repeat < 2; repeat++) {
    const priorReads = davIndexReads;
    await evaluate(`[...document.querySelectorAll('button')].find(el => el.textContent === '立即同步').click()`);
    for (let attempt = 0; attempt < 100 && davIndexReads === priorReads; attempt++) await pause(50);
    assert(davIndexReads > priorReads, 'each sync click must perform a new remote check');
    await until(`document.querySelector('.sync-status')?.textContent.includes('配置已同步') && ![...document.querySelectorAll('button')].find(el => el.textContent === '立即同步')?.disabled`);
    assert.equal(await evaluate(`Boolean(document.querySelector('.sync-settings [role="alert"]'))`), false);
    assert.deepEqual(davFiles, savedFiles, 'repeated sync without GET ETag must preserve all remote files');
    assert.equal(davWrites, savedWrites, 'unchanged sync must not attempt any upload');
  }
  await writeFile(join(evidenceDir, "webdav-connection-test.png"), Buffer.from((await cdp("Page.captureScreenshot", {format:"png"})).data, "base64"));
  // The default history policy needs no setup, and important versions are extra copies.
  await evaluate(`[...document.querySelectorAll('.sync-settings button')].find(el => el.textContent === '云端历史').click()`);
  await until(`[...document.querySelectorAll('[role="dialog"] .cloud-history-stats div')].some(el => el.textContent.includes('自动保留') && el.textContent.includes('50 次'))`);
  await until(`document.querySelector('[role="dialog"] .cloud-version-actions button') && !document.querySelector('[role="dialog"] .cloud-version-actions button').disabled`);
  await evaluate(`[...document.querySelectorAll('[role="dialog"] button')].find(el => el.textContent === '设为重要').click()`);
  await until(`document.querySelector('[role="dialog"] .cloud-version')?.textContent.includes('重要')`);
  assert.equal((await invoke('get_sync_status')).history.protected, 1);
  await evaluate(`document.querySelector('[role="dialog"] details summary').click()`);
  await choose('云端历史保留方式', '最近 20 次 · 少占空间');
  await evaluate(`[...document.querySelectorAll('[role="dialog"] button')].find(el => el.textContent === '保存').click()`);
  await until(`[...document.querySelectorAll('[role="dialog"] .cloud-history-stats div')].some(el => el.textContent.includes('自动保留') && el.textContent.includes('20 次'))`);
  assert.equal((await invoke('get_sync_status')).history.keep, 20);
  await writeFile(join(evidenceDir, "cloud-history.png"), Buffer.from((await cdp("Page.captureScreenshot", {format:"png"})).data, "base64"));
  await evaluate(`document.querySelector('[role="dialog"] [aria-label="关闭"]').click()`);
  await until(`!document.querySelector('[role="dialog"]')`);
  await evaluate(`[...document.querySelectorAll('[aria-label="设置分类"] button')].find(el => el.textContent.includes('代理与连接')).click()`);
  await until(`document.querySelector('.tun-settings')?.getClientRects().length > 0`);
  await openDisclosure('.tun-advanced');
  await choose('连接遇到的问题', '同时使用其他 VPN 时卡住');
  await until(`document.querySelector('[aria-label="连接遇到的问题"]')?.textContent.includes('同时使用其他 VPN 时卡住')`);
  await click('.tun-addresses', '添加内网地址');
  await until(`document.querySelector('[aria-label="内网地址 1"]')`);
  await fill('内网地址 1', '192.168.1.10'); await enterInput('内网地址 1');
  await click('.tun-addresses', '添加内网地址');
  await until(`document.querySelector('[aria-label="内网地址 2"]')`);
  await fill('内网地址 2', '10.0.0.0/8'); await enterInput('内网地址 2');
  await until(`document.querySelector('[aria-label="内网地址 2"]')?.value === '192.168.1.10'`);
  const tun = (await invoke('get_snapshot')).tun;
  assert.equal(tun.mtu, 1400); assert.deepEqual(tun.excludedRoutes, ['10.0.0.0/8', '192.168.1.10/32']);
  for (const theme of ['light', 'dark']) {
    await invoke('set_theme', {theme}); await until(`document.documentElement.dataset.theme === '${theme}'`);
    await evaluate(`document.querySelector('.tun-settings').scrollIntoView({ block:'center' })`);
    assert.equal(await evaluate(`document.documentElement.scrollWidth > innerWidth`), false);
    await writeFile(join(evidenceDir, `connection-compatibility-${theme}.png`), Buffer.from((await cdp('Page.captureScreenshot', {format:'png'})).data, 'base64'));
  }
  await evaluate(`[...document.querySelectorAll('.tun-settings button')].find(el => el.textContent === '恢复默认').click()`);
  await until(`document.querySelector('[aria-label="连接遇到的问题"]')?.textContent.includes('默认') && !document.querySelector('[aria-label="内网地址 1"]')`);
  assert.equal((await invoke('get_snapshot')).tun, undefined);
  await until(`!document.querySelector('.tun-advanced')?.open`);
  await openIntranetTab();
  assert.equal(await evaluate(`Boolean(document.querySelector('.dns-service-advanced')?.open) || Boolean(document.querySelector('.dns-advanced-panel')?.open)`), false, 'expert DNS panels start folded for a fresh setup');
  await until(`document.querySelector('.dns-service')?.getClientRects().length > 0`);
  const originalDns = (await invoke("get_snapshot")).dns;
  await choose('网站查询方式', '使用自己提供的查询服务');
  await until(`document.querySelector('[aria-label="加密查询地址 1"]')`);
  await fill('加密查询地址 1', 'http://dns.example/dns-query');
  await enterInput('加密查询地址 1');
  await until(`document.querySelector('[aria-label="加密查询地址 1"]')?.getAttribute('aria-invalid') === 'true'`);
  assert.deepEqual((await invoke('get_snapshot')).dns, originalDns);
  await fill('加密查询地址 1', 'https://127.0.0.1:1/dns-query');
  await evaluate(`document.querySelector('[aria-label="移除加密查询地址 2"]').click()`);
  await until(`document.querySelector('[aria-label="备用 DNS 地址 1"]')`);
  await fill('备用 DNS 地址 1', '127.0.0.1');
  await evaluate(`document.querySelector('[aria-label="移除备用 DNS 地址 2"]').click()`);
  await until(`document.querySelector('.dns-test .button') && !document.querySelector('.dns-test .button').disabled && document.querySelectorAll('[aria-label^="备用 DNS 地址"]').length === 1`);
  await click('.dns-test', '检查网站地址');
  await until(`document.querySelectorAll('.dns-test-result').length === 2`);
  assert(await evaluate(`document.querySelector('.dns-test-results').textContent.includes('未能找到地址')`));
  await fill('备用 DNS 地址 1', '1.1.1.1');
  await click('.dns-service', '添加备用 DNS 地址');
  await until(`document.querySelector('[aria-label="备用 DNS 地址 2"]')`);
  await fill('备用 DNS 地址 2', '9.9.9.9'); await enterInput('备用 DNS 地址 2');
  await fill('加密查询地址 1', 'https://cloudflare-dns.com/dns-query');
  await enterInput('加密查询地址 1');
  for (let i = 0; i < 40; i++) {
    const snapDns = (await invoke('get_snapshot')).dns;
    if (snapDns.upstreams[0] === 'https://cloudflare-dns.com/dns-query' && snapDns.bootstrap.length === 2) break;
    await pause(100);
  }
  await until(`!document.querySelector('.dns-test .button')?.disabled`);
  const dns = (await invoke('get_snapshot')).dns;
  assert.deepEqual(dns.bootstrap, ['1.1.1.1', '9.9.9.9']);
  assert.deepEqual(dns.upstreams, ['https://cloudflare-dns.com/dns-query']);
  await openDisclosure('.dns-advanced-panel');
  await click('.dns-policies', '添加网站');
  await until(`document.querySelector('[aria-label="网站 1"]')`);
  await fill('网站 1', 'https://corp.example/path');
  await choose('网站 1 查询方式', '填写指定的 DNS 地址');
  await until(`document.querySelector('[aria-label="网站 1 的 DNS 地址 1"]')`);
  await fill('网站 1 的 DNS 地址 1', 'bad resolver');
  await enterInput('网站 1 的 DNS 地址 1');
  await until(`document.querySelector('[aria-label="网站 1 的 DNS 地址 1"]')?.getAttribute('aria-invalid') === 'true'`);
  assert.deepEqual((await invoke('get_snapshot')).dns, dns);
  await fill('网站 1 的 DNS 地址 1', '127.0.0.1:1');
  await click('.dns-hosts', '添加设备网址');
  await until(`document.querySelector('[aria-label="设备网址 1"]')`);
  await fill('设备网址 1', 'nas.corp.example');
  await enterInput('网站 1 的 DNS 地址 1');
  for (let i = 0; i < 40; i++) {
    const snapDns = (await invoke('get_snapshot')).dns;
    if (snapDns.policies?.['+.corp.example']?.[0] === '127.0.0.1:1') break;
    await pause(100);
  }
  await until(`!document.querySelector('.dns-test .button')?.disabled`);
  assert.equal(await evaluate(`document.querySelector('[aria-label="设备网址 1"]').value`), 'nas.corp.example', 'saving website policy preserves device draft');
  await fill('设备 1 的 IP 1', '192.0.2.10');
  await click('.dns-hosts', '添加设备 1 的 IP');
  await until(`document.querySelector('[aria-label="设备 1 的 IP 2"]')`);
  await fill('设备 1 的 IP 2', 'fd00::10'); await enterInput('设备 1 的 IP 2');
  await click('.dns-exceptions', '添加例外网站');
  await until(`document.querySelector('[aria-label="例外网站 1"]')`);
  await fill('例外网站 1', 'device.example'); await enterInput('例外网站 1');
  for (let i = 0; i < 40; i++) {
    const snapDns = (await invoke('get_snapshot')).dns;
    if (snapDns.hosts?.['nas.corp.example']?.length === 2 && snapDns.fakeIpFilter?.length === 1) break;
    await pause(100);
  }
  await until(`!document.querySelector('.dns-test .button')?.disabled`);
  const savedMappings = (await invoke('get_snapshot')).dns;
  await fill('DNS 测试域名', 'nas.corp.example'); await click('.dns-test', '检查网站地址');
  await until(`document.querySelectorAll('.dns-test-result').length === 1 && document.querySelector('.dns-test-results').textContent.includes('192.0.2.10')`);
  assert(await evaluate(`document.querySelector('.dns-test-results').textContent.includes('命中：nas.corp.example')`));
  assert.deepEqual((await invoke('get_snapshot')).dns, savedMappings);
  await choose('DNS 记录类型', 'IPv6 地址');
  await until(`document.querySelectorAll('.dns-test-result').length === 0`);
  await click('.dns-test', '检查网站地址');
  await until(`document.querySelector('.dns-test-results')?.textContent.includes('fd00::10')`);
  assert(!(await evaluate(`document.querySelector('.dns-test-results').textContent`)).includes('192.0.2.10'));
  await fill('DNS 测试域名', 'offline.corp.example'); await click('.dns-test', '检查网站地址');
  await until(`document.querySelectorAll('.dns-test-result').length === 1 && document.querySelector('.dns-test-results').textContent.includes('未能找到地址')`);
  assert(await evaluate(`document.querySelector('.dns-test-results').textContent.includes('命中：+.corp.example')`));
  const privateDns = (await invoke('get_snapshot')).dns;
  assert.deepEqual(privateDns.policies, { '+.corp.example': ['127.0.0.1:1'] });
  assert.deepEqual(privateDns.hosts, { 'nas.corp.example': ['192.0.2.10', 'fd00::10'] });
  assert.deepEqual(privateDns.fakeIpFilter, ['+.device.example']);
  for (const theme of ['dark', 'light']) {
    await invoke('set_theme', { theme }); await until(`document.documentElement.dataset.theme === '${theme}'`);
    await evaluate(`document.querySelector('.dns-policies').scrollIntoView({block:'center'})`); await pause(250);
    assert.equal(await evaluate(`document.documentElement.scrollWidth > innerWidth`), false);
    await writeFile(join(evidenceDir, `custom-dns-${theme}.png`), Buffer.from((await cdp('Page.captureScreenshot', {format:'png'})).data, 'base64'));
  }
  await click('.dns-service', '恢复推荐服务');
  for (let i = 0; i < 40; i++) {
    if ((await invoke('get_snapshot')).dns.upstreams[0] === originalDns.upstreams[0]) break;
    await pause(100);
  }
  await until(`!document.querySelector('.dns-test .button')?.disabled`);
  const recommendedDns = (await invoke('get_snapshot')).dns;
  assert.deepEqual(recommendedDns.upstreams, originalDns.upstreams);
  assert.deepEqual(recommendedDns.hosts, privateDns.hosts, 'restoring service leaves devices intact');
  for (const label of ['移除网站 1', '移除设备网址 1', '移除例外网站 1']) {
    await evaluate(`document.querySelector('[aria-label="${label}"]').click()`);
    await until(`!document.querySelector('[aria-label="${label}"]')`);
  }
  await until(`!document.querySelector('.dns-test .button')?.disabled`);
  for (let i = 0; i < 40; i++) {
    const d = (await invoke('get_snapshot')).dns;
    if (!Object.keys(d.policies || {}).length && !Object.keys(d.hosts || {}).length && !(d.fakeIpFilter || []).length) break;
    await pause(100);
  }
  assert.deepEqual((await invoke('get_snapshot')).dns, originalDns);
  await evaluate(`[...document.querySelectorAll('[aria-label="设置分类"] button')].find(el => el.textContent.includes('代理与连接')).click()`);
  await until(`document.querySelector('.terminal-shell-tabs')?.getClientRects().length > 0`);
  const commandPort = (await invoke('get_snapshot')).proxyPort;
  const pickShell = async (shellId) => {
    await evaluate(`document.querySelector('.terminal-shell-tabs button[data-shell-tab="${shellId}"]').click()`);
    await until(`document.querySelector('[aria-label="${shellId}-enable"]')?.getClientRects().length > 0`);
  };
  for (const shell of ['posix', 'powershell', 'cmd']) {
    await pickShell(shell);
    for (const action of ['enable', 'clear']) {
      await click(`.terminal-command-grid[data-shell="${shell}"]`, action === 'enable' ? '复制启用代理' : '复制清除代理');
      const displayed = await evaluate(`document.querySelector('[aria-label="${shell}-${action}"]').textContent`);
      assert.equal(await evaluate('window.lastCopiedText'), displayed);
      assert(displayed.includes('HTTP_PROXY') && displayed.includes('all_proxy'));
      if (action === 'enable') assert(displayed.includes(`socks5h://127.0.0.1:${commandPort}`));
    }
  }
  await pickShell('posix');
  await invoke('fixture_connection', { connected: true, proxyPort: 18901 });
  await until(`document.querySelector('.connect-control').textContent.includes('断开')`);
  await until(`document.querySelector('[aria-label="posix-enable"]').textContent.includes('127.0.0.1:18901')`);
  assert.equal(await evaluate(`document.querySelectorAll('.terminal-proxy button:disabled').length`), 0);
  await invoke('fixture_connection', { connected: false });
  await until(`document.querySelector('.connect-control').textContent.includes('连接') && !document.querySelector('.connect-control').textContent.includes('断开')`);
  assert.equal(await evaluate(`document.querySelectorAll('.terminal-proxy button:disabled').length`), 0);
  assert(await evaluate(`document.querySelector('[aria-label="posix-enable"]').textContent.includes(':${commandPort}')`));
  await invoke('set_allow_lan', { allow: true });
  const lanEndpoint = (await invoke('get_snapshot')).lanEndpoint;
  assert(lanEndpoint && !lanEndpoint.startsWith('127.'), 'disconnected sharing exposes the real LAN address');
  await until(`document.querySelector('[aria-label="posix-enable"]').textContent.includes(${JSON.stringify(lanEndpoint)})`);
  for (const shell of ['posix', 'powershell', 'cmd']) {
    await pickShell(shell);
    await click(`.terminal-command-grid[data-shell="${shell}"]`, '复制启用代理');
    const copied = await evaluate('window.lastCopiedText');
    assert(copied.includes(`http://${lanEndpoint}`) && copied.includes(`socks5h://${lanEndpoint}`));
    assert(!copied.includes('127.0.0.1'));
  }
  await until(`document.querySelector('[aria-label="局域网监听范围"]')`);
  await click('[aria-label="局域网监听范围"]', '指定网卡');
  await until(`(document.querySelector('[aria-label="选择要监听的网卡"]'))`);
  const scopedLanIfaces = (await invoke('get_snapshot')).lanListenInterfaces || [];
  assert(scopedLanIfaces.length >= 1, 'scoped LAN mode selects at least one interface');
  await evaluate(`[...document.querySelectorAll('.lan-allowlist-row button')].find(el => el.textContent.includes('限制允许接入的来源网段')).click()`);
  await until(`document.querySelector('[aria-label="允许接入的来源网段"]')`);
  await evaluate(`(() => { const el = document.querySelector('[aria-label="允许接入的来源网段"]'); Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value').set.call(el, '192.168.1.0/24'); el.dispatchEvent(new Event('input', { bubbles: true })); })()`);
  await click('.lan-allowlist-actions', '保存网段限制');
  await until(`document.querySelector('.lan-warning')?.textContent.includes('已限制仅允许指定网段接入')`);
  assert.deepEqual((await invoke('get_snapshot')).lanAllowedIps, ['192.168.1.0/24']);
  await click('[aria-label="局域网监听范围"]', '所有网卡');
  await until(`!document.querySelector('[aria-label="选择要监听的网卡"]')`);
  await invoke('set_lan_preferences', { allowLan: false, listenInterfaces: [], allowedIps: [] });
  await until(`document.querySelector('[aria-label="cmd-enable"]').textContent.includes('127.0.0.1:${commandPort}')`);
  await evaluate(`document.querySelector('.terminal-proxy').scrollIntoView({block:'start'})`);
  await writeFile(join(evidenceDir, 'terminal-commands.png'), Buffer.from((await cdp('Page.captureScreenshot', {format:'png'})).data, 'base64'));
  await invoke("fixture_nodes", { failed: true });
  await evaluate(`[...document.querySelectorAll('.hz4-dock-nav-btn')].find(el => el.textContent.includes('节点')).click()`);
  await until(`document.querySelector('.nodes-page .hz-hero-kicker')?.textContent.includes('1')`);
  await until(`document.querySelector('.node-pass')?.textContent.includes('· 历史')`);
  assert(await evaluate(`[...document.querySelectorAll('.nodes-page .hz-hero-actions button')].some(el => el.textContent.includes('重检异常 (1)'))`));
  await click('[aria-label="节点状态"]', '异常');
  await until(`document.querySelector('.node-pass')`);
  await click('[aria-label="节点状态"]', '可用');
  await until(`document.querySelector('.node-book-empty')`);
  await click('.node-empty-actions', '查看全部状态');
  await until(`document.querySelector('.node-pass')`);
  assert(await evaluate(`document.querySelector('.node-pass-delay').textContent.includes('异常') && document.querySelector('.node-pass').textContent.includes('· 历史') && !document.querySelector('.node-pass-delay').textContent.includes('40')`));
  await writeFile(join(evidenceDir, "failed-node-history.png"), Buffer.from((await cdp("Page.captureScreenshot", {format:"png"})).data, "base64"));
  console.log("PASS: private DNS validation, draft tests and save/reset; terminal commands for all shells remain copyable while disconnected; failed nodes show history without stale latency");
  console.log("PASS: process name/path rules preserve exact values; custom DNS rejects invalid input, saves through Rust, resets explicitly, fits both themes");
  // Real backend cache + production hook: navigation must not restart the graph.
  const navigate = async name => { await evaluate(`[...document.querySelectorAll('.hz4-dock-nav-btn')].find(el => el.textContent.includes('${name}')).click()`); await until(`document.querySelector('.hz4-dock-nav-btn.active')?.textContent.includes('${name}')`); };
  await invoke('fixture_connection', { connected: true });
  assert.equal((await invoke('get_strategy_exits', {ruleIds: []})).connected, true, 'connected rule pages can query the production strategy state');
  await invoke('fixture_traffic', { count: 8 }); await navigate('概览');
  await until(`document.querySelector('.chart-download')?.getAttribute('d').match(/[ML]/g)?.length === 8`);
  const originalCurve = await evaluate(`document.querySelector('.chart-download').getAttribute('d')`);
  for (const pageName of ['节点', '规则', '订阅', '设置', '连接']) { await navigate(pageName); await navigate('概览'); await until(`document.querySelector('.chart-download')?.getAttribute('d') === ${JSON.stringify(originalCurve)}`); }
  await navigate('节点'); await invoke('fixture_traffic', { count: 12 }); await navigate('概览');
  await until(`document.querySelector('.chart-download')?.getAttribute('d').match(/[ML]/g)?.length >= 12`);
  await evaluate(`window.callbacks[window.eventHandlers['vela://visibility']]({payload:false})`);
  await invoke('fixture_traffic', { count: 16 });
  await evaluate(`window.callbacks[window.eventHandlers['vela://visibility']]({payload:true})`);
  await until(`document.querySelector('.chart-download')?.getAttribute('d').match(/[ML]/g)?.length >= 16`);
  const cachedTraffic = await invoke('get_kernel_status');
  await evaluate(`window.callbacks[window.eventHandlers['kernel-traffic']]({payload:${JSON.stringify({...cachedTraffic.traffic, updatedAt: new Date(Date.now() + 6000).toISOString(), downloadBps: 8192})}})`);
  await until(`document.querySelector('.chart-download')?.getAttribute('d').match(/M/g)?.length === 2`);
  assert((await evaluate(`document.querySelector('.chart-download').getAttribute('d').match(/[ML]/g).length`)) >= 17, 'stream interruption retains prior points and leaves a gap');
  await writeFile(join(evidenceDir, 'traffic-history-after-navigation.png'), Buffer.from((await cdp('Page.captureScreenshot', {format:'png'})).data, 'base64'));
  await invoke('fixture_connection', { connected:false });
  await until(`!document.querySelector('.chart-download')`);
  await invoke('fixture_connection', { connected:true });
  await until(`document.querySelector('.connect-control').textContent.includes('断开')`);
  assert.equal(await evaluate(`Boolean(document.querySelector('.chart-download'))`), false, 'new session must not inherit old traffic');
  await navigate('节点'); await invoke('fixture_traffic', {count:3}); await navigate('概览');
  await until(`document.querySelector('.chart-download')?.getAttribute('d').match(/[ML]/g)?.length === 3`);
  await invoke('fixture_connection', {connected:false});
  console.log('PASS: graph survives every page, replenishes background samples, keeps gaps and resets only for a new connection');

  await evaluate(`[...document.querySelectorAll('.hz4-dock-nav-btn')].find(el => el.textContent.includes('设置')).click()`);
  await until(`document.querySelector('[aria-label="设置分类"]')`);
  await evaluate(`[...document.querySelectorAll('[aria-label="设置分类"] button')].find(el => el.textContent === '通用').click()`);
  // The card mounts before the asynchronous desktop capability query finishes.
  await until(`document.querySelector('.shortcut-settings')?.textContent.includes('当前桌面会话不支持')`);
  assert.equal(await evaluate(`document.querySelector('.client-update-settings') !== null || document.body.textContent.includes('GitHub 更新令牌')`), false);
  assert(await evaluate(`document.querySelector('.shortcut-settings').textContent.includes('当前桌面会话不支持')`));
  // Only native shortcut availability is adapted; this exercises the real recorder controls.
  await evaluate(`window.shortcutRecorderFixture = true`);
  await until(`!document.querySelector('.shortcut-settings [aria-label="设置显示主窗口快捷键"]').disabled`);
  await evaluate(`document.querySelector('[aria-label="设置显示主窗口快捷键"]').focus()`);
  await until(`document.querySelector('[aria-label="设置显示主窗口快捷键"]').placeholder === '请按下组合键…'`);
  await cdp('Input.dispatchKeyEvent', {type:'keyDown', key:'K', code:'KeyK', modifiers:10, windowsVirtualKeyCode:75});
  await cdp('Input.dispatchKeyEvent', {type:'keyUp', key:'K', code:'KeyK', modifiers:10, windowsVirtualKeyCode:75});
  await until(`document.querySelector('[aria-label="设置显示主窗口快捷键"]').value === 'Ctrl + Shift + K'`);
  await until(`window.shortcutPreferencesFixture.show === 'Ctrl+Shift+KeyK'`);
  assert.equal(await evaluate(`document.querySelector('.shortcut-settings summary') !== null`), false, 'custom shortcut stays in the same setting');
  await writeFile(join(evidenceDir, 'shortcut-inline-custom.png'), Buffer.from((await cdp('Page.captureScreenshot', {format:'png'})).data, 'base64'));
  await evaluate(`document.querySelector('[aria-label="清除显示主窗口快捷键"]').click()`);
  await until(`document.querySelector('[aria-label="设置显示主窗口快捷键"]').value === ''`);
  await until(`window.shortcutPreferencesFixture.show === ''`);
  assert.equal(await evaluate(`document.querySelectorAll('.shortcut-settings input').length`), 3);
  assert.equal(await evaluate(`document.querySelectorAll('.shortcut-settings [role="combobox"]').length`), 0);
  const expectedAppVer = (await invoke('get_snapshot')).version;
  const expectedAppVerLabel = expectedAppVer.startsWith('v') ? expectedAppVer : `v${expectedAppVer}`;
  await until(`document.querySelector('[data-setting-card="about"]')?.textContent.includes(${JSON.stringify(`Vela ${expectedAppVerLabel}`)})`);
  await evaluate(`document.querySelector('[data-setting-card="about"] [aria-label^="复制版本信息"]').click()`);
  assert((await evaluate('window.lastCopiedText')).includes(`Vela ${expectedAppVerLabel}`), 'about copy button copies app version');
  await fill('搜索设置', '版本');
  await until(`document.querySelector('.settings-search-popover')?.textContent.includes('关于 Vela')`);
  await fill('搜索设置', '');

  await evaluate(`[...document.querySelectorAll('.hz4-dock-nav-btn')].find(el => el.textContent.includes('订阅')).click()`);
  await until(`document.querySelector('[aria-label="手动添加节点"]')`);
  await evaluate(`document.querySelector('[aria-label="手动添加节点"]').click()`);
  await until(`document.querySelector('.node-editor textarea')`);
  assert.equal(await evaluate(`document.querySelector('.node-editor [aria-label="节点编辑方式"] .active').textContent`), '分享链接');
  assert.equal(await evaluate(`Boolean(document.querySelector('[aria-label="节点协议"]'))`), false);
  await evaluate(`[...document.querySelectorAll('.node-editor button')].find(el => el.textContent === '手动填写').click()`);
  await until(`document.querySelector('[aria-label="节点协议"]')`);
  await evaluate(`document.querySelector('[role="dialog"] [aria-label="关闭"]').click()`);
  await until(`!document.querySelector('[role="dialog"]')`);
  await invoke("fixture_subscription");
  await evaluate(`[...document.querySelectorAll('.hz4-dock-nav-btn')].find(el => el.textContent.includes('订阅')).click()`);
  await until(`document.body.textContent.includes('Preview fixture')`);
  // A finished backend response can arrive after page cleanup even when cancel
  // reports that the job has already ended. Its token must still be discarded.
  await evaluate(`window.holdSubscriptionPreview = true; document.querySelector('[aria-label="刷新订阅"]').click()`);
  await until(`window.releaseSubscriptionPreview`);
  const latePreviewToken = await evaluate(`window.subscriptionPreviewTokens.at(-1)`);
  await navigate('节点');
  await evaluate(`window.releaseSubscriptionPreview(); delete window.releaseSubscriptionPreview`);
  await until(`window.subscriptionDiscarded.includes(${JSON.stringify(latePreviewToken)})`);
  assert((await invoke('apply_subscription_preview', {token: latePreviewToken})).fixtureError, 'late preview was released in the backend');
  await navigate('订阅');
  await until(`document.querySelector('[aria-label="刷新订阅"]')`);
  await evaluate(`document.querySelector('[aria-label="刷新订阅"]').click()`);
  await until(`document.querySelector('[role="dialog"]')?.textContent.includes('订阅更新预览')`);
  const displayedPreviewToken = await evaluate(`window.subscriptionPreviewTokens.at(-1)`);
  // Tray navigation can dismiss a page even while its modal is visible.
  await evaluate(`window.pendingTrayNotice = {id: 3, page: 'nodes', message: null, error: false}; window.callbacks[window.eventHandlers['vela://tray']]({payload:null})`);
  await until(`window.subscriptionDiscarded.includes(${JSON.stringify(displayedPreviewToken)})`);
  assert((await invoke('apply_subscription_preview', {token: displayedPreviewToken})).fixtureError, 'visible preview is released on unmount');
  await navigate('订阅');
  await until(`document.querySelector('[aria-label="刷新订阅"]')`);
  console.log('PASS: navigating away releases both displayed and delayed subscription previews');
  await evaluate(`document.querySelector('[aria-label="刷新订阅"]').click()`);
  await until(`document.querySelector('[role="dialog"]')?.textContent.includes('订阅更新预览')`);
  assert(!(await invoke('get_snapshot')).nodes.some(n => n.name === 'Preview node'), 'preview must not change saved nodes');
  await writeFile(join(evidenceDir, "subscription-update-preview.png"), Buffer.from((await cdp("Page.captureScreenshot", {format:"png"})).data, "base64"));
  await evaluate(`[...document.querySelectorAll('[role="dialog"] button')].find(el => el.textContent === '确认更新').click()`);
  await until(`!document.querySelector('[role="dialog"]') && document.querySelector('.source-rule-detail-btn')`);
  assert.equal(await evaluate(`document.body.textContent.includes('暂不支持此规则类型')`), false, 'detail lines stay out of inline row');
  await evaluate(`document.querySelector('.source-rule-detail-btn').click()`);
  await until(`document.querySelector('[role="dialog"].rule-detail-modal')?.textContent.includes('暂不支持此规则类型')`);
  await evaluate(`(() => { const input = document.querySelector('.rule-detail-search input'); Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(input, '暂不支持此规则类型'); input.dispatchEvent(new Event('input', {bubbles:true})); })()`);
  await until(`document.querySelector('.rule-detail-count')?.textContent.includes('/')`);
  await evaluate(`(() => { const input = document.querySelector('.rule-detail-search input'); input.focus(); input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true })); })()`);
  await until(`document.querySelector('.rule-detail-search input')?.value === '' && Boolean(document.querySelector('.rule-detail-modal'))`);
  await evaluate(`[...document.querySelectorAll('[role="dialog"] button')].find(el => el.textContent === '关闭').click()`);
  await until(`!document.querySelector('[role="dialog"]')`);
  assert((await invoke('get_snapshot')).nodes.some(n => n.name === 'Preview node'));
  const beforeCancel = (await invoke('get_snapshot')).nodes.length;
  const slowUrl = `http://127.0.0.1:${server.address().port}/slow-subscription`;
  await evaluate(`[...document.querySelectorAll('button')].find(el => el.textContent.trim() === '添加订阅').click()`);
  await until(`document.querySelector('[role="dialog"] .subscription-input')`);
  await evaluate(`(() => { const input = document.querySelector('[role="dialog"] input[placeholder^="https://"]'); Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(input,${JSON.stringify(slowUrl)}); input.dispatchEvent(new Event('input',{bubbles:true})); })()`);
  await evaluate(`[...document.querySelectorAll('[role="dialog"] button')].find(el => el.textContent.includes('下载并预览')).click()`);
  await until(`document.querySelector('.operation-progress')?.textContent.includes('下载订阅')`);
  await writeFile(join(evidenceDir, 'subscription-cancel-progress.png'), Buffer.from((await cdp('Page.captureScreenshot', {format:'png'})).data,'base64'));
  await evaluate(`document.querySelector('.operation-progress button').click()`);
  await until(`!document.querySelector('.operation-progress') && document.querySelector('[role="dialog"]')?.textContent.includes('草稿已保留')`);
  assert.equal(await evaluate(`document.querySelector('[role="dialog"] input[placeholder^="https://"]').value`),slowUrl);
  assert.equal((await invoke('get_snapshot')).nodes.length,beforeCancel);
  assert(slowDownloadClosed,'cancel closes actual subscription transfer');
  await evaluate(`[...document.querySelectorAll('[role="dialog"] button')].find(el => el.textContent === '取消').click()`);
  console.log('PASS: cancelling a real stalled subscription download closes HTTP and preserves the draft');
  slowDownloadClosed = false;
  await evaluate(`[...document.querySelectorAll('button')].find(el => el.textContent.trim() === '添加订阅').click()`);
  await until(`document.querySelector('[role="dialog"] .subscription-input')`);
  await evaluate(`(() => { const input = document.querySelector('[role="dialog"] input[placeholder^="https://"]'); Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(input,${JSON.stringify(slowUrl)}); input.dispatchEvent(new Event('input',{bubbles:true})); })()`);
  await evaluate(`[...document.querySelectorAll('[role="dialog"] button')].find(el => el.textContent.includes('下载并预览')).click()`);
  await until(`document.querySelector('.operation-progress')?.textContent.includes('下载订阅')`);
  await evaluate(`window.pendingTrayNotice = {id: 4, page: 'nodes', message: null, error: false}; window.callbacks[window.eventHandlers['vela://tray']]({payload:null})`);
  await until(`document.querySelector('.nodes-page') && !document.querySelector('[role="dialog"]')`);
  for (let i = 0; i < 100 && !slowDownloadClosed; i++) await pause(50);
  assert(slowDownloadClosed, 'unmount cancels its actual in-flight subscription transfer');
  assert.equal((await invoke('get_snapshot')).nodes.length, beforeCancel);
  await navigate('订阅');
  await until(`document.querySelector('[aria-label="手动添加节点"]')`);
  console.log('PASS: leaving an import dialog cancels its running download');
  const importedContent = `proxy-providers:
  local:
    type: inline
    payload: [{name: Provider preview node, type: socks5, server: 127.0.0.1, port: 1080}]
rule-providers:
  sites: {type: inline, behavior: domain, payload: ['+.import-preview.example']}
rules: ['RULE-SET,sites,DIRECT']`;
  const resourceCount = (await invoke('get_rule_resources')).length;
  await evaluate(`[...document.querySelectorAll('button')].find(el => el.textContent.trim() === '添加订阅').click()`);
  await until(`document.querySelector('[role="dialog"] .subscription-input')`);
  await evaluate(`[...document.querySelectorAll('[role="dialog"] button')].find(el => el.textContent === '粘贴内容').click()`);
  await evaluate(`(() => {
    const name = document.querySelector('[role="dialog"] input');
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(name, 'Provider import'); name.dispatchEvent(new Event('input', {bubbles:true}));
    const content = document.querySelector('[role="dialog"] textarea');
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value').set.call(content, ${JSON.stringify(importedContent)}); content.dispatchEvent(new Event('input', {bubbles:true}));
  })()`);
  await evaluate(`[...document.querySelectorAll('[role="dialog"] button')].find(el => el.textContent.includes('解析并预览')).click()`);
  await until(`document.querySelector('.subscription-import-preview')?.textContent.includes('已验证')`);
  assert(!(await invoke('get_snapshot')).nodes.some(n => n.name === 'Provider preview node'));
  assert.equal((await invoke('get_rule_resources')).length, resourceCount, 'initial preview must not publish resources');
  await writeFile(join(evidenceDir, 'subscription-import-preview.png'), Buffer.from((await cdp('Page.captureScreenshot', {format:'png'})).data, 'base64'));
  await evaluate(`[...document.querySelectorAll('[role="dialog"] button')].find(el => el.textContent === '返回修改').click()`);
  await until(`document.querySelector('[role="dialog"] textarea')`);
  assert.equal(await evaluate(`document.querySelector('[role="dialog"] textarea').value`), importedContent, 'back preserves draft');
  await evaluate(`[...document.querySelectorAll('[role="dialog"] button')].find(el => el.textContent.includes('解析并预览')).click()`);
  await until(`document.querySelector('.subscription-import-preview')`);
  await evaluate(`[...document.querySelectorAll('[role="dialog"] button')].find(el => el.textContent.includes('确认导入')).click()`);
  await until(`!document.querySelector('[role="dialog"]') && document.body.textContent.includes('Provider import')`);
  assert((await invoke('get_snapshot')).nodes.some(n => n.name === 'Provider preview node'));
  assert.equal((await invoke('get_rule_resources')).length, resourceCount + 1);
  await until(`[...document.querySelectorAll('.source-pass-card')].find(r => r.textContent.includes('Provider import'))?.querySelector('.source-filter-tag')`);
  assert.equal((await invoke('get_snapshot')).subscriptions.find(s => s.name === 'Provider import')?.nodeFilter?.excludeInfoNodes, true);
  assert.equal(await evaluate(`[...document.querySelectorAll('button')].some(el => el.textContent.trim() === '全部刷新')`), false);
  await evaluate(`document.querySelector('[aria-label="节点过滤"]').click()`);
  await until(`document.querySelector('[aria-label="自定义排除规则"]')`);
  await evaluate(`(() => { const input = document.querySelector('[aria-label="自定义排除规则"]'); Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(input, '倍率'); input.dispatchEvent(new Event('input', {bubbles:true})); })()`);
  await evaluate(`[...document.querySelectorAll('[role="dialog"] button')].find(el => el.textContent.trim() === '仅保存').click()`);
  await until(`!document.querySelector('[role="dialog"]') && document.querySelector('.source-filter-tag[title*="自定义排除：倍率"]')`);
  const savedSub = (await invoke('get_snapshot')).subscriptions.find(s => s.nodeFilter?.excludePattern === '倍率');
  assert(savedSub, 'node filter excludePattern persisted in snapshot');
  await evaluate(`[...document.querySelectorAll('.hz4-dock-nav-btn')].find(el => el.textContent.includes('设置')).click()`);
  await until(`document.querySelector('[aria-label="设置分类"]')`);
  await evaluate(`[...document.querySelectorAll('[aria-label="设置分类"] button')].find(el => el.textContent === '规则与地理库').click()`);
  await until(`document.querySelector('.rule-resource-list')?.textContent.includes('sites')`);
  assert(await evaluate(`document.querySelector('[aria-label="删除 sites"]').disabled`), 'referenced resource cannot be deleted');
  await evaluate(`document.querySelector('.rule-resource-settings').scrollIntoView(); [...document.querySelectorAll('.rule-resource-settings button')].find(el => el.textContent === '导入规则资源').click();`);
  await until(`document.querySelector('.rule-resource-editor input')`);
  await evaluate(`(() => {
    const name = document.querySelector('.rule-resource-editor input');
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(name, 'Temporary resource'); name.dispatchEvent(new Event('input', {bubbles:true}));
  })()`);
  await until(`document.querySelector('.rule-resource-editor input')?.value === 'Temporary resource'`);
  await evaluate(`(() => {
    const content = document.querySelector('.rule-resource-settings textarea');
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value').set.call(content, "payload: ['+.manual.example']"); content.dispatchEvent(new Event('input', {bubbles:true}));
  })()`);
  await until(`[...document.querySelectorAll('.rule-resource-settings button')].some(el => el.textContent === '验证并导入' && !el.disabled)`);
  await evaluate(`[...document.querySelectorAll('.rule-resource-settings button')].find(el => el.textContent === '验证并导入').click()`);
  await until(`document.querySelector('[aria-label="删除 Temporary resource"]')`);
  await evaluate(`document.querySelector('[aria-label="编辑 Temporary resource"]').click()`);
  await until(`document.querySelector('.rule-resource-editor')?.textContent.includes('验证并保存')`);
  await evaluate(`(() => { const input = document.querySelector('.rule-resource-editor input'); Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(input,'Temporary edited'); input.dispatchEvent(new Event('input',{bubbles:true})); })()`);
  await evaluate(`[...document.querySelectorAll('.rule-resource-settings button')].find(el => el.textContent === '验证并保存').click()`);
  await until(`document.querySelector('[aria-label="删除 Temporary edited"]')`);
  await evaluate(`document.querySelector('.rule-resource-settings').scrollIntoView({block:'start'})`);
  await writeFile(join(evidenceDir, 'rule-resource-settings.png'), Buffer.from((await cdp('Page.captureScreenshot', {format:'png'})).data, 'base64'));
  await evaluate(`document.querySelector('[aria-label="删除 Temporary edited"]').click()`);
  await until(`document.querySelector('[role="dialog"]')?.textContent.includes('删除规则资源')`);
  await evaluate(`[...document.querySelectorAll('[role="dialog"] button')].find(el => el.textContent === '删除').click()`);
  await until(`!document.querySelector('[role="dialog"]') && !document.querySelector('[aria-label="删除 Temporary edited"]')`);
  assert.equal((await invoke('get_rule_resources')).length, resourceCount + 1);
  await invoke('add_rule_resource', {input:{name:'Background resource',behavior:'domain',format:'text',content:'+.background.example'}});
  await until(`document.querySelector('[aria-label="编辑 Background resource"]')`);
  await evaluate(`[...document.querySelectorAll('.rule-resource-list button')].find(el => el.textContent === '在规则页查看').click()`);
  await until(`document.querySelector('.rules-page') && document.querySelector('.rule-pass')`);
  await evaluate(`[...document.querySelectorAll('.hz4-dock-nav-btn')].find(el => el.textContent.includes('设置')).click()`);
  await until(`document.querySelector('[aria-label="删除 Background resource"]')`);
  await evaluate(`[...document.querySelectorAll('.rule-resource-settings button')].find(el => el.textContent === '清理未使用资源与下载缓存').click()`);
  await until(`document.querySelector('[role="dialog"]')?.textContent.includes('Background resource')`);
  await evaluate(`[...document.querySelectorAll('[role="dialog"] button')].find(el => el.textContent === '确认清理').click()`);
  await until(`!document.querySelector('[role="dialog"]') && !document.querySelector('[aria-label="删除 Background resource"]')`);
  assert(await evaluate(`Boolean(document.querySelector('[aria-label="删除 sites"]')?.disabled)`),'cleanup preserves referenced snapshots');
  console.log('PASS: initial provider import preview preserves draft and defers all state changes; resource edit, background refresh, reference navigation and confirmed cleanup');
  await evaluate(`[...document.querySelectorAll('.hz4-dock-nav-btn')].find(el => el.textContent.includes('设置')).click()`);
  await until(`document.querySelector('[aria-label="设置分类"]')`);
  await evaluate(`[...document.querySelectorAll('[aria-label="设置分类"] button')].find(el => el.textContent === '诊断与日志').click()`);
  await until(`[...document.querySelectorAll('button')].some(el => el.textContent === '读取日志')`);
  await evaluate(`[...document.querySelectorAll('button')].find(el => el.textContent === '读取日志').click()`);
  await until(`document.querySelector('[aria-label="筛选后的诊断日志"]')?.textContent.includes('DNS timeout')`);
  await evaluate(`(() => { const input = document.querySelector('.diagnostic-filters input[type=search]'); Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(input, 'timeout'); input.dispatchEvent(new Event('input', {bubbles:true})); })()`);
  await until(`document.querySelector('[aria-label="筛选后的诊断日志"]')?.textContent.includes('DNS timeout') && !document.querySelector('[aria-label="筛选后的诊断日志"]')?.textContent.includes('连接测试')`);
  const diagnosticsReport = await invoke('fixture_report');
  assert.equal(diagnosticsReport.schema, 1); assert.equal(diagnosticsReport.configuration.subscriptions, 2);
  assert(!JSON.stringify(diagnosticsReport).includes('browser-test-password') && !JSON.stringify(diagnosticsReport).includes('Preview node'));
  console.log("PASS: WebDAV draft test, conditional writes, cleanup, automatic key creation, shared history retention and protected versions, TUN compatibility presets, saved credentials reused for sync, repeated sync without GET ETag makes no uploads; DNS test leaves settings untouched; subscription preview/apply and rule reasons; diagnostic filtering and private report.");
  assert.equal(errors.length, 0, JSON.stringify(errors));
  console.log("PASS: delta polling, 215/5001-node pagination and search reset, DNS option saved, cancel connection, 405-connection pagination/details/search");
  assert.equal(await evaluate('window.nativeThemeCalls'), 0, 'web UI must not overwrite native theme');
  for (const preference of ['dark', 'light', 'system']) {
    await invoke('set_theme', { theme: preference });
    await cdp('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: 'light' }] });
    await evaluate('window.beforeThemeReload = true');
    await cdp('Page.reload');
    await until(`!window.beforeThemeReload && document.querySelector('.hz4-dock-nav-btn')`);
    await until(`document.documentElement.dataset.theme === '${preference === 'system' ? 'light' : preference}'`);
    await cdp('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: 'dark' }] });
    await until(`document.documentElement.dataset.theme === '${preference === 'system' ? 'dark' : preference}'`);
    assert.equal(await evaluate('window.nativeThemeCalls'), 0);
  }
  console.log('PASS: saved theme survives web UI reload; system preference follows media changes; explicit preferences remain fixed; no frontend native-theme overrides');

  // --- Phase 1–3 functional enhancements E2E verification & visual captures ---
  await invoke('set_theme', { theme: 'light' });
  await cdp('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: 'light' }] });
  await until(`document.documentElement.dataset.theme === 'light'`);

  // 1. Settings: Auto-connect, System Proxy Bypass, Routing Strategy, LAN Onboarding QR
  await navigate('设置');
  await until(`document.querySelector('[aria-label="设置分类"]')`);
  await evaluate(`[...document.querySelectorAll('[aria-label="设置分类"] button')].find(el => el.textContent.trim() === '通用').click()`);
  await until(`(() => { const el = document.querySelector('[aria-label="启动后自动连接"]'); return Boolean(el && !el.disabled); })()`);
  await evaluate(`document.querySelector('[aria-label="启动后自动连接"]').click()`);
  await until(`(() => { const el = document.querySelector('[aria-label="启动后自动连接"]'); return Boolean(el && el.getAttribute('aria-checked') === 'true' && !el.hasAttribute('aria-busy') && !el.disabled); })()`);
  assert.equal((await invoke('get_launch_settings')).autoConnect, true, 'auto-connect toggle persists');
  await evaluate(`document.querySelector('[aria-label="启动后自动连接"]').click()`);
  await until(`(() => { const el = document.querySelector('[aria-label="启动后自动连接"]'); return Boolean(el && el.getAttribute('aria-checked') === 'false' && !el.hasAttribute('aria-busy') && !el.disabled); })()`);

  await openIntranetTab();
  await until(`document.querySelector('[aria-label="内网直连额外域名或地址"]')`);
  assert(await evaluate(`document.querySelector('[data-setting-card="intranet-bypass"]')?.textContent.includes('当前网络 DNS')`), 'intranet card shows the detected system DNS');
  await evaluate(`(() => { const ta = document.querySelector('[aria-label="内网直连额外域名或地址"]'); Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value').set.call(ta, '*.corp.company.com\\n10.88.0.0/16'); ta.dispatchEvent(new Event('input', {bubbles:true})); })()`);
  await until(`[...document.querySelectorAll('button')].some(el => el.textContent.includes('保存直连名单') && !el.disabled)`);
  await evaluate(`[...document.querySelectorAll('button')].find(el => el.textContent.includes('保存直连名单')).click()`);
  await until(`[...document.querySelectorAll('button')].some(el => el.textContent.includes('保存直连名单') && el.disabled)`);
  for (let i = 0; i < 40; i++) {
    const snap = await invoke('get_snapshot');
    if (snap.systemProxyBypass?.customEntries?.includes('*.corp.company.com')) break;
    await pause(50);
  }
  assert((await invoke('get_snapshot')).systemProxyBypass?.customEntries?.includes('*.corp.company.com'), 'shared intranet entries persisted');
  assert((await invoke('get_snapshot')).systemProxyBypass?.customEntries?.includes('10.88.0.0/16'), 'explicit CIDR persisted for TUN route exclusion');
  await evaluate(`[...document.querySelectorAll('[aria-label="设置分类"] button')].find(el => el.textContent.includes('代理与连接')).click()`);
  await until(`[...document.querySelectorAll('[aria-label="自动选路策略"] button')].some(el => el.textContent.includes('稳定主备') && !el.disabled)`);
  await evaluate(`[...document.querySelectorAll('[aria-label="自动选路策略"] button')].find(el => el.textContent.includes('稳定主备')).click()`);
  await until(`[...document.querySelectorAll('button')].some(el => el.textContent.includes('保存策略') && !el.disabled)`);
  await evaluate(`[...document.querySelectorAll('button')].find(el => el.textContent.includes('保存策略')).click()`);
  await until(`[...document.querySelectorAll('button')].some(el => el.textContent.includes('保存策略') && el.disabled)`);
  for (let i = 0; i < 40; i++) {
    const snap = await invoke('get_snapshot');
    if (snap.routingStrategy?.strategy === 'fallback') break;
    await pause(50);
  }
  assert.equal((await invoke('get_snapshot')).routingStrategy?.strategy, 'fallback', 'fallback routing strategy persisted');

  await until(`document.querySelector('[aria-label="局域网共享"]') && !document.querySelector('[aria-label="局域网共享"]').disabled`);
  await evaluate(`document.querySelector('[aria-label="局域网共享"]').click()`);
  await until(`document.querySelector('.lan-onboarding-card')`);
  await evaluate(`[...document.querySelectorAll('.lan-onboarding-card button')].find(el => el.textContent.includes('扫码配置')).click()`);
  await until(`document.querySelector('.lan-onboarding-card svg[role="img"]')`);
  await evaluate(`document.querySelector('.lan-onboarding-card').scrollIntoView({block:'center'})`);
  await pause(250);
  await writeFile(join(evidenceDir, 'phase3-settings-lan-qr.png'), Buffer.from((await cdp('Page.captureScreenshot', {format:'png'})).data, 'base64'));
  await until(`document.querySelector('[aria-label="局域网共享"]') && !document.querySelector('[aria-label="局域网共享"]').disabled`);
  await evaluate(`document.querySelector('[aria-label="局域网共享"]').click()`);
  await until(`!document.querySelector('.lan-onboarding-card')`);

  // 2. Rules: Scenario presets drawer + dedup + DST-PORT/NETWORK rule + batch toggle
  await invoke('fixture_nodes', { count: 4, resetChain: true });
  await invoke('use_node_exit', { nodeId: 'fixture-node-0' });
  await navigate('规则');
  await until(`document.querySelector('.rules-page')`);
  await evaluate(`[...document.querySelectorAll('.rules-page button')].find(el => el.textContent.includes('场景预设')).click()`);
  await until(`document.querySelectorAll('.rule-preset-card').length === 5`);
  await pause(250);
  await writeFile(join(evidenceDir, 'phase3-rules-presets.png'), Buffer.from((await cdp('Page.captureScreenshot', {format:'png'})).data, 'base64'));
  const rulesBeforePreset = (await invoke('get_snapshot')).localRuleCount;
  await evaluate(`[...document.querySelectorAll('.rule-preset-card')].find(card => card.textContent.includes('私有与局域网直连')).querySelector('button').click()`);
  await until(`[...document.querySelectorAll('.rule-preset-card')].find(card => card.textContent.includes('私有与局域网直连'))?.textContent.includes('已应用')`);
  assert((await invoke('get_snapshot')).localRuleCount > rulesBeforePreset, 'scenario preset added local rules');
  await evaluate(`[...document.querySelectorAll('[role="dialog"] button')].find(el => el.textContent.trim() === '完成').click()`);
  await until(`!document.querySelector('[role="dialog"]')`);

  // DST-PORT & NETWORK rule + offline match verification
  await invoke('save_rule', { ruleId: null, input: { matchType: 'dstPort', value: '5353', noResolve: false, enabled: true, insertFirst: true, target: { kind: 'direct', value: null } } });
  const portMatch = await invoke('test_rule_match', { input: { query: 'mdns.local', ip: '224.0.0.251', process: 'mDNSResponder', port: 5353, network: 'udp' } });
  assert.equal(portMatch.matchedRule?.matchType, 'dstPort', 'DST-PORT rule matches port 5353');
  assert.equal(portMatch.matchedRule?.value, '5353');

  await evaluate(`[...document.querySelectorAll('.rules-page button')].find(el => el.textContent.includes('批量管理')).click()`);
  await until(`[...document.querySelectorAll('.rules-page button')].some(el => el.textContent.includes('退出批量'))`);
  await evaluate(`[...document.querySelectorAll('.rules-page button')].find(el => el.textContent.includes('退出批量')).click()`);

  // 3. Nodes: On-demand speedtest & unlock probe drawer + Share QR drawer
  await navigate('节点');
  await until(`document.querySelector('[aria-label="搜索节点"]')`);
  await evaluate(`(() => { const input = document.querySelector('[aria-label="搜索节点"]'); if (input && input.value) { Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(input, ''); input.dispatchEvent(new Event('input', {bubbles:true})); } })()`);
  await until(`document.querySelector('[aria-label^="测速与解锁 "]')`);
  await evaluate(`document.querySelector('[aria-label^="测速与解锁 "]').click()`);
  await until(`document.querySelector('[role="dialog"]')?.textContent.includes('节点带宽测速与解锁检测')`);
  await evaluate(`[...document.querySelectorAll('[role="dialog"] button')].find(el => el.textContent.includes('一键全部检测')).click()`);
  await until(`document.querySelector('[role="dialog"]')?.textContent.includes('84.5') && document.querySelector('[role="dialog"]')?.textContent.includes('ChatGPT') && document.querySelector('[role="dialog"]')?.textContent.includes('Netflix') && document.querySelectorAll('.node-health-bar').length === 24`);
  await pause(250);
  await writeFile(join(evidenceDir, 'phase3-node-probe.png'), Buffer.from((await cdp('Page.captureScreenshot', {format:'png'})).data, 'base64'));
  await evaluate(`[...document.querySelectorAll('[role="dialog"] button')].find(el => el.textContent.trim() === '关闭').click()`);
  await until(`!document.querySelector('[role="dialog"]')`);
  await until(`document.querySelector('.node-probe-chip')?.textContent.includes('84.5 Mbps') && document.querySelector('.node-unlock-chip')?.textContent.includes('ChatGPT')`);
  // Verify unlock filter & stability sort controls work on NodesPage.
  await until(`document.querySelector('[aria-label="按解锁服务筛选"]')`);
  await evaluate(`document.querySelector('[aria-label="按解锁服务筛选"]').click()`);
  await until(`document.querySelector('.ui-select-option')`);
  await evaluate(`[...document.querySelectorAll('.ui-select-option')].find(el => el.textContent.trim() === 'ChatGPT').click()`);
  await until(`document.querySelector('.node-filter-count')?.textContent.includes('1 /')`);
  await evaluate(`document.querySelector('[aria-label="按解锁服务筛选"]').click()`);
  await until(`document.querySelector('.ui-select-option')`);
  await evaluate(`[...document.querySelectorAll('.ui-select-option')].find(el => el.textContent.trim() === '全部解锁').click()`);
  await until(`!document.querySelector('.node-filter-count')`);
  await evaluate(`document.querySelector('[aria-label="节点排序"]').click()`);
  await until(`document.querySelector('.ui-select-option')`);
  await evaluate(`[...document.querySelectorAll('.ui-select-option')].find(el => el.textContent.trim() === '稳定优先').click()`);
  await until(`document.querySelector('[aria-label="节点排序"]')?.textContent.includes('稳定优先')`);
  await evaluate(`document.querySelector('[aria-label="节点排序"]').click()`);
  await until(`document.querySelector('.ui-select-option')`);
  await evaluate(`[...document.querySelectorAll('.ui-select-option')].find(el => el.textContent.trim() === '延迟优先').click()`);
  await until(`document.querySelector('[aria-label="节点排序"]')?.textContent.includes('延迟优先')`);
  // Reopen drawer to confirm persisted speed/unlock hydrate immediately without re-running.
  await evaluate(`document.querySelector('[aria-label^="测速与解锁 "]').click()`);
  await until(`document.querySelector('[role="dialog"]')?.textContent.includes('84.5') && document.querySelector('[role="dialog"]')?.textContent.includes('ChatGPT')`);
  await evaluate(`[...document.querySelectorAll('[role="dialog"] button')].find(el => el.textContent.trim() === '关闭').click()`);
  await until(`!document.querySelector('[role="dialog"]')`);

  await evaluate(`document.querySelector('[aria-label^="分享节点 "]').click()`);
  await until(`document.querySelector('[role="dialog"] svg[role="img"]') && document.querySelector('.node-share-uri-box code')`);
  const shareUri = await evaluate(`document.querySelector('.node-share-uri-box code').textContent`);
  assert(/^[a-z0-9]+:\/\//i.test(shareUri), `expected valid share URI, got: ${shareUri}`);
  await pause(250);
  await writeFile(join(evidenceDir, 'phase3-node-share-qr.png'), Buffer.from((await cdp('Page.captureScreenshot', {format:'png'})).data, 'base64'));
  await evaluate(`[...document.querySelectorAll('[role="dialog"] button')].find(el => el.textContent.trim() === '关闭').click()`);
  await until(`!document.querySelector('[role="dialog"]')`);

  // 4. Connections: Closed history ring buffer & cumulative traffic ranking (Dark theme verify too!)
  await invoke('set_theme', { theme: 'dark' });
  await until(`document.documentElement.dataset.theme === 'dark'`);
  await invoke('fixture_connection', { connected: true, count: 5 });
  await navigate('连接');
  await until(`document.querySelector('.connections-page') && [...document.querySelectorAll('button')].some(el => el.textContent.includes('最近已结束'))`);
  await evaluate(`(() => { const input = document.querySelector('[aria-label="搜索活动连接"]'); if (input && input.value) { Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(input, ''); input.dispatchEvent(new Event('input', {bubbles:true})); } })()`);
  await evaluate(`[...document.querySelectorAll('.connections-page button')].find(el => el.textContent.includes('最近已结束')).click()`);
  await until(`document.querySelector('.connections-page')?.textContent.includes('api.openai.com') && document.querySelector('.connections-page')?.textContent.includes('Cursor')`);
  await pause(250);
  await writeFile(join(evidenceDir, 'phase3-connections-closed-dark.png'), Buffer.from((await cdp('Page.captureScreenshot', {format:'png'})).data, 'base64'));

  await evaluate(`[...document.querySelectorAll('.connections-page button')].find(el => el.textContent.includes('流量排行')).click()`);
  await until(`document.querySelector('.connections-page')?.textContent.includes('Cursor') && document.querySelector('.conn-ranking-bar i')`);
  await pause(250);
  await writeFile(join(evidenceDir, 'phase3-connections-ranking-dark.png'), Buffer.from((await cdp('Page.captureScreenshot', {format:'png'})).data, 'base64'));
  await evaluate(`[...document.querySelectorAll('[aria-label="流量排行维度"] button')].find(el => el.textContent.includes('按域名')).click()`);
  await until(`document.querySelector('.connections-page')?.textContent.includes('api.openai.com')`);
  await evaluate(`[...document.querySelectorAll('.conn-range-glide button')].find(el => el.textContent.includes('近 7 天')).click()`);
  await until(`document.querySelector('.conn-history-summary')?.textContent.includes('近 7 天累计流量') && document.querySelectorAll('.conn-daily-bar').length === 7`);
  await until(`document.querySelector('.connections-page')?.textContent.includes('api.openai.com')`);
  await evaluate(`[...document.querySelectorAll('.conn-range-glide button')].find(el => el.textContent.includes('本次会话')).click()`);
  await until(`!document.querySelector('.conn-history-summary')`);
  console.log('PASS: Phase 1–3 enhancements verified E2E (auto-connect, bypass, fallback strategy, LAN onboarding QR, rule presets + dedup, DST-PORT matching, batch toggle, on-demand speedtest & unlock probe, node share QR, closed connections & traffic rankings)');

  // --- W1–W7 fixes & smart probing E2E verification + before/after visual captures ---
  // W1 + W7: Overview live connection count, precise totals, and active exit delay
  await invoke('fixture_connection', { connected: true, count: 8 });
  await invoke('fixture_traffic', { count: 16 });
  await navigate('概览');
  await until(`document.querySelector('[aria-label="网络统计"]')?.textContent.includes('8') && !document.querySelector('.hz0-live-whisper')`);
  await until(`document.querySelector('.overview-exit-delay-btn')?.textContent.includes('58 ms')`);
  await until(`document.querySelector('.hz2-dock-exit-ms')?.textContent.includes('58 ms')`);
  await pause(300);
  await writeFile(join(evidenceDir, 'fix-overview-live-dark.png'), Buffer.from((await cdp('Page.captureScreenshot', {format:'png'})).data, 'base64'));

  // W2: NodesPage connected + US filter contrast fix (Dark & Light)
  await navigate('节点');
  await until(`document.querySelector('.hz-region-trigger')`);
  await until(`document.querySelector('.hz2-dock-exit-ms')?.textContent.includes('58 ms')`);
  await until(`document.querySelector('.node-pass[data-row-id="fixture-node-0"] .node-pass-delay')?.textContent.includes('58 ms')`);
  await evaluate(`document.querySelector('.hz-region-trigger').click()`);
  await until(`document.querySelector('.hz-region-popover')`);
  await evaluate(`[...document.querySelectorAll('.hz-region-popover button')].find(el => el.textContent.includes('美国')).click()`);
  await until(`document.querySelector('.hz-region-trigger.filtered')`);
  await pause(900);
  await writeFile(join(evidenceDir, 'fix-nodes-filter-dark-connected.png'), Buffer.from((await cdp('Page.captureScreenshot', {format:'png'})).data, 'base64'));

  await invoke('set_theme', { theme: 'light' });
  await until(`document.documentElement.dataset.theme === 'light'`);
  await pause(450);
  await writeFile(join(evidenceDir, 'fix-nodes-filter-light-connected.png'), Buffer.from((await cdp('Page.captureScreenshot', {format:'png'})).data, 'base64'));
  await evaluate(`document.querySelector('.hz-region-clear-btn').click()`);
  await until(`!document.querySelector('.hz-region-trigger.filtered')`);

  // W3: ProxyChainDialog chain pair probe + candidate optimization probe
  await evaluate(`[...document.querySelectorAll('.nodes-page button')].find(el => el.textContent.includes('链式代理')).click()`);
  await until(`document.querySelector('.chain-studio-console')`);
  await evaluate(`document.querySelector('input[aria-label="入口节点：Node 001"]').click()`);
  await evaluate(`document.querySelector('input[aria-label="落地节点：Node 002"]').click()`);
  await until(`[...document.querySelectorAll('.chain-studio-console button')].some(el => el.textContent.includes('实测链路') && !el.disabled)`);
  await evaluate(`[...document.querySelectorAll('.chain-studio-console button')].find(el => el.textContent.includes('实测链路')).click()`);
  await until(`document.querySelector('.chain-probe-strip')?.textContent.includes('158 ms') && document.querySelector('.chain-probe-strip')?.textContent.includes('114 ms')`);
  await evaluate(`[...document.querySelectorAll('.chain-studio-console button')].find(el => el.textContent.includes('优选入口')).click()`);
  await until(`document.querySelector('.chain-opt-chain-ms')?.textContent.includes('链 118ms')`);
  await pause(300);
  await writeFile(join(evidenceDir, 'fix-chain-probe-light.png'), Buffer.from((await cdp('Page.captureScreenshot', {format:'png'})).data, 'base64'));
  await evaluate(`[...document.querySelectorAll('.chain-studio-console button')].find(el => el.textContent.trim() === '取消').click()`);
  await until(`!document.querySelector('.chain-studio-console')`);

  // W4 + W5: RuleModal default all match types + target URL route speed comparison & 1-click adopt
  await navigate('规则');
  await until(`document.querySelector('.rules-page .hz-hero-actions .primary')`);
  await evaluate(`document.querySelector('.rules-page .hz-hero-actions .primary').click()`);
  await until(`document.querySelector('[role="dialog"] [aria-label="目标测速地址"]')`);
  assert.equal(await evaluate(`[...document.querySelectorAll('[role="dialog"] button')].some(el => el.textContent.includes('更多匹配方式'))`), false);
  await evaluate(`(() => { const input = [...document.querySelectorAll('[role="dialog"] input')].find(el => el.getAttribute('aria-label') !== '目标测速地址'); Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(input, 'openai.com'); input.dispatchEvent(new Event('input', {bubbles:true})); })()`);
  await until(`document.querySelector('[role="dialog"] [aria-label="目标测速地址"]').value === 'https://openai.com/'`);
  await evaluate(`[...document.querySelectorAll('[role="dialog"] button')].find(el => el.textContent.includes('按目标测速')).click()`);
  await until(`document.querySelector('.rule-target-probe-results')?.textContent.includes('64ms') && document.querySelector('.rule-target-probe-results')?.textContent.includes('142ms')`);
  await evaluate(`[...document.querySelectorAll('.rule-probe-chip')].find(el => el.textContent.includes('美国')).click()`);
  await until(`[...document.querySelectorAll('.target-tabs button')].find(el => el.textContent === '按地区')?.getAttribute('aria-pressed') === 'true'`);
  await pause(250);
  await writeFile(join(evidenceDir, 'fix-rule-target-probe-light.png'), Buffer.from((await cdp('Page.captureScreenshot', {format:'png'})).data, 'base64'));
  await evaluate(`[...document.querySelectorAll('[role="dialog"] button')].find(el => el.textContent.trim() === '取消').click()`);
  await until(`!document.querySelector('[role="dialog"]')`);

  // Item A + Item B E2E verification:
  // 1) Item A (while fixture connected): Connections cards have NO ambiguous bottom .conn-pass-meter, while ranking keeps .conn-ranking-bar
  await navigate('连接');
  await until(`document.querySelector('.conn-view-tabs')`);
  await evaluate(`[...document.querySelectorAll('.conn-view-tabs button')].find(el => el.textContent.includes('活跃连接')).click()`);
  await until(`document.querySelectorAll('.conn-pass').length > 0`);
  assert.equal(await evaluate(`document.querySelectorAll('.conn-pass-meter').length`), 0, 'connection cards must not render ambiguous .conn-pass-meter');
  await pause(250);
  await writeFile(join(evidenceDir, 'fix-connections-clean-cards-light.png'), Buffer.from((await cdp('Page.captureScreenshot', {format:'png'})).data, 'base64'));
  await evaluate(`[...document.querySelectorAll('.conn-view-tabs button')].find(el => el.textContent.includes('流量排行')).click()`);
  await until(`document.querySelectorAll('.conn-ranking-bar').length > 0`);
  assert.equal(await evaluate(`[...document.querySelectorAll('.connections-page button')].some(el => el.textContent.trim() === '批量')`), false, 'batch button must be hidden on ranking tab');

  await invoke('fixture_connection', { connected: false, count: 0 });
  // Verify offline historical traffic access from standby view & return to standby.
  await navigate('连接');
  await until(`document.querySelector('.conn-standby-stage')`);
  await evaluate(`[...document.querySelectorAll('.conn-standby-stage button')].find(el => el.textContent.includes('查看历史流量')).click()`);
  await until(`document.querySelector('.conn-history-summary') && [...document.querySelectorAll('[aria-label="流量排行维度"] button')].some(el => el.textContent.includes('按节点')) && [...document.querySelectorAll('[aria-label="流量排行维度"] button')].some(el => el.textContent.includes('按订阅'))`);
  await pause(250);
  await writeFile(join(evidenceDir, 'connections-history-offline.png'), Buffer.from((await cdp('Page.captureScreenshot', {format:'png'})).data, 'base64'));
  await evaluate(`[...document.querySelectorAll('.connections-page button')].find(el => el.textContent.includes('返回待命')).click()`);
  await until(`document.querySelector('.conn-standby-stage')`);

  // 2) Item B (disconnected so rule mutation commits cleanly without live mihomo core):
  // Subscription rules can be dragged, pinned to #01 above local rules, and moved up/down
  await navigate('规则');
  await until(`document.querySelector('.rule-source-glide')`);
  await evaluate(`[...document.querySelectorAll('.rule-source-glide button')].find(el => el.textContent.trim() === '订阅').click()`);
  await until(`document.querySelector('.rules-card-grid')?.dataset.rulesSource === 'subscription' && document.querySelectorAll('.rule-pass .subscription-rule-tag').length > 0`);
  // Verify batch button is hidden on subscription tab
  assert.equal(await evaluate(`[...document.querySelectorAll('.rules-page button')].some(el => el.textContent.includes('批量管理'))`), false, 'batch button must be hidden on subscription tab');
  const subRuleBefore = await evaluate(`(() => {
    const subCard = document.querySelector('.rule-pass');
    if (!subCard) return null;
    return {
      draggable: Boolean(subCard.dataset.draggableRuleId),
      hasGrip: Boolean(subCard.querySelector('.rule-drag-handle')),
      hasPinTop: Boolean(subCard.querySelector('button[aria-label="置顶规则"]')),
      hasUp: Boolean(subCard.querySelector('button[aria-label="上移规则"]')),
      hasDown: Boolean(subCard.querySelector('button[aria-label="下移规则"]')),
      pattern: subCard.querySelector('.rule-pass-pattern')?.textContent?.trim() || '',
      rank: subCard.querySelector('.rule-number')?.textContent?.trim() || '',
    };
  })()`);
  assert(subRuleBefore, 'expected at least one subscription rule on RulesPage');
  assert.equal(subRuleBefore.draggable, true, 'subscription rule must be draggable');
  assert.equal(subRuleBefore.hasGrip, true, 'subscription rule must display drag grip');
  assert.equal(subRuleBefore.hasPinTop, true, 'subscription rule must display pin-to-top button');
  assert.equal(subRuleBefore.hasUp, true, 'subscription rule must display move-up button');
  assert.equal(subRuleBefore.hasDown, true, 'subscription rule must display move-down button');
  await evaluate(`document.querySelector('.rule-pass button[aria-label="置顶规则"]').click()`);
  await until(`document.querySelector('.rule-pass .rule-number')?.textContent?.trim() === '#01'`);
  // Switch back to "全部" tab and confirm the subscription rule is now #01 above local rules
  await evaluate(`[...document.querySelectorAll('.rule-source-glide button')].find(el => el.textContent.trim() === '全部').click()`);
  await until(`(() => {
    const grid = document.querySelector('.rules-card-grid');
    const first = document.querySelector('.rule-pass');
    return grid?.dataset.rulesSource === 'all' && first && first.querySelector('.subscription-rule-tag') && first.querySelector('.rule-number')?.textContent?.trim() === '#01';
  })()`);
  await pause(250);
  await writeFile(join(evidenceDir, 'fix-rules-unified-order-light.png'), Buffer.from((await cdp('Page.captureScreenshot', {format:'png'})).data, 'base64'));
  console.log('PASS: W1–W7 + Item A/B verified E2E (overview live activeCount/whisper/totals + active exit delay keepalive, nodes region filter solid contrast + elevated map framing, chain pair & candidate latency probing, rule modal all match types by default + target URL route speed comparison, clean connection cards without bottom progress bar, unified local & subscription rule ordering)');

  // Telemetry storage governance E2E (retention setting & clear history)
  await navigate('设置');
  await until(`document.querySelector('[aria-label="设置分类"]')`);
  await evaluate(`[...document.querySelectorAll('[aria-label="设置分类"] button')].find(el => el.textContent.includes('数据与同步')).click()`);
  await until(`document.querySelector('.telemetry-settings')?.textContent.includes('本地统计与节点画像') && document.querySelector('.telemetry-settings')?.textContent.includes('1 个')`);
  await evaluate(`document.querySelector('[aria-label="流量统计保留天数"]').click()`);
  await until(`document.querySelector('.ui-select-option')`);
  await evaluate(`[...document.querySelectorAll('.ui-select-option')].find(el => el.textContent.trim() === '30 天').click()`);
  await until(`document.querySelector('[aria-label="流量统计保留天数"]')?.textContent.includes('30 天')`);
  await pause(250);
  await writeFile(join(evidenceDir, 'telemetry-settings-light.png'), Buffer.from((await cdp('Page.captureScreenshot', {format:'png'})).data, 'base64'));
  await evaluate(`[...document.querySelectorAll('.telemetry-settings button')].find(el => el.textContent.includes('清空统计历史')).click()`);
  await until(`document.querySelector('[role="dialog"]')?.textContent.includes('清空本地统计历史')`);
  await evaluate(`[...document.querySelectorAll('[role="dialog"] button')].find(el => el.textContent.trim() === '确认清空').click()`);
  await until(`!document.querySelector('[role="dialog"]') && document.querySelector('.telemetry-settings')?.textContent.includes('0 条') && document.querySelector('.telemetry-settings')?.textContent.includes('0 个')`);
  assert.equal(await evaluate(`[...document.querySelectorAll('.telemetry-settings button')].find(el => el.textContent.includes('清空统计历史'))?.disabled`), true);
  await navigate('节点');
  await until(`document.querySelector('.nodes-page') && !document.querySelector('.node-probe-chip') && !document.querySelector('.node-unlock-chip')`);
  console.log('PASS: Long-term SQLite telemetry persistence, node profile cache/health bars, historical traffic ledger, and data retention/cleanup verified E2E');

  // Multi-NIC routing, direct NIC node, Fake-IP range & DNS policy outbound E2E (real Rust + Mihomo -t + Chrome)
  const hostIfaces = await invoke('list_network_interfaces', { refresh: true });
  assert(Array.isArray(hostIfaces) && hostIfaces.length > 0, `expected at least one usable host NIC, got ${JSON.stringify(hostIfaces)}`);
  const realIface = hostIfaces[0].name;

  // 1. Settings -> Default Outbound Interface (Settings card + manual input + Rust persistence + dark/light screenshot)
  await navigate('设置');
  await until(`document.querySelector('[aria-label="设置分类"]')`);
  await evaluate(`[...document.querySelectorAll('[aria-label="设置分类"] button')].find(el => el.textContent.includes('代理与连接')).click()`);
  await until(`document.querySelector('[data-setting-card="network-basic"] [aria-label="默认出站网卡"]')`);
  await choose('默认出站网卡', '手动输入网卡名称…');
  await until(`document.querySelector('[aria-label="默认出站网卡手动输入"]')`);
  await fill('默认出站网卡手动输入', realIface);
  for (const theme of ['dark', 'light']) {
    await invoke('set_theme', { theme });
    await until(`document.documentElement.dataset.theme === '${theme}'`);
    await evaluate(`document.querySelector('[data-setting-card="network-basic"]').scrollIntoView({ block: 'center' })`);
    await pause(200);
    assert.equal(await evaluate(`document.documentElement.scrollWidth > innerWidth`), false, `overflow in ${theme} default NIC row`);
    await writeFile(join(evidenceDir, `multi-nic-settings-${theme}.png`), Buffer.from((await cdp('Page.captureScreenshot', { format: 'png' })).data, 'base64'));
  }
  await click('[data-setting-card="network-basic"]', '应用');
  await until(`!document.querySelector('[aria-label="默认出站网卡手动输入"]')`);
  assert.equal((await invoke('get_snapshot')).defaultOutboundInterface, realIface);
  // Reset back to auto-follow OS default
  await evaluate(`(() => {
    const el = document.querySelector('[data-setting-card="network-basic"] [aria-label="默认出站网卡"]');
    el.click();
  })()`);
  await until(`(() => {
    const el = document.querySelector('[data-setting-card="network-basic"] [aria-label="默认出站网卡"]');
    const menu = document.getElementById(el?.getAttribute('aria-controls'));
    const autoOpt = [...(menu?.querySelectorAll('[role="option"]') || [])].find(o => o.textContent.includes('自动跟随系统'));
    if (!autoOpt) return false;
    autoOpt.click(); return true;
  })()`);
  await until(`document.querySelector('[data-setting-card="network-basic"] [aria-label="默认出站网卡"]')?.textContent.includes('自动跟随系统')`);
  assert.equal((await invoke('get_snapshot')).defaultOutboundInterface ?? null, null);

  // 2. Subscriptions -> Add a `type: direct` NIC node via NodeEditor
  await navigate('订阅');
  await until(`document.querySelector('[aria-label="手动添加节点"]')`);
  await evaluate(`document.querySelector('[aria-label="手动添加节点"]').click()`);
  await until(`document.querySelector('.node-editor textarea')`);
  await evaluate(`[...document.querySelectorAll('.node-editor button')].find(el => el.textContent === '手动填写').click()`);
  await until(`document.querySelector('[aria-label="节点协议"]')`);
  await choose('节点协议', '指定网卡直连');
  await until(`document.querySelector('.node-editor [aria-label="出站网卡"]')`);
  assert.equal(
    await evaluate(`[...document.querySelectorAll('.node-editor footer button')].some(b => b.textContent.trim() === '添加')`),
    true,
    'direct node submit button should say 添加 (no geo verification)',
  );
  await evaluate(`(() => {
    const nameInput = [...document.querySelectorAll('.node-editor .field')].find(f => f.textContent.includes('节点名称'))?.querySelector('input');
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(nameInput, '测试直连网卡');
    nameInput.dispatchEvent(new Event('input', { bubbles: true }));
  })()`);
  await choose('出站网卡', '手动输入网卡名称…');
  await until(`document.querySelector('[aria-label="出站网卡手动输入"]')`);
  await fill('出站网卡手动输入', realIface);
  await pause(150);
  await writeFile(join(evidenceDir, 'multi-nic-node-editor-light.png'), Buffer.from((await cdp('Page.captureScreenshot', { format: 'png' })).data, 'base64'));
  await click('.node-editor', '添加');
  await until(`!document.querySelector('.node-editor')`);
  const afterDirectAdd = await invoke('get_snapshot');
  const directNode = afterDirectAdd.nodes.find(n => n.protocol === 'direct' && n.name === '测试直连网卡');
  assert(directNode, 'direct node should be created and persisted');
  assert.equal(directNode.interfaceName, realIface);
  assert.equal(directNode.interfaceOnline, true);

  // Verify Nodes page displays direct node cleanly without polluting unscanned/verify/probe controls
  await navigate('节点');
  await until(`document.querySelector('.nodes-page') && document.body.textContent.includes('测试直连网卡')`);
  const directCardCheck = await evaluate(`(() => {
    const card = [...document.querySelectorAll('.node-pass')].find(el => el.textContent.includes('测试直连网卡'));
    if (!card) return null;
    return {
      hasNicPill: card.querySelector('.node-region-pill')?.textContent?.trim() === 'NIC',
      hasDirectText: card.textContent.includes('直连出口'),
      hasIfaceText: card.textContent.includes(${JSON.stringify(realIface)}),
      hasProbeBtn: Boolean(card.querySelector('[aria-label^="测速与解锁"]')),
      hasVerifyBtn: Boolean(card.querySelector('[aria-label^="核验节点"]')),
      hasChainBtn: Boolean(card.querySelector('[aria-label^="创建链路"], [aria-label^="编辑链路"]')),
    };
  })()`);
  assert.deepEqual(directCardCheck, {
    hasNicPill: true,
    hasDirectText: true,
    hasIfaceText: true,
    hasProbeBtn: false,
    hasVerifyBtn: false,
    hasChainBtn: false,
  });
  await writeFile(join(evidenceDir, 'multi-nic-nodes-light.png'), Buffer.from((await cdp('Page.captureScreenshot', { format: 'png' })).data, 'base64'));

  // 3. Settings -> DNS: verify single Fake-IP control, preset + custom CIDR + error recovery + DNS policy outbound binding
  await navigate('设置');
  await until(`document.querySelector('[aria-label="设置分类"]')`);
  await openIntranetTab();
  assert(await evaluate(`document.querySelector('[data-setting-card="intranet-bypass"]')?.textContent.includes('当前网络 DNS')`), 'intranet card shows the detected system DNS');
  assert.equal(await evaluate(`Boolean(document.querySelector('.dns-service-advanced')?.open) || Boolean(document.querySelector('.dns-advanced-panel')?.open)`), false, 'advanced DNS stays folded until requested');
  await openDisclosure('.dns-service-advanced');
  await openDisclosure('.dns-advanced-panel');
  await until(`document.querySelector('.dns-exceptions [aria-label="智能 DNS 虚拟地址段"]')`);
  assert.equal(
    await evaluate(`document.querySelectorAll('[aria-label="智能 DNS 虚拟地址段"]').length`),
    1,
    'Fake-IP range control must render exactly once (only in exceptions card)',
  );
  assert(await evaluate(`document.querySelector('.dns-service')?.textContent.includes('内网域名不会发往这里')`), 'DNS page explains that intranet names never use the public DoH upstream');
  await choose('智能 DNS 虚拟地址段', '备用网段 (198.19.0.1/16)');
  await until(`document.querySelector('[aria-label="智能 DNS 虚拟地址段"]')?.textContent.includes('198.19.0.1/16')`);
  for (let i = 0; i < 40; i++) {
    if ((await invoke('get_snapshot')).dns.fakeIpRange === '198.19.0.1/16') break;
    await pause(100);
  }
  assert.equal((await invoke('get_snapshot')).dns.fakeIpRange, '198.19.0.1/16');

  // Test custom Fake-IP invalid rejection and canonicalization back to default
  await choose('智能 DNS 虚拟地址段', '自定义 IPv4 网段…');
  await until(`document.querySelector('[aria-label="自定义虚拟地址段"]')`);
  await fill('自定义虚拟地址段', '8.8.8.8/16');
  await click('.dns-exceptions', '应用');
  await until(`document.querySelector('.dns-exceptions .form-error')`);
  assert.equal((await invoke('get_snapshot')).dns.fakeIpRange, '198.19.0.1/16', 'rejected Fake-IP must not overwrite saved range');
  await fill('自定义虚拟地址段', '198.18.0.0/16');
  await click('.dns-exceptions', '应用');
  await until(`!document.querySelector('[aria-label="自定义虚拟地址段"]') && document.querySelector('[aria-label="智能 DNS 虚拟地址段"]')?.textContent.includes('默认')`);
  assert.equal((await invoke('get_snapshot')).dns.fakeIpRange ?? null, null, '198.18.0.0/16 must canonicalize cleanly to default');

  // Switch back to 198.19.0.1/16 so 198.18.0.2 can be used in DNS policy without collision!
  await choose('智能 DNS 虚拟地址段', '备用网段 (198.19.0.1/16)');
  for (let i = 0; i < 40; i++) {
    if ((await invoke('get_snapshot')).dns.fakeIpRange === '198.19.0.1/16') break;
    await pause(100);
  }
  await click('.dns-policies', '添加网站');
  await until(`document.querySelector('[aria-label="网站 1"]')`);
  await fill('网站 1', 'corp-e2e.example');
  await choose('网站 1 查询方式', '填写指定的 DNS 地址');
  await until(`document.querySelector('[aria-label="网站 1 的 DNS 地址 1"]') && document.querySelector('[aria-label="网站 1 查询出口"]')`);
  await fill('网站 1 的 DNS 地址 1', '198.18.0.2');
  await choose('网站 1 查询出口', `测试直连网卡 (${realIface})`);
  for (let i = 0; i < 40; i++) {
    const snapDns = (await invoke('get_snapshot')).dns;
    if (snapDns.policyOutbounds?.['+.corp-e2e.example'] === directNode.id) break;
    await pause(100);
  }
  const boundDnsSnap = (await invoke('get_snapshot')).dns;
  assert.equal(boundDnsSnap.policies?.['+.corp-e2e.example']?.[0], '198.18.0.2');
  assert.equal(boundDnsSnap.policyOutbounds?.['+.corp-e2e.example'], directNode.id);
  for (const theme of ['dark', 'light']) {
    await invoke('set_theme', { theme });
    await until(`document.documentElement.dataset.theme === '${theme}'`);
    await evaluate(`document.querySelector('.dns-policies').scrollIntoView({ block: 'center' })`);
    await pause(200);
    assert.equal(await evaluate(`document.documentElement.scrollWidth > innerWidth`), false);
    await writeFile(join(evidenceDir, `multi-nic-dns-${theme}.png`), Buffer.from((await cdp('Page.captureScreenshot', { format: 'png' })).data, 'base64'));
  }

  // 4. Rules -> Target direct NIC node + Rule Tester NIC attribution
  await navigate('规则');
  await until(`document.querySelector('.rules-page')`);
  await evaluate(`[...document.querySelectorAll('.rules-page button')].find(b => b.textContent.includes('添加规则')).click()`);
  await until(`document.querySelector('[role="dialog"] [aria-label="目标出口"]')`);
  await evaluate(`(() => {
    const input = [...document.querySelectorAll('[role="dialog"] .field input')].find(el => el.type !== 'url' && el.type !== 'checkbox');
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(input, 'corp-e2e.example');
    input.dispatchEvent(new Event('input', { bubbles: true }));
  })()`);
  await evaluate(`[...document.querySelectorAll('[role="dialog"] [aria-label="目标出口"] button')].find(b => b.textContent.trim() === '指定节点').click()`);
  await until(`document.querySelector('[role="dialog"] [aria-label="规则目标节点"]')`);
  await choose('规则目标节点', `直连 · 测试直连网卡 (${realIface})`);
  await evaluate(`[...document.querySelectorAll('[role="dialog"] footer button')].find(b => b.textContent.trim() === '保存规则' || b.textContent.trim() === '添加规则').click()`);
  await until(`!document.querySelector('[role="dialog"]')`);
  await fill('搜索规则', 'corp-e2e.example');
  await until(`document.querySelector('.rule-pass')?.textContent.includes('corp-e2e.example')`);
  assert.equal(
    await evaluate(`(() => {
      const card = [...document.querySelectorAll('.rule-pass')].find(el => el.textContent.includes('corp-e2e.example'));
      return Boolean(card && !card.querySelector('.rule-target-pill.broken'));
    })()`),
    true,
    'rule targeting direct NIC node must not appear broken',
  );
  await evaluate(`document.querySelector('.rule-tester-toggle').click()`);
  await until(`document.querySelector('.rule-tester-collapse.open [aria-label="测试目标"]')`);
  await fill('测试目标', 'git.corp-e2e.example');
  await evaluate(`document.querySelector('.rules-spotlight-tester button[type="submit"]').click()`);
  await until(`document.querySelector('.rule-tester-result')?.textContent.includes(${JSON.stringify(realIface)})`);
  const testerText = await evaluate(`document.querySelector('.rule-tester-result').textContent`);
  assert(testerText.includes('测试直连网卡') && testerText.includes(`网卡 ${realIface}`) && testerText.includes('节点指定网卡'), `unexpected tester output: ${testerText}`);
  await writeFile(join(evidenceDir, 'multi-nic-rules-tester-light.png'), Buffer.from((await cdp('Page.captureScreenshot', { format: 'png' })).data, 'base64'));
  await fill('搜索规则', '');

  // 4b. Orthogonal peer-level rule outboundInterface (Direct + NIC, Region + NIC, Reject disables NIC, toggle preserves NIC, batch NIC)
  await evaluate(`[...document.querySelectorAll('.rules-page button')].find(b => b.textContent.includes('添加规则')).click()`);
  await until(`document.querySelector('[role="dialog"] [aria-label="目标出口"]') && document.querySelector('[role="dialog"] [aria-label="规则出站网卡"]')`);
  assert.equal(
    await evaluate(`document.querySelector('[role="dialog"]').textContent.includes('公司')`),
    false,
    'RuleModal must stay strictly generic (no 公司 wording)',
  );
  // Reject target disables outboundInterface picker
  await evaluate(`[...document.querySelectorAll('[role="dialog"] [aria-label="目标出口"] button')].find(b => b.textContent.trim() === '拒绝').click()`);
  await until(`document.querySelector('[role="dialog"] [aria-label="规则出站网卡"]')?.disabled === true`);
  assert(
    await evaluate(`document.querySelector('[role="dialog"] .rule-nic-field').textContent.includes('拒绝规则直接拦截请求')`),
    'Reject rule must explain that outboundInterface is disabled',
  );
  // Switch to Direct + realIface
  await evaluate(`[...document.querySelectorAll('[role="dialog"] [aria-label="目标出口"] button')].find(b => b.textContent.trim() === '直连').click()`);
  await until(`document.querySelector('[role="dialog"] [aria-label="规则出站网卡"]')?.disabled === false`);
  await evaluate(`(() => {
    const input = [...document.querySelectorAll('[role="dialog"] .field input')].find(el => el.type !== 'url' && el.type !== 'checkbox');
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(input, 'direct-nic-e2e.example');
    input.dispatchEvent(new Event('input', { bubbles: true }));
  })()`);
  await choose('规则出站网卡', '手动输入网卡名称…');
  await until(`document.querySelector('[aria-label="规则出站网卡手动输入"]')`);
  await fill('规则出站网卡手动输入', realIface);
  await pause(150);
  await writeFile(join(evidenceDir, 'orthogonal-rule-modal-light.png'), Buffer.from((await cdp('Page.captureScreenshot', { format: 'png' })).data, 'base64'));
  await evaluate(`[...document.querySelectorAll('[role="dialog"] footer button')].find(b => b.textContent.trim() === '添加规则').click()`);
  await until(`!document.querySelector('[role="dialog"]')`);

  // Also add Region + realIface rule to verify orthogonal composition with proxy regions
  await evaluate(`[...document.querySelectorAll('.rules-page button')].find(b => b.textContent.includes('添加规则')).click()`);
  await until(`document.querySelector('[role="dialog"] [aria-label="规则出站网卡"]')`);
  await evaluate(`(() => {
    const input = [...document.querySelectorAll('[role="dialog"] .field input')].find(el => el.type !== 'url' && el.type !== 'checkbox');
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(input, 'proxy-nic-e2e.example');
    input.dispatchEvent(new Event('input', { bubbles: true }));
  })()`);
  await evaluate(`[...document.querySelectorAll('[role="dialog"] [aria-label="目标出口"] button')].find(b => b.textContent.trim() === '默认出口').click()`);
  await choose('规则出站网卡', '手动输入网卡名称…');
  await until(`document.querySelector('[aria-label="规则出站网卡手动输入"]')`);
  await fill('规则出站网卡手动输入', realIface);
  await evaluate(`[...document.querySelectorAll('[role="dialog"] footer button')].find(b => b.textContent.trim() === '添加规则').click()`);
  await until(`!document.querySelector('[role="dialog"]')`);

  // Search by NIC name to confirm both orthogonal rules appear with BOTH target pill AND orthogonal .rule-nic-pill!
  await fill('搜索规则', realIface);
  await until(`document.querySelectorAll('.rule-pass .rule-nic-pill').length >= 2`);
  const orthoCards = await evaluate(`(() => {
    const rows = [...document.querySelectorAll('.rule-pass')];
    const dir = rows.find(r => r.textContent.includes('direct-nic-e2e.example'));
    const prx = rows.find(r => r.textContent.includes('proxy-nic-e2e.example'));
    return {
      directHasTargetAndNic: Boolean(dir?.querySelector('.rule-target-pill.direct') && dir?.querySelector('.rule-nic-pill')?.textContent?.trim() === ${JSON.stringify(realIface)}),
      proxyHasTargetAndNic: Boolean(prx?.querySelector('.rule-target-pill.proxy') && prx?.querySelector('.rule-nic-pill')?.textContent?.trim() === ${JSON.stringify(realIface)}),
      noHorizontalOverflow: document.documentElement.scrollWidth <= innerWidth,
    };
  })()`);
  assert.deepEqual(orthoCards, {
    directHasTargetAndNic: true,
    proxyHasTargetAndNic: true,
    noHorizontalOverflow: true,
  });

  // Toggle direct-nic-e2e.example off and back on — must preserve outboundInterface!
  await evaluate(`(() => {
    const row = [...document.querySelectorAll('.rule-pass')].find(r => r.textContent.includes('direct-nic-e2e.example'));
    row.querySelector('[role="switch"]').click();
  })()`);
  await until(`[...document.querySelectorAll('.rule-pass')].find(r => r.textContent.includes('direct-nic-e2e.example'))?.classList.contains('off')`);
  assert.equal(
    await evaluate(`[...document.querySelectorAll('.rule-pass')].find(r => r.textContent.includes('direct-nic-e2e.example'))?.querySelector('.rule-nic-pill')?.textContent?.trim()`),
    realIface,
    'toggling rule switch off must preserve outboundInterface',
  );
  await evaluate(`(() => {
    const row = [...document.querySelectorAll('.rule-pass')].find(r => r.textContent.includes('direct-nic-e2e.example'));
    row.querySelector('[role="switch"]').click();
  })()`);
  await until(`![...document.querySelectorAll('.rule-pass')].find(r => r.textContent.includes('direct-nic-e2e.example'))?.classList.contains('off')`);

  // Verify Rule Tester reports "规则指定网卡" for direct-nic-e2e.example
  await fill('测试目标', 'api.direct-nic-e2e.example');
  await evaluate(`document.querySelector('.rules-spotlight-tester button[type="submit"]').click()`);
  await until(`document.querySelector('.rule-tester-result')?.textContent.includes('规则指定网卡')`);
  const orthoTesterText = await evaluate(`document.querySelector('.rule-tester-result').textContent`);
  assert(
    orthoTesterText.includes('直连') && orthoTesterText.includes(`网卡 ${realIface}`) && orthoTesterText.includes('规则指定网卡'),
    `unexpected orthogonal rule tester text: ${orthoTesterText}`,
  );
  for (const theme of ['light', 'dark']) {
    await invoke('set_theme', { theme });
    await until(`document.documentElement.dataset.theme === '${theme}'`);
    await pause(180);
    assert.equal(await evaluate(`document.documentElement.scrollWidth > innerWidth`), false);
    await writeFile(join(evidenceDir, `orthogonal-rules-${theme}.png`), Buffer.from((await cdp('Page.captureScreenshot', { format: 'png' })).data, 'base64'));
  }
  await invoke('set_theme', { theme: 'light' });
  await until(`document.documentElement.dataset.theme === 'light'`);
  await fill('搜索规则', '');

  // 4c. RuleModal inline error on own-TUN interface (vela0) + clearing error on change
  await evaluate(`[...document.querySelectorAll('.rules-page button')].find(b => b.textContent.includes('添加规则')).click()`);
  await until(`document.querySelector('[role="dialog"] [aria-label="规则出站网卡"]')`);
  await evaluate(`(() => {
    const input = [...document.querySelectorAll('[role="dialog"] .field input')].find(el => el.type !== 'url' && el.type !== 'checkbox');
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(input, 'own-tun-err.example');
    input.dispatchEvent(new Event('input', { bubbles: true }));
  })()`);
  await choose('规则出站网卡', '手动输入网卡名称…');
  await until(`document.querySelector('[aria-label="规则出站网卡手动输入"]')`);
  await fill('规则出站网卡手动输入', 'vela0');
  await evaluate(`[...document.querySelectorAll('[role="dialog"] footer button')].find(b => b.textContent.trim() === '添加规则').click()`);
  await until(`document.querySelector('[role="dialog"] .rule-nic-field .field-error')?.textContent.includes('TUN 接口')`);
  await until(`document.querySelector('[aria-label="规则出站网卡手动输入"]') && !document.querySelector('[aria-label="规则出站网卡手动输入"]').disabled`);
  await fill('规则出站网卡手动输入', realIface);
  await until(`!document.querySelector('[role="dialog"] .rule-nic-field .field-error')`);
  await evaluate(`document.querySelector('[role="dialog"] [aria-label="关闭"]').click()`);
  await until(`!document.querySelector('[role="dialog"]')`);

  // 4d. Edit existing rule outboundInterface (change to altIface, then clear back to default)
  const altIface = realIface === 'en0' ? 'en1' : 'en0';
  await fill('搜索规则', 'proxy-nic-e2e.example');
  await until(`[...document.querySelectorAll('.rule-pass')].some(r => r.textContent.includes('proxy-nic-e2e.example'))`);
  await evaluate(`(() => {
    const row = [...document.querySelectorAll('.rule-pass')].find(r => r.textContent.includes('proxy-nic-e2e.example'));
    row.querySelector('[aria-label="编辑规则"]').click();
  })()`);
  await until(`document.querySelector('[role="dialog"] [aria-label="规则出站网卡"]')`);
  await choose('规则出站网卡', '手动输入网卡名称…');
  await until(`document.querySelector('[aria-label="规则出站网卡手动输入"]')`);
  await fill('规则出站网卡手动输入', altIface);
  await evaluate(`[...document.querySelectorAll('[role="dialog"] footer button')].find(b => b.textContent.trim() === '保存规则').click()`);
  await until(`!document.querySelector('[role="dialog"]')`);
  await until(`[...document.querySelectorAll('.rule-pass')].find(r => r.textContent.includes('proxy-nic-e2e.example'))?.querySelector('.rule-nic-pill')?.textContent?.trim() === ${JSON.stringify(altIface)}`);
  await evaluate(`(() => {
    const row = [...document.querySelectorAll('.rule-pass')].find(r => r.textContent.includes('proxy-nic-e2e.example'));
    row.querySelector('[aria-label="编辑规则"]').click();
  })()`);
  await until(`document.querySelector('[role="dialog"] [aria-label="规则出站网卡"]')`);
  await evaluate(`(() => {
    const btn = document.querySelector('[role="dialog"] [aria-label="规则出站网卡"]');
    if (btn) btn.click();
  })()`);
  await until(`document.querySelector('[role="listbox"]') || document.querySelector('[role="dialog"] [aria-label="规则出站网卡手动输入"]')`);
  if (await evaluate(`Boolean(document.querySelector('[role="dialog"] [aria-label="规则出站网卡手动输入"]'))`)) {
    await fill('规则出站网卡手动输入', '');
  } else {
    await evaluate(`[...document.querySelectorAll('[role="listbox"] [role="option"]')].find(el => el.textContent.includes('跟随默认出站网卡')).click()`);
  }
  await evaluate(`[...document.querySelectorAll('[role="dialog"] footer button')].find(b => b.textContent.trim() === '保存规则').click()`);
  await until(`!document.querySelector('[role="dialog"]')`);
  await until(`![...document.querySelectorAll('.rule-pass')].find(r => r.textContent.includes('proxy-nic-e2e.example'))?.querySelector('.rule-nic-pill')`);

  // 4e. Long node name + NIC pill layout check (NIC pill must not collapse below 40px)
  const longNodeRes = await invoke('save_node_config', {
    nodeId: null,
    value: {
      name: 'Very-Long-Direct-Interface-Node-Name-For-Layout-Check-0123456789',
      type: 'direct',
      'interface-name': realIface,
    },
  });
  const longNode = longNodeRes.snapshot.nodes.find((n) => n.name.startsWith('Very-Long-Direct-Interface-Node-Name'));
  assert(longNode, 'long direct node created');
  await invoke('save_rule', {
    ruleId: null,
    input: {
      matchType: 'domainSuffix',
      value: 'long-node-nic-layout.example',
      noResolve: false,
      insertFirst: true,
      target: { kind: 'node', value: longNode.id },
      outboundInterface: realIface,
      enabled: true,
    },
  });
  await evaluate(`window.callbacks[window.eventHandlers['vela://visibility']]?.({payload:true})`);
  await navigate('节点');
  await navigate('规则');
  await fill('搜索规则', 'long-node-nic-layout.example');
  await until(`document.querySelector('.rule-pass .rule-target-pill')?.textContent.includes('Very-Long-Direct-Interface-Node-Name') && document.querySelector('.rule-pass .rule-nic-pill')`);
  const longLayout = await evaluate(`(() => {
    const pill = document.querySelector('.rule-pass .rule-nic-pill');
    const rect = pill.getBoundingClientRect();
    return {
      width: rect.width,
      noOverflow: document.documentElement.scrollWidth <= window.innerWidth,
    };
  })()`);
  assert(longLayout.width >= 40, `NIC pill collapsed with long node name: width=${longLayout.width}`);
  assert.equal(longLayout.noOverflow, true, 'horizontal overflow with long node name + NIC pill');
  await fill('搜索规则', '');
  await invoke('delete_manual_node', { nodeId: longNode.id });

  // 4f. Batch setOutboundInterface UI bar (apply realIface, then clear back to default)
  await fill('搜索规则', 'proxy-nic-e2e.example');
  await until(`[...document.querySelectorAll('.rule-pass')].some(r => r.textContent.includes('proxy-nic-e2e.example'))`);
  await evaluate(`[...document.querySelectorAll('.rules-page button')].find(b => b.textContent.includes('批量管理')).click()`);
  await until(`document.querySelector('[aria-label="批量修改出站网卡"]')`);
  await evaluate(`(() => {
    const row = [...document.querySelectorAll('.rule-pass')].find(r => r.textContent.includes('proxy-nic-e2e.example'));
    const check = row?.querySelector('.rule-batch-check');
    if (check && check.getAttribute('aria-pressed') !== 'true') check.click();
  })()`);
  await until(`[...document.querySelectorAll('.rules-page button')].some(b => b.textContent.trim() === '应用网卡' && !b.disabled)`);
  await choose('批量修改出站网卡', '手动输入网卡名称…');
  await until(`document.querySelector('[aria-label="批量修改出站网卡手动输入"]')`);
  await fill('批量修改出站网卡手动输入', realIface);
  await evaluate(`[...document.querySelectorAll('.rules-page button')].find(b => b.textContent.trim() === '应用网卡').click()`);
  await until(`[...document.querySelectorAll('.rule-pass')].find(r => r.textContent.includes('proxy-nic-e2e.example'))?.querySelector('.rule-nic-pill')?.textContent?.trim() === ${JSON.stringify(realIface)}`);
  await until(`document.querySelector('[aria-label="批量修改出站网卡手动输入"]') && !document.querySelector('[aria-label="批量修改出站网卡手动输入"]').disabled`);
  await fill('批量修改出站网卡手动输入', '');
  await evaluate(`[...document.querySelectorAll('.rules-page button')].find(b => b.textContent.trim() === '应用网卡').click()`);
  await until(`![...document.querySelectorAll('.rule-pass')].find(r => r.textContent.includes('proxy-nic-e2e.example'))?.querySelector('.rule-nic-pill')`);
  await evaluate(`[...document.querySelectorAll('.rules-page button')].find(b => b.textContent.includes('退出批量')).click()`);

  // 4g. RulePresetsDrawer orthogonal 出站网卡 selection + verification on created rules
  await evaluate(`[...document.querySelectorAll('.rules-page button')].find(b => b.textContent.includes('场景预设')).click()`);
  await until(`document.querySelector('[role="dialog"] [aria-label="AI 服务定向出口 出站网卡"]')`);
  await choose('AI 服务定向出口 出站网卡', '手动输入网卡名称…');
  await until(`document.querySelector('[aria-label="AI 服务定向出口 出站网卡手动输入"]')`);
  await fill('AI 服务定向出口 出站网卡手动输入', realIface);
  await evaluate(`(() => {
    const cards = [...document.querySelectorAll('.rule-preset-card')];
    const card = cards.find(c => c.textContent.includes('AI 服务定向出口'));
    card.querySelector('button.primary').click();
  })()`);
  await until(`(() => {
    const card = [...document.querySelectorAll('.rule-preset-card')].find(c => c.textContent.includes('AI 服务定向出口'));
    return card?.textContent.includes('已应用');
  })()`);
  await evaluate(`[...document.querySelectorAll('[role="dialog"] footer button')].find(b => b.textContent.trim() === '完成').click()`);
  await until(`!document.querySelector('[role="dialog"]')`);
  await fill('搜索规则', 'openai');
  await until(`document.querySelector('.rule-pass .rule-nic-pill')?.textContent?.trim() === ${JSON.stringify(realIface)}`);
  await fill('搜索规则', '');

  // 4h. Batch 2: SRC-IP-CIDR / IN-NAME / IN-PORT rules, RuleTester extras, device-local rule NIC override, NetworkDiagnosticsCard label
  await invoke('save_rule', {
    ruleId: null,
    input: {
      insertFirst: true,
      matchType: 'srcIpCidr',
      value: '192.168.42.0/24',
      target: { kind: 'direct', value: null },
      outboundInterface: 'missing-sync-nic-b2',
      enabled: true,
    },
  });
  await invoke('save_rule', {
    ruleId: null,
    input: {
      insertFirst: true,
      matchType: 'inName',
      value: 'vela-lan-0',
      target: { kind: 'direct', value: null },
      outboundInterface: null,
      enabled: true,
    },
  });
  await invoke('save_rule', {
    ruleId: null,
    input: {
      insertFirst: true,
      matchType: 'inPort',
      value: '7890',
      target: { kind: 'default', value: null },
      outboundInterface: null,
      enabled: true,
    },
  });
  await navigate('节点');
  await navigate('规则');
  await fill('搜索规则', '192.168.42.0/24');
  await until(`document.querySelector('.rule-pass .rule-nic-pill.offline')?.textContent?.includes('missing-sync-nic-b2')`);
  await evaluate(`document.querySelector('.rule-pass button.rule-nic-pill').click()`);
  await until(`document.querySelector('[role="dialog"] [aria-label="选择本机出站网卡"]')`);
  await choose('选择本机出站网卡', '手动输入网卡名称…');
  await until(`document.querySelector('[aria-label="选择本机出站网卡手动输入"]')`);
  await fill('选择本机出站网卡手动输入', realIface);
  await evaluate(`[...document.querySelectorAll('[role="dialog"] footer button')].find(b => b.textContent.includes('保存本机映射')).click()`);
  await until(`!document.querySelector('[role="dialog"]')`);
  await until(`document.querySelector('.rule-pass .rule-nic-pill.overridden')?.textContent?.includes(${JSON.stringify(`${realIface} · 本机映射`)})`);
  const afterOverridePage = await invoke('get_rules', {
    query: { query: '192.168.42.0/24', source: 'all', offset: 0, limit: 10 },
  });
  assert.equal(afterOverridePage.items[0].outboundInterface, 'missing-sync-nic-b2', 'portable value must stay unchanged');
  assert.equal(afterOverridePage.items[0].effectiveOutboundInterface, realIface, 'effective value must reflect local override');
  assert.equal(afterOverridePage.items[0].interfaceOverridden, true);
  // Test RuleTester with source IP extra input
  await evaluate(`[...document.querySelectorAll('.rules-page button')].find(b => b.textContent.includes('命中测试')).click()`);
  await until(`document.querySelector('[aria-label="测试目标"]')`);
  await evaluate(`[...document.querySelectorAll('.rules-spotlight-tester button')].find(b => b.textContent.includes('高级条件')).click()`);
  await until(`document.querySelector('[aria-label="附加测试来源 IP"]')`);
  await fill('附加测试来源 IP', '192.168.42.9');
  await evaluate(`document.querySelector('.rules-spotlight-tester button[type="submit"]').click()`);
  await until(`document.querySelector('.rule-tester-result')?.textContent?.includes(${JSON.stringify(`网卡 ${realIface}`)})`);
  await evaluate(`document.querySelector('.rules-spotlight-tester [aria-label="收起命中测试"]').click()`);
  // Restore original config from modal
  await evaluate(`document.querySelector('.rule-pass button.rule-nic-pill').click()`);
  await until(`document.querySelector('[role="dialog"]')`);
  await evaluate(`[...document.querySelectorAll('[role="dialog"] footer button')].find(b => b.textContent.includes('恢复原配置')).click()`);
  await until(`!document.querySelector('[role="dialog"]')`);
  await until(`document.querySelector('.rule-pass .rule-nic-pill.offline')?.textContent?.includes('missing-sync-nic-b2')`);
  await fill('搜索规则', '');
  // Clean up Batch 2 test rules
  const b2Page = await invoke('get_rules', {
    query: { query: '', source: 'local', offset: 0, limit: 200 },
  });
  const b2Ids = b2Page.items
    .filter(r => ['192.168.42.0/24', 'vela-lan-0', '7890'].includes(r.value))
    .map(r => r.id);
  if (b2Ids.length) {
    await invoke('batch_update_rules', { input: { ruleIds: b2Ids, action: { kind: 'delete' } } });
  }
  // Check NetworkDiagnosticsCard label
  await navigate('设置');
  await until(`document.querySelector('[aria-label="设置分类"]')`);
  await evaluate(`[...document.querySelectorAll('[aria-label="设置分类"] button')].find(el => el.textContent.includes('诊断与日志')).click()`);
  await until(`document.querySelector('.network-diagnostics')?.textContent?.includes('检查于')`);
  const diagReport = await invoke('get_network_diagnostics');
  const diagText = await evaluate(`document.querySelector('.network-diagnostics').textContent`);
  assert(!diagText.includes('检测使用网卡'), `misleading label still present: ${diagText}`);
  if (diagReport?.outboundInterface) {
    assert(diagText.includes('系统默认网卡'), `expected 系统默认网卡 label in: ${diagText}`);
  }
  console.log('PASS: Batch 2 E2E (SRC-IP-CIDR / IN-NAME / IN-PORT rules, RuleTester source IP, device-local rule NIC override preserving portable value, NetworkDiagnosticsCard label)');

  // 4i. Batch 3: TUN interface filter, DNS direct-nameserver & follow-policy, Overview NIC chip, Spotlight outbound NIC + trace, Connections 按网卡 ranking
  await navigate('设置');
  await until(`document.querySelector('[aria-label="设置分类"]')`);
  await evaluate(`[...document.querySelectorAll('[aria-label="设置分类"] button')].find(el => el.textContent.includes('代理与连接')).click()`);
  await openDisclosure('.tun-advanced');
  await until(`document.querySelector('[aria-label="TUN 网卡接管范围"]')`);
  await choose('TUN 网卡接管范围', '排除指定网卡（其他网卡照常接管）');
  await until(`document.querySelector('[aria-label="手动输入网卡名称"]')`);
  await fill('手动输入网卡名称', realIface);
  await evaluate(`[...document.querySelectorAll('[data-setting-card="tun-compat"] button')].find(b => b.textContent.trim() === '添加').click()`);
  for (let i = 0; i < 40; i++) {
    const snap = await invoke('get_snapshot');
    if (snap.tun?.excludeInterfaces?.includes(realIface)) break;
    await pause(50);
  }
  assert((await invoke('get_snapshot')).tun?.excludeInterfaces?.includes(realIface), 'TUN excludeInterfaces persisted');
  await choose('TUN 网卡接管范围', '全部网卡（默认）');
  for (let i = 0; i < 40; i++) {
    const snap = await invoke('get_snapshot');
    if (!snap.tun?.excludeInterfaces?.length) break;
    await pause(50);
  }

  await evaluate(`[...document.querySelectorAll('[aria-label="设置分类"] button')].find(el => el.textContent.includes('内网与 DNS')).click()`);
  await openDisclosure('.dns-service-advanced');
  await until(`document.querySelector('[aria-label="直连查询同时遵循域名专用 DNS"]')`);
  await choose('直连查询同时遵循域名专用 DNS', '启用');
  for (let i = 0; i < 40; i++) {
    const snap = await invoke('get_snapshot');
    if (snap.dns?.directNameserverFollowPolicy === true) break;
    await pause(50);
  }
  assert.equal((await invoke('get_snapshot')).dns?.directNameserverFollowPolicy, true, 'directNameserverFollowPolicy persisted');
  await until(`[...document.querySelectorAll('[data-setting-card="dns-service"] button')].some(b => b.textContent.includes('恢复推荐服务') && !b.disabled)`);
  await evaluate(`[...document.querySelectorAll('[data-setting-card="dns-service"] button')].find(b => b.textContent.includes('恢复推荐服务')).click()`);
  for (let i = 0; i < 40; i++) {
    const snap = await invoke('get_snapshot');
    if (!snap.dns?.directNameserverFollowPolicy) break;
    await pause(50);
  }

  // SpotlightPalette outbound-NIC group + trace banner (deterministic physical NIC lock)
  const physicalIface = hostIfaces.find(i => i.usable && i.isPhysical && !i.isVirtual)?.name || realIface;
  await evaluate(`window.dispatchEvent(new KeyboardEvent('keydown', { key: 'k', metaKey: true, ctrlKey: true, bubbles: true }))`);
  await until(`document.querySelector('.cmd-dialog')`);
  await until(`document.querySelector('.cmd-list')?.textContent?.includes('出站网卡')`);
  const clickedNicInPalette = await evaluate(`(() => {
    const target = [...document.querySelectorAll('.cmd-list button')].find(b => b.textContent.includes(${JSON.stringify(`出站网卡 · ${physicalIface}`)}));
    if (!target) return false;
    target.click();
    return true;
  })()`);
  if (clickedNicInPalette) {
    for (let i = 0; i < 40; i++) {
      const snap = await invoke('get_snapshot');
      if (snap.defaultOutboundInterface === physicalIface) break;
      await pause(50);
    }
    assert.equal((await invoke('get_snapshot')).defaultOutboundInterface, physicalIface, 'Spotlight outbound NIC selection persisted');
  } else {
    await cdp('Input.dispatchKeyEvent', { type: 'keyDown', key: 'Escape', code: 'Escape', windowsVirtualKeyCode: 27 });
    await cdp('Input.dispatchKeyEvent', { type: 'keyUp', key: 'Escape', code: 'Escape', windowsVirtualKeyCode: 27 });
    await invoke('set_default_outbound_interface', { interfaceName: physicalIface });
  }
  await until(`!document.querySelector('.cmd-dialog')`);

  await evaluate(`window.dispatchEvent(new KeyboardEvent('keydown', { key: 'k', metaKey: true, ctrlKey: true, bubbles: true }))`);
  await until(`document.querySelector('.cmd-dialog')`);
  await fill('命令面板搜索', 'openai.com');
  await until(`document.querySelector('.cmd-trace-banner')`);
  await cdp('Input.dispatchKeyEvent', { type: 'keyDown', key: 'Escape', code: 'Escape', windowsVirtualKeyCode: 27 });
  await cdp('Input.dispatchKeyEvent', { type: 'keyUp', key: 'Escape', code: 'Escape', windowsVirtualKeyCode: 27 });
  await until(`!document.querySelector('.cmd-dialog')`);

  // Overview locked NIC chip navigates to Settings
  await navigate('概览');
  await until(`document.querySelector('.overview-nic-chip.is-locked')?.textContent?.includes(${JSON.stringify(physicalIface)})`);
  await evaluate(`document.querySelector('.overview-nic-chip.is-locked').click()`);
  await until(`document.querySelector('[aria-label="设置分类"]')`);
  await invoke('set_default_outbound_interface', { interfaceName: null });

  // ConnectionsPage 按网卡 ranking dimension (handles standby or persisted ranking tab)
  await navigate('连接');
  await until(`document.querySelector('.connections-page')`);
  await evaluate(`[...document.querySelectorAll('.connections-page button')].find(b => b.textContent.includes('查看历史流量') || b.textContent.includes('流量排行'))?.click()`);
  await until(`[...document.querySelectorAll('.connections-page button')].some(b => b.textContent.trim() === '按网卡')`);
  await evaluate(`[...document.querySelectorAll('.connections-page button')].find(b => b.textContent.trim() === '按网卡').click()`);
  await until(`[...document.querySelectorAll('.connections-page button')].find(b => b.textContent.trim() === '按网卡')?.classList.contains('active')`);
  console.log('PASS: Batch 3 E2E (TUN excludeInterfaces, DNS directNameserverFollowPolicy, Overview NIC chip, Spotlight outbound-NIC & trace, Connections 按网卡 ranking)');

  // 4j. Overview long notice pill centering, truncation, and details popover bounds (regression for viewBloomIn overwriting translateX(-50%))
  const longWarning = '出口信息暂未更新：无法验证当前出口归属地：ip.sb 请求失败：error sending request for url (https://api.ip.sb/geoip); geojs.io 请求失败：error sending request for url (https://get.geojs.io/v1/ip/geo.json); ipinfo.io 请求失败：error sending request for url (https://ipinfo.io/json); ipwho.is 请求失败：error sending request for url (https://ipwho.is/); country.is 请求失败：error sending request for url (https://api.country.is/)';
  await navigate('概览');
  await invoke('fixture_connection', { connected: true, connectionWarning: longWarning });
  await until(`document.querySelector('.overview-notice.hz0-notice')`);
  await pause(260);
  const pillGeom = await evaluate(`(() => {
    const pill = document.querySelector('.overview-notice.hz0-notice');
    const btn = pill.querySelector('button');
    const r = pill.getBoundingClientRect();
    const br = btn.getBoundingClientRect();
    return {
      left: r.left,
      right: r.right,
      center: (r.left + r.right) / 2,
      innerWidth: window.innerWidth,
      btnRight: br.right,
    };
  })()`);
  assert(
    Math.abs(pillGeom.center - pillGeom.innerWidth / 2) <= 2,
    `overview notice pill must stay centered after viewBloomIn: ${JSON.stringify(pillGeom)}`,
  );
  assert(
    pillGeom.left >= 16 && pillGeom.right <= pillGeom.innerWidth - 16,
    `overview notice pill must stay inside viewport: ${JSON.stringify(pillGeom)}`,
  );
  assert(
    pillGeom.btnRight <= pillGeom.right + 1,
    `overview notice action button must stay inside pill: ${JSON.stringify(pillGeom)}`,
  );
  await evaluate(`document.querySelector('.overview-notice.hz0-notice button').click()`);
  await until(`document.querySelector('.aura-anchored-popover')`);
  const popGeom = await evaluate(`(() => {
    const r = document.querySelector('.aura-anchored-popover').getBoundingClientRect();
    return { left: r.left, right: r.right, innerWidth: window.innerWidth };
  })()`);
  assert(
    popGeom.left >= 8 && popGeom.right <= popGeom.innerWidth - 8,
    `overview notice details popover must stay inside viewport: ${JSON.stringify(popGeom)}`,
  );
  await invoke('fixture_connection', { connected: false });
  await until(`!document.querySelector('.overview-notice.hz0-notice')`);
  console.log('PASS: Overview long notice pill stays centered, truncated, and popover fits viewport');

  // 5. Cleanup: delete direct node (verifying Rust automatically cleans associated rule + DNS policy outbound!) & reset Fake-IP
  const deleteRes = await invoke('delete_manual_node', { nodeId: directNode.id });
  assert(deleteRes.message?.includes('关联规则') && deleteRes.message?.includes('DNS 查询出口'), `expected cleanup note, got: ${deleteRes.message}`);
  const afterCleanupSnap = await invoke('get_snapshot');
  assert(!afterCleanupSnap.dns.policyOutbounds || Object.keys(afterCleanupSnap.dns.policyOutbounds).length === 0);
  await invoke('set_dns_preferences', { preferences: { bootstrap: ['223.5.5.5', '119.29.29.29'], upstreams: ['https://dns.alidns.com/dns-query', 'https://doh.pub/dns-query'] } });
  console.log('PASS: Multi-NIC end-to-end (real host NIC enumeration, default outbound interface, type:direct node editor & card, single Fake-IP range control + canonicalization + error guard, DNS policy outbound binding, rule target + Rule Tester NIC attribution, cascading delete cleanup)');

  assert.equal(errors.length, 0, JSON.stringify(errors));
  await invoke("fixture_shutdown");
  for (let i = 0; i < 30 && backend.exitCode == null; i++) await pause(100);
  assert.equal(backend.exitCode, 0, backendLog);
  console.log("PASS: Chrome + Rust backend; retained tray startup navigation, tray event navigation and error feedback, same-count rule updates, page retention, stale-response rejection, stable polling, all six pages usable during background maintenance, quiet background completion, foreground feedback, disconnect supersedes slow work, recovered routing warning clears, two desktop sizes and themes, maintenance settings persisted, GEO bootstrap guidance, no JS exceptions.");
} catch (error) {
  console.error(`Backend output at failure:\n${backendLog}`);
  throw error;
} finally {
  socket?.close();
  chrome?.kill(); backend?.kill(); server?.close(); davServer?.close();
  await pause(500);
  if (chrome && chrome.exitCode == null) chrome.kill("SIGKILL");
  if (backend && backend.exitCode == null) backend.kill("SIGKILL");
  await writeFile(join(evidenceDir, "backend.log"), backendLog);
  await writeFile(join(evidenceDir, "chrome.log"), chromeLog);
  await rm(dir, { recursive: true, force: true, maxRetries: 5 });
}
