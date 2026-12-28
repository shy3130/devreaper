// Opt-in test. The success case opens one local page in the OS default browser.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import { copyFileSync, existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { delimiter, join, resolve } from 'node:path';
import { after, before, test } from 'node:test';
import { setTimeout as delay } from 'node:timers/promises';
import { Client } from '@modelcontextprotocol/sdk/client/index.js';
import { StdioClientTransport } from '@modelcontextprotocol/sdk/client/stdio.js';
import { chromium } from 'playwright-core';

const windows = process.platform === 'win32';
const exe = windows ? 'devreaper.exe' : 'devreaper';
const binary = resolve(process.env.CARGO_TARGET_DIR || join(import.meta.dirname, '../../target'), 'debug', exe);
const launcher = windows ? 'cmd.exe' : process.platform === 'darwin' ? 'open' : 'xdg-open';
const root = mkdtempSync(join(tmpdir(), 'devreaper-browser-'));
const fixture = join(root, windows ? 'failure.exe' : 'failure');
let browser;

before(async () => {
  execFileSync('rustc', ['--edition=2024', join(import.meta.dirname, 'failed-launcher.rs'), '-o', fixture]);
  browser = await chromium.launch({ channel: 'chrome' });
});

after(async () => {
  await browser?.close();
  rmSync(root, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 });
});

async function waitFor(check, message, ms = 15_000) {
  const deadline = Date.now() + ms;
  while (!check()) {
    assert.ok(Date.now() < deadline, message);
    await delay(25);
  }
}

// A successful launcher exit alone doesn't prove a browser rendered the URL.
async function serveTarget(t) {
  const nonce = randomUUID();
  const visits = [];
  const loaded = [];
  const server = createServer(async (req, res) => {
    res.setHeader('Cache-Control', 'no-store');
    if (req.method === 'GET' && req.url === '/') {
      visits.push(req.headers['x-test-host'] || 'default');
      res.setHeader('Content-Type', 'text/html');
      res.end(`<title>DevReaper test</title><script>
        fetch('/${nonce}', { method: 'POST', body: location.href });
      </script>`);
    } else if (req.method === 'POST' && req.url === '/' + nonce) {
      let body = '';
      for await (const chunk of req) body += chunk;
      loaded.push(body);
      res.end();
    } else {
      res.writeHead(204).end();
    }
  });
  await new Promise((accept, reject) => server.on('error', reject).listen(0, '127.0.0.1', accept));
  t.after(async () => {
    if (server.listening) await server[Symbol.asyncDispose]();
  });
  const port = server.address().port;
  return { server, port, url: `http://localhost:${port}`, visits, loaded };
}

// Stand in for the MCP Apps host. The actual embedded UI and its tool calls
// come from the built server. Only a verified host request can open a new tab.
async function mountPanel(page, client, target, trace) {
  const { contents } = await client.readResource({ uri: 'ui://devreaper/monitor.html' });
  await page.exposeFunction('dispatch', async ({ method, params }) => {
    if (method === 'ui/initialize') {
      return {
        protocolVersion: params.protocolVersion, hostInfo: { name: 'Test host', version: '1' },
        hostCapabilities: { openLinks: {}, serverTools: {} }, hostContext: { locale: 'en-US' },
      };
    }
    if (method === 'ui/open-link') {
      trace.links.push(params.url);
      assert.equal(params.url, target.url);
      const tab = await page.context().newPage();
      await tab.setExtraHTTPHeaders({ 'x-test-host': 'panel' });
      await tab.goto(params.url);
      return { isError: false };
    }
    if (method !== 'tools/call') return {};
    const { name, arguments: args } = params;
    assert.ok(['get_live_state', 'get_host_scan', 'open_local_port'].includes(name), name);
    if (name === 'open_local_port') {
      assert.equal(args.pid, process.pid);
      assert.equal(args.port, target.port);
      assert.equal(args.address, '127.0.0.1');
    }
    const result = await client.callTool({ name, arguments: args });
    if (name === 'open_local_port') trace.opens.push(result.structuredContent);
    return result;
  });
  // Give the sandboxed app a normal parent origin without exposing an RPC
  // endpoint on a listening socket.
  await page.route('http://panel.test/**', route => route.fulfill({
    contentType: 'text/html', body: route.request().url().endsWith('/monitor') ? contents[0].text : '<body>',
  }));
  await page.goto('http://panel.test/');
  await page.evaluate(() => {
    const frame = document.createElement('iframe');
    frame.setAttribute('sandbox', 'allow-scripts');
    frame.style.cssText = 'width:1200px;height:680px;border:0';
    window.addEventListener('message', async ({ source, data }) => {
      if (source !== frame.contentWindow || data?.id == null) return;
      const reply = { jsonrpc: '2.0', id: data.id };
      try {
        reply.result = await window.dispatch(data);
      } catch (err) {
        reply.error = { code: -32603, message: String(err) };
      }
      source.postMessage(reply, '*');
    });
    frame.src = '/monitor';
    document.body.append(frame);
  });
  const panel = page.frameLocator('iframe');
  await panel.locator('[data-action="switch-view"][data-view="ports"]:visible').first().click();
  return panel;
}

