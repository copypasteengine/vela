// Actual Chrome + production React bundle + production Rust backend methods.
// Only the IPC transport and system window/event APIs are adapted for the browser.
import assert from "node:assert/strict";
import { createServer } from "node:http";
import { readFile, writeFile, mkdtemp, mkdir, rm } from "node:fs/promises";
import { join, extname, resolve } from "node:path";
import { tmpdir } from "node:os";
import { spawn, spawnSync } from "node:child_process";

const root = resolve(import.meta.dirname, "..");
const evidenceDir = process.env.PINROUTE_AUDIT_EVIDENCE_DIR || join(root, "docs/audit-evidence");
await mkdir(evidenceDir, { recursive: true });
const dir = await mkdtemp(join(tmpdir(), "pinroute-audit-browser-"));
const pause = (ms) => new Promise((done) => setTimeout(done, ms));
const chromePath = process.env.PINROUTE_TEST_CHROME || (process.platform === "darwin"
  ? "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" : "google-chrome");
let backend, chrome, socket, server, backendPort;
let backendLog = "";
try {
  const build = spawnSync("cargo", ["test", "-p", "pinroute", "--lib", "--locked", "--offline", "--no-run", "--message-format=json"], { cwd: root, encoding: "utf8", maxBuffer: 8 * 1024 * 1024 });
  assert.equal(build.status, 0, build.stderr);
  const executable = build.stdout.split("\n").filter(Boolean).map((line) => JSON.parse(line)).find((v) => v.executable && v.target.name === "pinroute_lib")?.executable;
  assert(executable, "missing backend test executable");
  const portFile = join(dir, "backend-port");
  backend = spawn(executable, ["--exact", "test_support::browser_backend", "--ignored", "--nocapture"], {
    cwd: root, env: { ...process.env, PINROUTE_BROWSER_FIXTURE_PORT: portFile }, stdio: ["ignore", "pipe", "pipe"],
  });
  backend.stdout.on("data", (v) => { backendLog += v; });
  backend.stderr.on("data", (v) => { backendLog += v; });
  for (let i = 0; i < 100; i++) {
    try { backendPort = Number(await readFile(portFile, "utf8")); break; } catch { await pause(100); }
    assert(backend.exitCode == null, backendLog);
  }
  assert(backendPort, backendLog || "backend did not start");
  const invoke = async (command, args = {}) => (await fetch(`http://127.0.0.1:${backendPort}`, {
    method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ command, args }),
  })).json();
  server = createServer(async (req, res) => {
    const pathname = new URL(req.url, "http://localhost").pathname;
    try {
      const file = join(root, "dist", pathname === "/" ? "index.html" : pathname);
      res.setHeader("Content-Type", { ".html": "text/html", ".js": "application/javascript", ".css": "text/css" }[extname(file)] || "application/octet-stream");
      res.end(await readFile(file));
    } catch { res.writeHead(404).end(); }
  });
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  const profile = join(dir, "chrome");
  chrome = spawn(chromePath, ["--headless=new", "--disable-gpu", "--no-first-run", "--no-default-browser-check", `--user-data-dir=${profile}`, "--remote-debugging-port=0", "about:blank"], { stdio: "ignore" });
  let port;
  for (let i = 0; i < 100; i++) {
    try { port = (await readFile(join(profile, "DevToolsActivePort"), "utf8")).split("\n")[0]; break; } catch { await pause(100); }
  }
  assert(port, "Chrome did not start");
  const targets = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
  socket = new WebSocket(targets.find((v) => v.type === "page").webSocketDebuggerUrl);
  await new Promise((done) => socket.addEventListener("open", done, { once: true }));
  let serial = 0;
  const pending = new Map(), errors = [];
  socket.addEventListener("message", (message) => {
    const event = JSON.parse(String(message.data));
    if (event.method === "Runtime.exceptionThrown") errors.push(event.params.exceptionDetails);
    if (event.id) {
      const task = pending.get(event.id); pending.delete(event.id);
      event.error ? task.reject(event.error) : task.resolve(event.result);
    }
  });
  const cdp = (method, params = {}) => new Promise((resolve, reject) => {
    const id = ++serial; pending.set(id, { resolve, reject }); socket.send(JSON.stringify({ id, method, params }));
  });
  const evaluate = async (expression) => {
    const value = await cdp("Runtime.evaluate", { expression, returnByValue: true, awaitPromise: true });
    assert(!value.exceptionDetails, JSON.stringify(value.exceptionDetails));
    return value.result.value;
  };
  const until = async (expression) => {
    for (let i = 0; i < 120; i++) { if (await evaluate(`Boolean(${expression})`)) return; await pause(100); }
    throw new Error(`Timed out: ${expression}`);
  };
  await cdp("Runtime.enable"); await cdp("Page.enable");
  await cdp("Emulation.setDeviceMetricsOverride", { width: 1200, height: 780, deviceScaleFactor: 1, mobile: false });
  await cdp("Page.addScriptToEvaluateOnNewDocument", { source: `
    window.ruleCalls = 0;
    window.callbacks = {}; window.callbackId = 0;
    window.eventHandlers = {};
    window.pendingTrayNotice = { id: 1, page: 'nodes', message: '托盘启动跳转已保留', error: false };
    window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener() {} };
    window.__TAURI_INTERNALS__ = {
      metadata: { currentWindow: { label: 'main' }, currentWebview: { label: 'main' } },
      transformCallback(fn) { const id = ++window.callbackId; window.callbacks[id] = fn; return id; },
      async invoke(command, args) {
        if (command === 'plugin:event|listen') { window.eventHandlers[args.event] = args.handler; return args.handler; }
        if (command === 'take_tray_notice') { const notice = window.pendingTrayNotice; window.pendingTrayNotice = null; return notice; }
        if (command.startsWith('plugin:')) return;
        const result = await (await fetch('http://127.0.0.1:${backendPort}', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ command, args }) })).json();
        if (command === 'get_rules') {
          window.ruleCalls++;
          if (window.holdNextRules) { window.holdNextRules = false; return new Promise(resolve => { window.releaseOldRules = () => resolve(result); }); }
        }
        return result;
      }
    };` });
  await cdp("Page.navigate", { url: `http://127.0.0.1:${server.address().port}` });
  await until(`document.querySelector('.command-nav-item')`);
  await until(`document.querySelector('.command-nav-item.active')?.textContent.includes('节点')`);
  await until(`document.body.textContent.includes('托盘启动跳转已保留')`);
  await evaluate(`window.pendingTrayNotice = { id: 2, page: 'rules', message: '托盘操作失败测试', error: true }; window.callbacks[window.eventHandlers['pinroute://tray']]({ event: 'pinroute://tray', payload: null, id: 1 });`);
  await until(`document.querySelector('.command-nav-item.active')?.textContent.includes('规则')`);
  await until(`document.body.textContent.includes('托盘操作失败测试')`);
  await evaluate(`[...document.querySelectorAll('.command-nav-item')].find(el => el.textContent.includes('规则')).click()`);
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
  await pause(4000);
  assert.equal(await evaluate("window.ruleCalls"), calls, "unchanged rules must not refetch on snapshot polling");
  await invoke("fixture_background_scan", { running: true });
  await until(`document.querySelector('.connect-control').textContent.includes('可先连接')`);
  assert.equal(await evaluate(`document.querySelector('.connect-control').disabled`), false, "background checks must allow connecting with verified nodes");
  await invoke("fixture_background_scan", { running: false });
  await until(`!document.querySelector('.connect-control').textContent.includes('可先连接')`);
  assert.deepEqual(errors, []);
  const screenshot = await cdp("Page.captureScreenshot", { format: "png" });
  await writeFile(join(evidenceDir, "2026-11-02-rules-fixed.png"), Buffer.from(screenshot.data, "base64"));
  await evaluate(`[...document.querySelectorAll('.command-nav-item')].find(el => el.textContent.includes('设置')).click()`);
  await until(`document.querySelector('[aria-label="设置分类"]')`);
  await evaluate(`[...document.querySelectorAll('[aria-label="设置分类"] button')].find(el => el.textContent.includes('网络与资源')).click()`);
  await until(`document.querySelector('[aria-label="自动刷新订阅"]') && document.body.textContent.includes('缺少数据库时')`);
  await evaluate(`document.querySelector('[aria-label="自动刷新订阅"]').click()`);
  await until(`document.querySelector('[aria-label="自动刷新订阅"]').getAttribute('aria-checked') === 'false'`);
  assert.equal((await invoke("get_snapshot")).maintenance.subscriptionsEnabled, false);
  await evaluate(`document.querySelector('[aria-label="自动刷新订阅"]').click()`);
  await until(`document.querySelector('[aria-label="自动刷新订阅"]').getAttribute('aria-checked') === 'true'`);
  await evaluate(`document.querySelector('[aria-label="出口复核间隔"]').click()`);
  await until(`document.querySelector('[role="option"]')`);
  await evaluate(`[...document.querySelectorAll('[role="option"]')].find(el => el.textContent.includes('每 30 分钟')).click()`);
  await until(`document.querySelector('[aria-label="出口复核间隔"]').textContent.includes('30 分钟')`);
  assert.equal((await invoke("get_snapshot")).maintenance.verificationMinutes, 30);
  assert.deepEqual(errors, []);
  const settingsScreenshot = await cdp("Page.captureScreenshot", { format: "png" });
  await writeFile(join(evidenceDir, "2026-11-02-maintenance-settings.png"), Buffer.from(settingsScreenshot.data, "base64"));
  await invoke("fixture_shutdown");
  for (let i = 0; i < 30 && backend.exitCode == null; i++) await pause(100);
  assert.equal(backend.exitCode, 0, backendLog);
  console.log("PASS: Chrome + Rust backend; retained tray startup navigation, tray event navigation and error feedback, same-count rule updates, page retention, stale-response rejection, stable polling, background checks allow connecting, maintenance settings persisted, GEO bootstrap guidance, no JS exceptions.");
} finally {
  socket?.close();
  chrome?.kill(); backend?.kill(); server?.close();
  await pause(500);
  await rm(dir, { recursive: true, force: true, maxRetries: 5 });
}
