import { isFallenSession, type Server, type SessionInfo, type Slot } from '@hangar/core';

export const BOOT_SNAPSHOT_KEY = 'hangar_sessions_snapshot_v1';
export const BOOT_SNAPSHOT_TTL_MS = 24 * 60 * 60 * 1000;
export const MAX_SNAPSHOT_SERVERS = 16;
export const MAX_SNAPSHOT_SESSIONS_PER_SERVER = 60;
export const MAX_SNAPSHOT_REPLY_CHARS = 160;
const MAX_FUTURE_SKEW_MS = 60_000;

export interface SnapshotStorage {
  getString(key: string): string | undefined;
  set(key: string, value: string): void;
  remove(key: string): void;
}

export interface SnapshotServer {
  id: string;
  label: string;
  baseUrl: string;
}

export interface BootSnapshot {
  /** O 1 guardava sessões da bancada como as outras: ele é descartado. */
  v: 2;
  savedAt: number;
  servers: SnapshotServer[];
  byServer: Record<string, SessionInfo[]>;
}

const VALID_STATES = new Set<string>(['working', 'idle', 'awaiting_input', 'dead']);

function sanitizeSession(session: SessionInfo): SessionInfo {
  const out: SessionInfo = {
    name: session.name,
    state: session.state,
  };
  if (session.provider !== undefined) out.provider = session.provider;
  if (session.headless !== undefined) out.headless = session.headless;
  if (session.cwd !== undefined) out.cwd = session.cwd;
  if (session.git_cwd !== undefined) out.git_cwd = session.git_cwd;
  if (session.repo !== undefined) out.repo = session.repo;
  if (session.branch !== undefined) out.branch = session.branch;
  if (session.worktree !== undefined) out.worktree = session.worktree;
  if (session.jsonl !== undefined) out.jsonl = session.jsonl;
  if (session.lifecycle_id !== undefined) out.lifecycle_id = session.lifecycle_id;
  if (session.tracked !== undefined) out.tracked = session.tracked;
  if (session.last_activity !== undefined) out.last_activity = session.last_activity;
  if (session.last_reply != null) {
    out.last_reply = session.last_reply.length > MAX_SNAPSHOT_REPLY_CHARS
      ? session.last_reply.slice(0, MAX_SNAPSHOT_REPLY_CHARS)
      : session.last_reply;
  }
  if (session.last_reply_at !== undefined) out.last_reply_at = session.last_reply_at;
  if (session.description !== undefined) out.description = session.description;
  if (session.hidden_from_list) out.hidden_from_list = true;
  if (session.awaiting_reply) out.awaiting_reply = true;
  if (session.asleep) out.asleep = true;
  if (session.auto_continue_off) out.auto_continue_off = true;
  if (session.pair_gid !== undefined) out.pair_gid = session.pair_gid;
  if (session.pair_task !== undefined) out.pair_task = session.pair_task;
  if (session.pair_peers !== undefined) out.pair_peers = session.pair_peers;
  if (session.pair_owner !== undefined) out.pair_owner = session.pair_owner;
  if (session.pair_lead !== undefined) out.pair_lead = session.pair_lead;
  if (session.linked_by !== undefined) out.linked_by = session.linked_by;
  if (session.subagent) out.subagent = true;
  if (session.opened_as) out.opened_as = session.opened_as;
  if (session.model !== undefined) out.model = session.model;
  if (session.effort !== undefined) out.effort = session.effort;
  if (session.cost_usd !== undefined) out.cost_usd = session.cost_usd;
  if (session.problema !== undefined) out.problema = session.problema;
  return out;
}

function isSnapshotSession(value: unknown): value is SessionInfo {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return false;
  const item = value as Record<string, unknown>;
  return typeof item.name === 'string' && item.name.length > 0
    && typeof item.state === 'string' && VALID_STATES.has(item.state);
}

