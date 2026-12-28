// Minimal precision 1.6px-stroke inline SVG icons (zero external dependencies)

function svg(body: string, size = 14, cls = 'ic'): string {
  return `<svg class="${cls}" width="${size}" height="${size}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${body}</svg>`;
}

export const icons = {
  // DevReaper M1 "Folded Terminal Scythe" brand mark (continuous-curvature obsidian squircle + sculpted >_ crescent ribbon)
  logo: (id = 'brand') => `<svg viewBox="6 6 244 244" fill="none" aria-hidden="true">
    <defs>
      <linearGradient id="dr-bg-${id}" x1="32" y1="8" x2="224" y2="248" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stop-color="#232327"/>
        <stop offset="100%" stop-color="#101013"/>
      </linearGradient>
      <radialGradient id="dr-glow-${id}" cx="152" cy="92" r="118" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stop-color="rgba(251, 146, 60, 0.14)"/>
        <stop offset="100%" stop-color="rgba(0, 0, 0, 0)"/>
      </radialGradient>
      <linearGradient id="dr-rim-${id}" x1="128" y1="8" x2="128" y2="248" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stop-color="rgba(255, 255, 255, 0.24)"/>
        <stop offset="100%" stop-color="rgba(255, 255, 255, 0.10)"/>
      </linearGradient>
      <linearGradient id="dr-pri-${id}" x1="60" y1="48" x2="196" y2="208" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stop-color="#ffffff"/>
        <stop offset="100%" stop-color="#d6d6dc"/>
      </linearGradient>
      <linearGradient id="dr-acc-${id}" x1="134" y1="180" x2="178" y2="202" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stop-color="#fbbf24"/>
        <stop offset="100%" stop-color="#ea580c"/>
      </linearGradient>
    </defs>
    <path d="M 72 8 H 184 C 228 8 248 28 248 72 V 184 C 248 228 228 248 184 248 H 72 C 28 248 8 228 8 184 V 72 C 8 28 28 8 72 8 Z" fill="url(#dr-bg-${id})"/>
    <path d="M 72 8 H 184 C 228 8 248 28 248 72 V 184 C 248 228 228 248 184 248 H 72 C 28 248 8 228 8 184 V 72 C 8 28 28 8 72 8 Z" fill="url(#dr-glow-${id})"/>
    <path d="M 72 9.5 H 184 C 226.8 9.5 246.5 29.2 246.5 72 V 184 C 246.5 226.8 226.8 246.5 184 246.5 H 72 C 29.2 246.5 9.5 226.8 9.5 184 V 72 C 9.5 29.2 29.2 9.5 72 9.5 Z" stroke="url(#dr-rim-${id})" stroke-width="2.5"/>
    <path d="M 66 184 L 114 136 C 118 132 118 128 114 124 L 78 88 C 71 81 72 72 81 67 C 116 48 168 52 198 86 C 202 90 199 95 194 93 C 164 80 131 80 107 96 L 140 129 C 146 135 146 144 140 150 L 88 202 C 83 207 76 207 71 202 L 65 196 C 61 192 61 188 66 184 Z" fill="url(#dr-pri-${id})"/>
    <rect x="134" y="182" width="44" height="20" rx="10" fill="url(#dr-acc-${id})"/>
  </svg>`,

  overview: (s = 14) =>
    svg(
      `<rect x="3" y="3" width="7.5" height="7.5" rx="1.6"/><rect x="13.5" y="3" width="7.5" height="7.5" rx="1.6"/><rect x="3" y="13.5" width="7.5" height="7.5" rx="1.6"/><rect x="13.5" y="13.5" width="7.5" height="7.5" rx="1.6"/>`,
      s,
    ),
  folder: (s = 14) =>
    svg(
      `<path d="M3 7a2 2 0 0 1 2-2h4.2l2 2H19a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>`,
      s,
    ),
  folderOpen: (s = 14) =>
    svg(
      `<path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v1H3z"/><path d="M3 10h18l-1.5 8a2 2 0 0 1-2 1.6H6.5a2 2 0 0 1-2-1.6z"/>`,
      s,
    ),
  file: (s = 14) => svg(
    `<path d="M14 3H6a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V9z"/><path d="M14 3v6h6M8 13h8M8 17h5"/>`, s,
  ),
  box: (s = 14) =>
    svg(
      `<path d="M21 8a2 2 0 0 0-1-1.73l-7-4a2 2 0 0 0-2 0l-7 4A2 2 0 0 0 3 8v8a2 2 0 0 0 1 1.73l7 4a2 2 0 0 0 2 0l7-4A2 2 0 0 0 21 16z"/><path d="M3.3 7l8.7 5 8.7-5"/><path d="M12 22V12"/>`,
      s,
    ),
  layers: (s = 14) =>
    svg(
      `<polygon points="12 2 2 7 12 12 22 7 12 2"/><polyline points="2 12 12 17 22 12"/><polyline points="2 17 12 22 22 17"/>`,
      s,
    ),
  ports: (s = 14) => svg(
    `<rect x="2.5" y="4" width="19" height="16" rx="3"/><path d="M7 8h10v6h-3v2h-4v-2H7zM10 8v2m4-2v2"/>`, s,
  ),
  worktree: (s = 14) => svg(
    `<circle cx="6" cy="6" r="2.5"/><circle cx="18" cy="6" r="2.5"/><circle cx="6" cy="18" r="2.5"/><path d="M6 8.5v7M18 8.5c0 4-3 5.5-12 5.5"/>`, s,
  ),
  heavyStorage: (s = 14) => svg(
    `<ellipse cx="12" cy="5.5" rx="8" ry="3"/><path d="M4 5.5v6.5c0 1.66 3.58 3 8 3s8-1.34 8-3V5.5"/><path d="M4 12v6.5c0 1.66 3.58 3 8 3s8-1.34 8-3V12"/>`, s,
  ),
  external: (s = 14) => svg(
    `<path d="M9 5H5a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-4M14 3h7v7M11 13 21 3"/>`, s,
  ),
  terminal: (s = 14) =>
    svg(`<polyline points="4 17 10 11 4 5"/><line x1="12" y1="19" x2="20" y2="19"/>`, s),
  agent: (s = 14) =>
    svg(
      `<rect x="4" y="7" width="16" height="13" rx="4"/><path d="M12 7V3H9M2 12v3m20-3v3M9 12v3m6-3v3"/>`,
      s,
    ),
  vault: (s = 14) =>
    svg(
      `<rect x="3" y="4" width="18" height="16" rx="2.5"/><path d="M3 10h18"/><path d="M9.5 15h5"/>`,
      s,
    ),
  archive: (s = 14) =>
    svg(
      `<rect x="2" y="4" width="20" height="5" rx="1.5"/><path d="M4 9v9a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V9"/><line x1="10" y1="13" x2="14" y2="13"/>`,
      s,
    ),
  disk: (s = 14) =>
    svg(
      `<rect x="3" y="5" width="18" height="14" rx="2"/><path d="M3 13h18"/><circle cx="7.5" cy="16" r="0.8" fill="currentColor"/><circle cx="11" cy="16" r="0.8" fill="currentColor"/>`,
      s,
    ),
  clock: (s = 14) =>
    svg(`<circle cx="12" cy="12" r="9"/><polyline points="12 7 12 12 15.5 14"/>`, s),
  trash: (s = 14) =>
    svg(
      `<polyline points="3 6 5 6 21 6"/><path d="M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2"/><path d="M19 6l-1 14a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2L5 6"/>`,
      s,
    ),
  clean: (s = 14) =>
    svg(
      `<path d="M12 2.5v6.5"/><path d="M5.5 9h13a1.5 1.5 0 0 1 1.5 1.5V12a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1v-1.5A1.5 1.5 0 0 1 5.5 9z"/><path d="M6 13l-1.5 7.2a1 1 0 0 0 1 1.3h13a1 1 0 0 0 1-1.3L18 13"/><path d="M9.5 21.5v-4"/><path d="M14.5 21.5v-4"/>`,
      s,
    ),
  shield: (s = 14) =>
    svg(`<path d="M12 3l7 3v5c0 5-3.3 8.8-7 10-3.7-1.2-7-5-7-10V6l7-3z"/>`, s),
  shieldCheck: (s = 14) =>
    svg(
      `<path d="M12 3l7 3v5c0 5-3.3 8.8-7 10-3.7-1.2-7-5-7-10V6l7-3z"/><polyline points="9 12 11.2 14.2 15.5 9.8"/>`,
      s,
    ),
  lock: (s = 13) =>
    svg(
      `<rect x="5" y="11" width="14" height="10" rx="2"/><path d="M8 11V7a4 4 0 0 1 8 0v4"/>`,
      s,
    ),
  undo: (s = 14) =>
    svg(`<polyline points="9 14 4 9 9 4"/><path d="M20 20v-7a4 4 0 0 0-4-4H4"/>`, s),
  refresh: (s = 14) =>
    svg(
      `<path d="M21 12a9 9 0 1 1-2.64-6.36"/><polyline points="21 3 21 9 15 9"/>`,
      s,
    ),
  search: (s = 14) =>
    svg(`<circle cx="11" cy="11" r="7"/><line x1="21" y1="21" x2="16.65" y2="16.65"/>`, s),
  copy: (s = 13) =>
    svg(
      `<rect x="9" y="9" width="12" height="12" rx="2"/><path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1"/>`,
      s,
    ),
  send: (s = 13) =>
    svg(`<line x1="22" y1="2" x2="11" y2="13"/><polygon points="22 2 15 22 11 13 2 9 22 2"/>`, s),
  check: (s = 13) => svg(`<polyline points="20 6 9 17 4 12"/>`, s),
  sun: (s = 14) =>
    svg(
      `<circle cx="12" cy="12" r="4"/><path d="M12 2v2M12 20v2M4.93 4.93l1.41 1.41M17.66 17.66l1.41 1.41M2 12h2M20 12h2M4.93 19.07l1.41-1.41M17.66 6.34l1.41-1.41"/>`,
      s,
    ),
  moon: (s = 14) =>
    svg(`<path d="M21 12.8A9 9 0 1 1 11.2 3a7 7 0 0 0 9.8 9.8z"/>`, s),
  alert: (s = 14) =>
    svg(
      `<path d="M10.3 3.9L1.8 18a2 2 0 0 0 1.7 3h17a2 2 0 0 0 1.7-3L13.7 3.9a2 2 0 0 0-3.4 0z"/><line x1="12" y1="9" x2="12" y2="13"/><line x1="12" y1="17" x2="12.01" y2="17"/>`,
      s,
    ),
  eye: (s = 14) =>
    svg(
      `<path d="M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7S2 12 2 12z"/><circle cx="12" cy="12" r="3"/>`,
      s,
    ),
  eyeOff: (s = 14) =>
    svg(
      `<path d="M17.94 17.94A10.94 10.94 0 0 1 12 19c-6.5 0-10-7-10-7a18.5 18.5 0 0 1 5.06-5.94"/><path d="M9.9 4.24A10.9 10.9 0 0 1 12 5c6.5 0 10 7 10 7a18.5 18.5 0 0 1-2.16 3.19"/><line x1="1" y1="1" x2="23" y2="23"/>`,
      s,
    ),
  x: (s = 13) => svg(`<line x1="18" y1="6" x2="6" y2="18"/><line x1="6" y1="6" x2="18" y2="18"/>`, s),
  power: (s = 14) =>
    svg(`<path d="M18.36 6.64a9 9 0 1 1-12.73 0"/><line x1="12" y1="2" x2="12" y2="12"/>`, s),
  stopCircle: (s = 16) =>
    svg(`<circle cx="12" cy="12" r="10"/><rect x="7.5" y="7.5" width="9" height="9" rx="1.5" fill="currentColor" stroke="none"/>`, s),
  chevronDown: (s = 12) => svg(`<polyline points="6 9 12 15 18 9"/>`, s),
  chevronUp: (s = 12) => svg(`<polyline points="18 15 12 9 6 15"/>`, s),
  chevronRight: (s = 12) => svg(`<polyline points="9 6 15 12 9 18"/>`, s),
  keyboard: (s = 13) =>
    svg(
      `<rect x="2" y="5" width="20" height="14" rx="2"/><line x1="6" y1="9" x2="6.01" y2="9"/><line x1="10" y1="9" x2="10.01" y2="9"/><line x1="14" y1="9" x2="14.01" y2="9"/><line x1="18" y1="9" x2="18.01" y2="9"/><line x1="7" y1="15" x2="17" y2="15"/>`,
      s,
    ),
  settings: (s = 14) =>
    svg(
      `<circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 0 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 0 1-4 0v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 0 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 0 1 0-4h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 0 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 0 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 0 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 0 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z"/>`,
      s,
    ),
};
