import type { PortListener } from './console/types.ts';

// Keep the console's 127.0.0.1 cookie away from other services on the same host.
export function localHttpTarget(row: PortListener, allowIPv4 = true) {
  if (!Number.isInteger(row.port) || row.port < 1 || row.port > 65535) return;
  const v4 = row.addresses.find(ip => ip === '127.0.0.1' || ip === '0.0.0.0');
  if (v4 && allowIPv4) return { address: v4, url: `http://localhost:${row.port}` };
  const v6 = row.addresses.find(ip => ip === '::1' || ip === '::');
  if (v6) return { address: v6, url: `http://[::1]:${row.port}` };
}
