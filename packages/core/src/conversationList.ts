import type { ArchiveEntry } from './api';

// A conversa clicada segue para o leitor sem novo fetch (e sem o erro de conta ambígua da pasta).
const remembered = new Map<string, ArchiveEntry>();
const entryKey = (serverId: string, project: string, sid: string) => `${serverId}\u0000${project}\u0000${sid}`;

export function rememberEntry(serverId: string, entry: ArchiveEntry): void {
  remembered.set(entryKey(serverId, entry.project, entry.session_id), entry);
}

export function takeEntry(serverId: string, project: string, sid: string): ArchiveEntry | undefined {
  const key = entryKey(serverId, project, sid);
  const entry = remembered.get(key);
  remembered.delete(key);
  return entry;
}
