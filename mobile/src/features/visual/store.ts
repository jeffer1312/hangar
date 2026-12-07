import { useEffect, useRef } from 'react';
import { errorText, getVisual, reuseVisualPairs, type Server, type VisualListing, type VisualPair } from '@hangar/core';
import { useServers } from '../../stores/servers';
import { _resetVisualEntriesForTests, beginVisualRename, EMPTY, isVisualRenaming, renameVisualDismissed, useVisualStore, visualKey, type VisualEntry } from './entries';

export { beginVisualRename, renameVisualDismissed, useVisualStore, visualKey, type VisualEntry };

// Prints de antes e depois por sessão. Só lê com alguém mostrando (conversa aberta, aba Revisão): o SSE
// `visual` e a reconexão do chat só pedem a releitura, e sessão sem tela não gasta pedido.

// Quem olha guarda também o servidor com que leu: a releitura pedida pelo SSE usa o mesmo.
const watchers = new Map<string, { count: number; server: Server }>();
// Uma leitura por sessão; o pedido que chega com ela em voo vira uma releitura logo depois.
const inflight = new Map<string, { again: boolean }>();
// Sobe a cada gravação aplicada: a leitura que saiu antes dela traria o estado de antes e é descartada.
const writes = new Map<string, number>();

function noteWrite(key: string): void {
  writes.set(key, (writes.get(key) ?? 0) + 1);
}

function patch(key: string, next: Partial<VisualEntry>): void {
  useVisualStore.setState((s) => ({ entries: { ...s.entries, [key]: { ...(s.entries[key] ?? EMPTY), ...next } } }));
}

function pruneDismissed(dismissed: readonly string[] | undefined, pairs: readonly VisualPair[]): readonly string[] | undefined {
  if (!dismissed?.length) return dismissed;
  const alive = new Set(pairs.map((p) => p.id));
  const kept = dismissed.filter((id) => alive.has(id));
  return kept.length === dismissed.length ? dismissed : kept.length ? kept : undefined;
}

function load(key: string, name: string): void {
  const running = inflight.get(key);
  if (running) { running.again = true; return; }
  const watched = watchers.get(key);
  if (!watched) return;
  const run = { again: false };
  inflight.set(key, run);
  patch(key, { loading: true });
  const gen = writes.get(key) ?? 0;
  const stale = () => (writes.get(key) ?? 0) !== gen;
  void getVisual(watched.server, name).then((listing) => {
    if (stale()) { run.again = true; patch(key, { loading: false }); return; }
    const prev = useVisualStore.getState().entries[key];
    const pairs = reuseVisualPairs(prev?.listing?.pairs, listing.pairs);
    const dismissed = isVisualRenaming(key) ? prev?.dismissed : pruneDismissed(prev?.dismissed, pairs);
    patch(key, { listing: { ...listing, pairs }, dismissed, error: null, loading: false });
  }, (err: unknown) => {
    if (stale()) { run.again = true; patch(key, { loading: false }); return; }
    // Servidor sem a rota: nada a mostrar, e não é falha de quem olha.
    if ((err as { status?: unknown } | null)?.status === 404) patch(key, { listing: null, error: null, loading: false });
    else patch(key, { error: errorText(err), loading: false });
  }).finally(() => {
    inflight.delete(key);
    if (run.again) load(key, name);
  });
}

/** Releitura pedida pelo SSE, pela reconexão ou pelo Tentar de novo; sem ninguém olhando, nada sai. */
export function reloadVisual(serverId: string, name: string): void {
  load(visualKey(serverId, name), name);
}

/** Quem mostra os pares se inscreve; a inscrição lê. Rota só do dono: o convite nem se inscreve. */
export function watchVisual(server: Server, name: string): () => void {
  const key = visualKey(server.id, name);
  const watched = watchers.get(key);
  watchers.set(key, { count: (watched?.count ?? 0) + 1, server });
  load(key, name);
  return () => {
    const current = watchers.get(key);
    if (!current) return;
    if (current.count > 1) watchers.set(key, { ...current, count: current.count - 1 });
    else watchers.delete(key);
  };
}

/** Resposta de uma gravação (interruptor da conversa): vale como leitura nova. */
export function applyVisualListing(serverId: string, name: string, listing: VisualListing): void {
  const key = visualKey(serverId, name);
  const prev = useVisualStore.getState().entries[key];
  const pairs = reuseVisualPairs(prev?.listing?.pairs, listing.pairs);
  const dismissed = isVisualRenaming(key) ? prev?.dismissed : pruneDismissed(prev?.dismissed, pairs);
  noteWrite(key);
  patch(key, { listing: { ...listing, pairs }, dismissed, error: null });
}

/** Esconde o cartão da conversa para estes pares sem mexer na lista da aba Revisão. */
export function dismissVisualPairs(serverId: string, name: string, ids: readonly string[]): void {
  if (!ids.length) return;
  const key = visualKey(serverId, name);
  const current = useVisualStore.getState().entries[key]?.dismissed ?? [];
  const seen = new Set(current);
  const added = ids.filter((id) => !seen.has(id));
  if (!added.length) return;
  patch(key, { dismissed: [...current, ...added] });
}

/** Par regravado (máscaras): troca só ele na lista. */
export function applyVisualPair(serverId: string, name: string, pair: VisualPair): void {
  const key = visualKey(serverId, name);
  const listing = useVisualStore.getState().entries[key]?.listing;
  if (!listing) return;
  noteWrite(key);
  patch(key, { listing: { ...listing, pairs: listing.pairs.map((p) => (p.id === pair.id ? pair : p)) } });
}

/** Os pares da sessão; `watch: false` só lê o que já está guardado. */
export function useVisual(serverId: string, name: string, watch = true): VisualEntry {
  const server = useServers((s) => s.servers.find((x) => x.id === serverId && !x.invite && !x.removed) ?? null);
  const latest = useRef(server);
  latest.current = server;
  // Só endereço e token pedem outra inscrição: a lista de servidores troca de objeto sem mudar a máquina.
  const identity = server ? `${server.id}\n${server.baseUrl}\n${server.token}` : '';
  useEffect(() => (watch && identity && name && latest.current ? watchVisual(latest.current, name) : undefined), [identity, name, watch]);
  return useVisualStore((s) => s.entries[visualKey(serverId, name)] ?? EMPTY);
}

/** Só para os testes. */
export function _resetVisualForTests(): void {
  watchers.clear();
  inflight.clear();
  writes.clear();
  _resetVisualEntriesForTests();
  useVisualStore.setState({ entries: {} });
}
