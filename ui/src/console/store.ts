import { projectFileStates } from '../cleanup.ts';
import { nextVisit } from '../loading.ts';
import type { summarizeSessions, SessionListing, UsageGroup } from '../sessions.ts';
import { createTransport } from '../transport.ts';
import type { HostScanView } from '../volumes.ts';
import type {
  Lang, LangPref, LiveState, PendingAction, ProjectTab, SmartCleanState, SortDir, SortField,
  StorageReportView, ViewId, WorktreeReportView,
} from './types.ts';

export const transport = createTransport();
export const visit = nextVisit();

// A single state tree per monitor. Keep timers and in-flight requests with their owners.
class ConsoleState {
  // Keep one host snapshot. All consumers, including the confirmation dialogs,
  // read only the currently selected volume's projection.
  machine: LiveState | null = null;
  inventory: HostScanView | null = null;
  previewInventory: HostScanView | null = null;
  live: LiveState | null = null;
  lastStateSig = '';
  hostScan: HostScanView | null = null;
  // Only the overview can render an expired snapshot. Actions and detail lists
  // keep reading hostScan, which stays empty until the new scan finishes.
  overviewPreview: HostScanView | null = null;
  hostScanning = false;

  worktrees: WorktreeReportView | null = null;
  worktreesLoading = false;
  worktreesError: string | null = null;

  heavyStorage: StorageReportView | null = null;
  heavyStorageLoading = false;
  heavyStorageError: string | null = null;
  heavyStorageDocker = false;

  scanRound = visit - 1;

  activeView: ViewId = transport.shell === 'mcp' ? 'sessions' : 'overview';
  smartClean: SmartCleanState | null = null;
  filterMode = 'all';
  sortField: SortField = 'size';
  sortDir: SortDir = 'desc';
  searchQuery = '';
  hideCleaned = true;

  readonly selectedProjects = new Set<string>();
  selectedAgent = '';
  sessionList: SessionListing | null = null;
  selectedConvId = '';
  usageKey = '';
  projectTab: ProjectTab = 'files';
  historyAgent = '';
  usageGroup: UsageGroup | undefined;
  usageSummary: ReturnType<typeof summarizeSessions> | undefined;
  fileState = projectFileStates(null);

  selectedKey: string | null = null;
  checkedPaths = new Set<string>();
  batchProgress: string | null = null;
  showShortcuts = false;

  agentSnippetTab: 'cli' | 'mcp' | 'codex' = 'cli';
  showAllAgents = false;
  expandedAgentId: string | null = null;
  showManualAgentConfig = false;
  showSessionThresholds = false;
  cachedSkillMarkdown: string | null = null;

  selectedDiskKey: string | null = null;
  projectRootDraft = '';
  projectRootFromFile = false;
  projectRootError = '';
  pickingRoot: 'folder' | 'file' | null = null;

  autoRefresh = true;
  pendingAction: PendingAction | null = null;
  busyKey: string | null = null;
  copiedPath: string | null = null;
  promptWasSent = false;
  toast: { text: string; isErr?: boolean; undoId?: string } | null = null;
  canSendMessage = false;

  hostLocale = '';
  configLangPref: LangPref = 'auto';
  detectedBackendLang: Lang | null = null;
  manualTheme: 'light' | 'dark' | null = null;
}

export const ui = new ConsoleState();