for (const [mode, name] of Object.entries({
  native: 'Default browser renders the selected listener without host fallback',
  fallback: 'Launcher exits 7 and the panel opens the verified URL exactly once',
  stale: 'Closing the listener during launch prevents host fallback',
  timeout: 'An unconfirmed launch never opens a second browser',
})) {
  test(name, { timeout: 60_000 }, async t => {
    const dir = mkdtempSync(join(root, mode + '-'));
    const target = await serveTarget(t);
    const env = { HOME: dir };
    const release = join(dir, launcher.replace(/\.exe$/, '') + '.release');
    if (mode !== 'native') {
      copyFileSync(binary, join(dir, exe));
      copyFileSync(fixture, join(dir, launcher));
      env.PATH = dir + delimiter + process.env.PATH;
      t.after(() => writeFileSync(release, ''));
    }
    const client = new Client({ name: 'DevReaper browser test', version: '1' });
    t.after(() => client.close());
    await client.connect(new StdioClientTransport({
      command: mode === 'native' ? binary : join(dir, exe), args: ['mcp', '--panel'], env,
    }));
    const context = await browser.newContext();
    t.after(() => context.close());
    const page = await context.newPage();
    page.setDefaultTimeout(15_000);
    const trace = { opens: [], links: [] };
    const panel = await mountPanel(page, client, target, trace);
    const button = mode === 'native' ? '.port-number' : '.port-open';
    await panel.locator(`${button}[data-action="open-port"][data-port="${target.port}"][data-pid="${process.pid}"]`).click();
    if (mode !== 'native') {
      const file = join(dir, launcher.replace(/\.exe$/, '') + '.args');
      await waitFor(() => existsSync(file), 'The isolated launcher was not invoked');
      await client.ping();
      assert.deepEqual(trace.opens, [], 'The launcher blocked the MCP request loop');
      const args = readFileSync(file, 'utf8').split('\n');
      assert.deepEqual(args, windows ? ['/D', '/C', 'start', '', target.url] : [target.url]);
      if (mode === 'stale') await target.server[Symbol.asyncDispose]();
      if (mode !== 'timeout') writeFileSync(release, '');
    }
    const toast = panel.locator('.toast-float');
    await toast.waitFor();
    const message = await toast.innerText();
    assert.equal(trace.opens.length, 1, message);
    const [result] = trace.opens;
    assert.equal(result.ok, mode === 'native', message);
    assert.equal(result.fallback_host, mode === 'fallback' ? true : undefined, message);
    assert.deepEqual(trace.links, mode === 'fallback' ? [target.url] : [], message);
    if (mode === 'timeout' || mode === 'stale') {
      assert.match(message, mode === 'timeout' ? /timed out|超时/i : /changed|变化/i);
      assert.deepEqual(target.visits, []);
      return;
    }
    assert.equal(result.url, target.url);
    if (mode === 'fallback') assert.match(result.message, /\b7\b|0x0*7\b/);
    assert.equal(await panel.locator('.toast-float.err').count(), 0, message);
    await waitFor(() => target.loaded.length, `No browser rendered ${target.url} (${message})`, 30_000);
    assert.deepEqual(target.visits, [mode === 'native' ? 'default' : 'panel']);
    assert.deepEqual(target.loaded, [target.url + '/']);
  });
}