function isSnapshotServer(value: unknown): value is SnapshotServer {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return false;
  const item = value as Record<string, unknown>;
  return typeof item.id === 'string' && item.id.length > 0
    && typeof item.label === 'string'
    && typeof item.baseUrl === 'string';
}

export function clearBootSnapshot(storage: SnapshotStorage): void {
  try {
    storage.remove(BOOT_SNAPSHOT_KEY);
  } catch {
    // Falha de escrita no cache local não afeta o funcionamento ao vivo.
  }
}

export function saveBootSnapshot(
  storage: SnapshotStorage,
  servers: Server[],
  slots: ReadonlyMap<string, Slot>,
  now = Date.now(),
): void {
  const own = servers.filter((server) => !server.invite && !server.ephemeral && !server.removed).slice(0, MAX_SNAPSHOT_SERVERS);
  const snapServers: SnapshotServer[] = [];
  const byServer: Record<string, SessionInfo[]> = {};

  for (const server of own) {
    const slot = slots.get(server.id);
    if (!slot?.sessions?.length) continue;
    const sorted = slot.sessions
      // A linha do snapshot não leva `bench_env`: a da bancada reapareceria na lista ao abrir o app.
      .filter((session) => !session.bench_env && (session.state !== 'dead' || isFallenSession(session)))
      .sort((a, b) => (b.last_activity ?? 0) - (a.last_activity ?? 0))
      .slice(0, MAX_SNAPSHOT_SESSIONS_PER_SERVER)
      .map(sanitizeSession);
    if (sorted.length === 0) continue;
    snapServers.push({ id: server.id, label: server.label, baseUrl: server.baseUrl });
    byServer[server.id] = sorted;
  }

  if (snapServers.length === 0) {
    clearBootSnapshot(storage);
    return;
  }

  const snapshot: BootSnapshot = { v: 2, savedAt: now, servers: snapServers, byServer };
  try {
    storage.set(BOOT_SNAPSHOT_KEY, JSON.stringify(snapshot));
  } catch {
    // Falha de gravação de cache é não fatal.
  }
}

export function loadBootSnapshot(storage: SnapshotStorage, now = Date.now()): BootSnapshot | null {
  let raw: string | undefined;
  try {
    raw = storage.getString(BOOT_SNAPSHOT_KEY);
  } catch {
    return null;
  }
  if (!raw) return null;

  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch {
    clearBootSnapshot(storage);
    return null;
  }

  if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) {
    clearBootSnapshot(storage);
    return null;
  }
  const data = parsed as Record<string, unknown>;
  if (
    data.v !== 2
    || typeof data.savedAt !== 'number'
    || !Number.isFinite(data.savedAt)
    || !Array.isArray(data.servers)
    || !data.byServer
    || typeof data.byServer !== 'object'
    || Array.isArray(data.byServer)
  ) {
    clearBootSnapshot(storage);
    return null;
  }

  if (now - data.savedAt > BOOT_SNAPSHOT_TTL_MS || data.savedAt > now + MAX_FUTURE_SKEW_MS) {
    clearBootSnapshot(storage);
    return null;
  }

  const servers = data.servers.filter(isSnapshotServer).slice(0, MAX_SNAPSHOT_SERVERS);
  const rawByServer = data.byServer as Record<string, unknown>;
  const byServer: Record<string, SessionInfo[]> = {};
  const validServers: SnapshotServer[] = [];

  for (const server of servers) {
    if (!Object.hasOwn(rawByServer, server.id)) continue;
    const list = rawByServer[server.id];
    if (!Array.isArray(list)) continue;
    const valid = list.filter(isSnapshotSession).slice(0, MAX_SNAPSHOT_SESSIONS_PER_SERVER);
    if (valid.length === 0) continue;
    validServers.push(server);
    byServer[server.id] = valid;
  }

  if (validServers.length === 0) {
    clearBootSnapshot(storage);
    return null;
  }

  return { v: 2, savedAt: data.savedAt, servers: validServers, byServer };
}
