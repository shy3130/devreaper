// Build a self-contained local marketplace. Installing it is a separate Codex
// operation so packaging never edits the user's plugin list or agent settings.
import { execFileSync } from 'node:child_process';
import { chmodSync, copyFileSync, mkdirSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('../', import.meta.url));
const binary = process.platform === 'win32' ? 'devreaper.exe' : 'devreaper';
const [destination, source = join(root, 'target', 'release', binary)] = process.argv.slice(2);
if (!destination) throw new Error('Usage: node scripts/package-codex-panel.mjs <new-directory> [devreaper-binary]');
const cli = resolve(source);
const version = execFileSync(cli, ['--version'], { encoding: 'utf8' }).trim().split(' ')[1];
if (!execFileSync(cli, ['mcp', '--help'], { encoding: 'utf8' }).includes('--panel')) {
  throw new Error('Build DevReaper with Codex panel support first.');
}

const catalog = resolve(destination);
const plugin = join(catalog, 'plugins', 'devreaper');
const write = (path, data) => writeFileSync(path, JSON.stringify(data, null, 2) + '\n', { flag: 'wx' });
mkdirSync(dirname(catalog), { recursive: true });
mkdirSync(catalog, { mode: 0o700 });
mkdirSync(join(catalog, '.agents', 'plugins'), { recursive: true });
mkdirSync(join(plugin, 'assets'), { recursive: true });
mkdirSync(join(plugin, 'bin'));
copyFileSync(join(root, 'assets', 'logo.svg'), join(plugin, 'assets', 'logo.svg'));
copyFileSync(join(root, 'LICENSE'), join(plugin, 'LICENSE'));
copyFileSync(cli, join(plugin, 'bin', binary));
chmodSync(join(plugin, 'bin', binary), 0o755);

write(join(plugin, 'plugin.json'), {
  $schema: 'https://agent-plugins.org/schemas/1.0.0/plugin.schema.json',
  name: 'devreaper', version,
  description: '在 Codex 中查看本机项目、监听端口和磁盘用量。Open the local DevReaper dashboard in Codex.',
  license: 'AGPL-3.0-only',
  repository: 'https://github.com/shy3130/devreaper',
  extensions: {
    'com.openai': {
      requires_local_executor: true,
      interface: {
        displayName: 'DevReaper',
        shortDescription: '项目空间与监听端口 · Projects and ports',
        longDescription: '从侧栏或会话面板打开 DevReaper，查看本机端口和磁盘占用，管理开发环境与隔离仓。Inspect ports and disk usage and manage local environments and quarantine.',
        developerName: 'DevReaper', category: 'Productivity', capabilities: ['Read', 'Write'],
        brandColor: '#0F817C', logo: './assets/logo.svg', composerIcon: './assets/logo.svg',
      },
    },
  },
});
write(join(plugin, 'mcp.json'), {
  $schema: 'https://agent-plugins.org/schemas/1.0.0/mcp.schema.json',
  mcpServers: {
    'devreaper-panel': { type: 'stdio', command: './bin/' + binary, args: ['mcp', '--panel'] },
  },
});
write(join(catalog, '.agents', 'plugins', 'marketplace.json'), {
  name: 'devreaper-local',
  interface: { displayName: 'DevReaper' },
  plugins: [{
    name: 'devreaper', source: { source: 'local', path: './plugins/devreaper' },
    policy: { installation: 'AVAILABLE', authentication: 'ON_INSTALL' },
    category: 'Productivity',
  }],
});
console.log(catalog);
