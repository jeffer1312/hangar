import { Directory, File, Paths } from 'expo-file-system';
import { isOwnMachine, registrarDiag, type ChatEvent } from '@hangar/core';
import { isDemoServer } from '../net/demo';
import { scrollSettled } from '../ui/scrollActivity';
import type { ServersState } from './servers';

// O fim das conversas recentes, para desenhar antes da resposta do servidor. Mora no cache, fora do backup: o sistema pode
// apagá-lo, e quem decide o que vale é sempre a leitura do servidor.
const TAILS_DIR = 'chat-tails';
const VERSION = 1;
export const MAX_TAILS = 20;
export const MAX_TAIL_CHARS = 512 * 1024;
export const MAX_TAILS_BYTES = 6 * 1024 * 1024;
export const MAX_TAIL_AGE_MS = 7 * 24 * 60 * 60 * 1000;
// Fatia da gravação: maior que isto disputaria o quadro com a tela.
const SLICE_MS = 2;
// O que a abertura interpreta de uma vez, para desenhar já; o resto do arquivo vem em fatias.
export const TAIL_END = 40;

export interface SavedTail {
  jsonl: string;
  provider?: string | null;
  lifecycle_id?: string | null;
  // A chave da conversa que o servidor leu, a parte do cursor antes da posição.
  key: string;
  // Da mesma resposta do `/history`: o cursor só vale quando o servidor confirma este `etag`.
  etag: string | null;
  cursor: string | null;
  events: ChatEvent[];
}

/** `end`: o fim, já pronto. `all`: a conversa inteira, em fatias; `null` = o arquivo estava estragado e foi apagado. */
export type StoredTail = Omit<SavedTail, 'events'> & { end: ChatEvent[]; all: Promise<ChatEvent[] | null> };

type Header = Omit<SavedTail, 'events'> & { v: number; serverId: string; name: string; count: number };

// Máquina → endereço das que podem ter conversa aqui; `null` até o cofre abrir.
let allowed: Map<string, string> | null = null;
// A gravação mais nova de cada conversa: a que perdeu a vez, ou cuja conversa foi apagada, não chega ao disco.
const writing = new Map<string, object>();
let onCleared = () => {};

const safeName = (name: string) => name.replace(/[^\w-]/g, (c) => `.${c.charCodeAt(0).toString(36)}.`);
const keyOf = (serverId: string, name: string) => `${serverId}::${name}`;
const rootDir = () => new Directory(Paths.cache, TAILS_DIR);
const serverDir = (serverId: string) => new Directory(rootDir(), safeName(serverId));
const tailFile = (serverId: string, name: string) => new File(serverDir(serverId), `${safeName(name)}.jsonl`);

// Sem a mensagem do erro: ela pode citar o caminho, com o nome da sessão, ou um pedaço da conversa.
function report(operation: string, error: unknown): void {
  const { name, code } = (error ?? {}) as { name?: string; code?: string };
  registrarDiag({ evento: 'chat.tail_failed', nivel: 'aviso', tela: 'chat', detalhe: `${operation}: ${code ?? name ?? typeof error}` });
}

// Sem data não dá para saber a idade: vale como de agora.
const savedAt = (file: File) => file.modificationTime ?? Date.now();
const expired = (at: number) => Date.now() - at > MAX_TAIL_AGE_MS;
const nextTurn = () => new Promise<void>((resolve) => { setTimeout(resolve, 0); });

function prune(): void {
  const root = rootDir();
  if (!root.exists) return;
  const known = new Set([...allowed?.keys() ?? []].map(safeName));
  // Data e tamanho são consultas nativas: uma por arquivo.
  const kept: { file: File; at: number; size: number }[] = [];
  for (const dir of root.list()) {
    if (!(dir instanceof Directory) || !known.has(dir.name)) { dir.delete(); continue; }
    for (const file of dir.list()) {
      const at = file instanceof File && file.name.endsWith('.jsonl') ? savedAt(file) : null;
      if (file instanceof File && at !== null && !expired(at)) kept.push({ file, at, size: file.size });
      else file.delete();
    }
  }
  let total = 0;
  kept.sort((a, b) => b.at - a.at).forEach(({ file, size }, i) => {
    total += size;
    if (i >= MAX_TAILS || total > MAX_TAILS_BYTES) file.delete();
  });
}

/** Só as máquinas próprias e ligadas têm conversa guardada; a que saiu, foi desligada ou mudou de endereço perde as dela. */
export function keepTailsOf({ servers, vaultReadable }: Pick<ServersState, 'servers' | 'vaultReadable'>): void {
  // Cofre ilegível mostra a lista vazia, e apagar por ela levaria tudo.
  if (!vaultReadable) return;
  const before = allowed;
  const next = new Map(servers.filter((s) => isOwnMachine(s) && !s.disabled && !isDemoServer(s)).map((s) => [s.id, s.baseUrl]));
  if (before?.size === next.size && [...next].every(([id, url]) => before.get(id) === url)) return;
  allowed = next;
  try {
    for (const [id, url] of before ?? []) {
      if (next.get(id) === url) continue;
      for (const key of writing.keys()) if (key.startsWith(`${id}::`)) writing.delete(key);
      const dir = serverDir(id);
      if (dir.exists) dir.delete();
    }
    prune();
  } catch (e) { report('prune', e); }
}

