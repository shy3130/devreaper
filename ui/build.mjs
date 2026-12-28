import esbuild from 'esbuild';
import fs from 'node:fs';
import path from 'node:path';

const watchMode = process.argv.includes('--watch');
const outPath = path.resolve('../src/mcp/monitor.html');
const tmpPath = path.resolve('../src/mcp/.monitor.html.tmp');
const morphdomLicense = fs.readFileSync(new URL('./node_modules/morphdom/LICENSE', import.meta.url), 'utf8');

// Preserve cascade order and keep the standalone MCP page free of network requests.
const styleSheets = [
  'src/styles.css',
  'src/styles/shell.css',
  'src/styles/volumes.css',
  'src/styles/toolbar.css',
  'src/styles/session-picker.css',
  'src/styles/controls.css',
  'src/styles/grid.css',
  'src/styles/inspector.css',
  'src/styles/confirmation.css',
  'src/styles/workspace.css',
  'src/styles/settings.css',
  'src/styles/agent-integrations.css',
  'src/styles/loading.css',
  'src/styles/overview.css',
  'src/styles/scan-roots.css',
  'src/styles/rankings.css',
  'src/styles/cleanup-preview.css',
  'src/styles/overview-responsive.css',
  'src/styles/projects.css',
  'src/styles/ports.css',
  'src/styles/worktrees.css',
  'src/styles/cleanup-lists.css',
  'src/styles/management.css',
];

let building = false;
let pending = false;

async function buildOnce() {
  if (building) {
    pending = true;
    return;
  }
  building = true;
  const t0 = Date.now();
  try {
    const result = await esbuild.build({
      entryPoints: ['src/app.ts'],
      bundle: true,
      minify: !watchMode,
      format: 'esm',
      target: ['es2022'],
      banner: { js: `/*! morphdom\n${morphdomLicense}\n*/` },
      write: false,
    });

    const js = result.outputFiles[0].text;
    const css = styleSheets.map(file => fs.readFileSync(file, 'utf8')).join('');
    const template = fs.readFileSync('src/index.html', 'utf8');

    const html = template
      .replace('/*__STYLES__*/', () => css)
      .replace('/*__SCRIPT__*/', () => js.replace(/<\/script>/gi, '<\\/script>'));

    fs.mkdirSync(path.dirname(outPath), { recursive: true });
    fs.writeFileSync(tmpPath, html, 'utf8');
    fs.renameSync(tmpPath, outPath);

    const kib = (Buffer.byteLength(html) / 1024).toFixed(1);
    const ms = Date.now() - t0;
    const stamp = watchMode ? `[${new Date().toTimeString().slice(0, 8)}] ` : '';
    console.log(`${stamp}Built ${outPath} (${kib} KiB, ${ms}ms)`);
  } catch (err) {
    console.error(`[build error] ${err instanceof Error ? err.message : String(err)}`);
    if (!watchMode) process.exitCode = 1;
  } finally {
    building = false;
    if (pending) {
      pending = false;
      void buildOnce();
    }
  }
}

await buildOnce();

if (watchMode) {
  console.log('Watching ui/src/ for changes (auto-rebuilds src/mcp/monitor.html)...');
  let timer = null;
  const trigger = () => {
    if (timer) clearTimeout(timer);
    timer = setTimeout(() => {
      timer = null;
      void buildOnce();
    }, 60);
  };
  fs.watch(path.resolve('src'), { recursive: true }, (_ev, filename) => {
    if (!filename || filename.startsWith('.')) return;
    trigger();
  });
}