async function readRest(serverId: string, name: string, lines: string[], end: ChatEvent[]): Promise<ChatEvent[] | null> {
  try {
    const events: ChatEvent[] = [];
    let since = -Infinity;
    for (const line of lines) {
      if (performance.now() - since >= SLICE_MS) {
        await nextTurn();
        since = performance.now();
      }
      events.push(JSON.parse(line) as ChatEvent);
    }
    return [...events, ...end];
  } catch (e) {
    report('read', e);
    removeTail(serverId, name);
    return null;
  }
}

export async function readTail(serverId: string, name: string): Promise<StoredTail | null> {
  if (!allowed?.has(serverId)) return null;
  try {
    const file = tailFile(serverId, name);
    if (!file.exists) return null;
    if (expired(savedAt(file))) { file.delete(); return null; }
    const [first, ...lines] = (await file.text()).split('\n');
    const { v, serverId: owner, name: session, count, ...tail } = JSON.parse(first) as Header;
    if (v !== VERSION || owner !== serverId || session !== name || count !== lines.length || !count) { removeTail(serverId, name); return null; }
    const end = lines.slice(-TAIL_END).map((line) => JSON.parse(line) as ChatEvent);
    return { ...tail, end, all: readRest(serverId, name, lines.slice(0, -TAIL_END), end) };
  } catch (e) {
    report('read', e);
    removeTail(serverId, name);
    return null;
  }
}

// Um passo por evento, do mais novo para o mais velho: o que passa do teto é o começo.
function* serialize(serverId: string, name: string, { events, etag, cursor, ...tail }: SavedTail): Generator<void, string> {
  const lines: string[] = [];
  let size = 0;
  for (let i = events.length - 1; i >= 0; i--) {
    const line = JSON.stringify(events[i]);
    size += line.length + 1;
    if (size > MAX_TAIL_CHARS) break;
    lines.push(line);
    yield;
  }
  // Cortada, ela já não é a resposta que o `etag` valida.
  const whole = lines.length === events.length;
  const header: Header = { ...tail, v: VERSION, serverId, name, count: lines.length, etag: whole ? etag : null, cursor: whole ? cursor : null };
  return [JSON.stringify(header), ...lines.reverse()].join('\n');
}

/** `atOnce`: grava antes de voltar, para a ida ao fundo; sem ele, em fatias e com a rolagem parada. `true` = chegou ao disco. */
export async function saveTail(serverId: string, name: string, tail: SavedTail, atOnce: boolean): Promise<boolean> {
  if (!allowed?.has(serverId)) return false;
  const key = keyOf(serverId, name);
  const turn = {};
  writing.set(key, turn);
  const current = () => writing.get(key) === turn;
  try {
    if (!atOnce) await scrollSettled();
    const text = serialize(serverId, name, tail);
    let since = performance.now();
    let step = text.next();
    while (!step.done) {
      if (!atOnce && performance.now() - since >= SLICE_MS) {
        await scrollSettled();
        since = performance.now();
      }
      if (!current()) return false;
      step = text.next();
    }
    if (!current() || !allowed?.has(serverId)) return false;
    const dir = serverDir(serverId);
    dir.create({ idempotent: true, intermediates: true });
    // A gravação direta pode parar no meio e deixar meia conversa no lugar da inteira.
    const tmp = new File(dir, `${safeName(name)}.tmp`);
    tmp.write(step.value);
    tmp.moveSync(tailFile(serverId, name), { overwrite: true });
    prune();
    return true;
  } catch (e) {
    report('save', e);
    return false;
  } finally {
    if (current()) writing.delete(key);
  }
}

export function removeTail(serverId: string, name: string): void {
  writing.delete(keyOf(serverId, name));
  try {
    const file = tailFile(serverId, name);
    if (file.exists) file.delete();
  } catch (e) { report('remove', e); }
}

/** As conversas abertas não regravam o que acabou de ser apagado. */
export function onTailsCleared(listener: () => void): void {
  onCleared = listener;
}

/** Apaga todas. A falha sobe: quem pediu precisa saber que ficou conversa no aparelho. */
export function clearTails(): void {
  writing.clear();
  onCleared();
  try {
    const root = rootDir();
    if (root.exists) root.delete();
  } catch (e) {
    report('clear', e);
    throw e;
  }
}

/** Bytes no disco. */
export function tailsSize(): number {
  const root = rootDir();
  return root.exists ? root.size ?? 0 : 0;
}
