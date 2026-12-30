import { useCallback, useEffect, useMemo, useRef, useState, useSyncExternalStore } from 'react';
import { AppState } from 'react-native';
import { STATUS_EVENT, baseOf, getStatus, isServerParked, openStatusStream, parseStatusEvent, registrarDiag,
  type EventSourceLike, type PeerState, type Server, type StatusFailure, type StatusRequestOptions, type StatusSnapshot } from '@hangar/core';
import { useServers } from '../../stores/servers';
import { useSessions } from '../../stores/sessions';

/** Servidores próprios habilitados no app, com o ativo primeiro. */
export function statusServers(servers: readonly Server[], activeId: string | null): Server[] {
  const own = servers.filter((s) => !s.invite && !s.disabled && !s.removed && !s.ephemeral);
  const active = activeId ? own.find((s) => s.id === activeId) : undefined;
  return active ? [active, ...own.filter((s) => s.id !== active.id)] : own;
}

export function useStatusServers(): Server[] {
  const servers = useServers((s) => s.servers);
  const activeId = useServers((s) => s.activeId);
  return useMemo(() => statusServers(servers, activeId), [servers, activeId]);
}

/** Servidores fora do ar ou estacionados segundo a lista ao vivo. */
export function useDownServerIds(servers: readonly Server[]): ReadonlySet<string> {
  const byServer = useSessions((s) => s.byServer);
  return useMemo(() => {
    const down = new Set<string>();
    for (const s of servers) {
      const bucket = byServer?.find((b) => b.server.id === s.id);
      if (bucket?.error === 'offline' || isServerParked(s.id)) down.add(s.id);
    }
    return down;
  }, [servers, byServer]);
}

export type StatusView =
  | { kind: 'none' }
  | { kind: 'loading'; label: string }
  | { kind: 'down'; label: string; since?: number }
  | { kind: 'error'; label: string; failure: StatusFailure; refreshFailed?: boolean }
  | { kind: 'ok'; label: string; snap: StatusSnapshot; refreshing?: boolean; manualRefresh?: boolean; failure?: StatusFailure; refreshFailed?: boolean };

const RETRY_MS = [1000, 2000, 5000, 10000];
// Retrato guardado mais velho que isto não volta como atual ao reassinar: espera a leitura nova.
export const STATUS_STALE_MS = 30_000;
// O servidor manda `ping` a cada 10 s: dois perdidos e mais folga é conexão meio morta.
export const STATUS_WATCHDOG_MS = 25_000;

function failureOf(e: unknown): StatusFailure {
  const code = (e as { status?: unknown })?.status;
  const reason = (e as { code?: unknown })?.code;
  return {
    code: typeof code === 'number' ? code : undefined,
    reason: typeof reason === 'string' ? reason : undefined,
    detail: e instanceof Error ? e.message : String(e),
  };
}

/**
 * Retrato novo com cada bloco igual ao anterior na mesma referência: os cartões em `memo` não redesenham.
 * Dentro das sessões, a linha que não mudou também fica a mesma, pelo nome.
 */
export function keepUnchanged(prev: StatusSnapshot | undefined, next: StatusSnapshot): StatusSnapshot {
  if (!prev) return next;
  const out: Record<string, unknown> = { ...next };
  for (const key of Object.keys(next) as (keyof StatusSnapshot)[]) {
    if (JSON.stringify(prev[key]) === JSON.stringify(next[key])) out[key] = prev[key];
  }
  const items = next.sessions?.items;
  const before = prev.sessions?.items;
  if (out.sessions !== prev.sessions && items && before) {
    const old = new Map(before.map((it) => [it.name, it]));
    const same = items.map((it) => { const was = old.get(it.name); return was && JSON.stringify(was) === JSON.stringify(it) ? was : it; });
    // Nenhuma linha trocada de referência: o bloco novo já serve, sem outro objeto.
    if (same.some((it, i) => it !== items[i])) out.sessions = { ...next.sessions, items: same };
  }
  return out as unknown as StatusSnapshot;
}

// Uma conexão por servidor, dividida entre a tela e o ícone: o primeiro assinante abre, o último fecha.
// Sem a tela aberta o retrato vem leve (sem as séries longas), e com o painel do ícone também fechado, só com o que o
// ícone lê; abrir ou fechar a tela ou o painel troca a conexão.
// O último retrato fica pela identidade da conexão (servidor, token e endereço) depois de fechar, para a volta
// não piscar o carregando; outro token ou outro endereço esperam a primeira leitura deles.
// `level` é a quem o retrato serve; `at`, a hora da última leitura boa. `fuller` é o último retrato que servia a mais
// gente, com a hora dele: o quadro do ícone chega por cima e não pode esvaziar o painel nem a tela.
type Mode = 'screen' | 'panel' | 'icon';
type Reading = { snap: StatusSnapshot; at: number; level: Mode };
export type FeedState = PeerState & { level?: Mode; fuller?: Reading; refreshing?: boolean; manualRefresh?: boolean; refreshFailed?: boolean };
const isStale = (s: { at?: number }) => Date.now() - (s.at ?? 0) > STATUS_STALE_MS;
const RANK: Record<Mode, number> = { icon: 0, panel: 1, screen: 2 };
const REQUEST: Record<Mode, StatusRequestOptions> = { screen: { light: false }, panel: { light: true }, icon: { light: true, icon: true } };
/** `retire`: a conexão foi trocada e só entrega o que já recebe; `false` se não recebe nada. */
type Connection = { stop: () => void; retire: () => boolean };
type Feed = Record<Mode, number> & { mode: Mode; connection: Connection };
const feeds = new Map<string, Feed>();
const states = new Map<string, FeedState>();
const watchers = new Map<string, Set<() => void>>();

function publish(id: string, next: FeedState) {
  states.set(id, next);
  watchers.get(id)?.forEach((fn) => fn());
}

function watch(id: string, fn: () => void) {
  const set = watchers.get(id) ?? new Set();
  watchers.set(id, set);
  set.add(fn);
  return () => { set.delete(fn); };
}

const connectionKey = (s: Server) => `${s.id}\n${s.token}\n${baseOf(s)}`;

/** O retrato mais novo que ainda vale e serve a partir de `rank`. */
function reading(s: FeedState | undefined, rank: number): Reading | undefined {
  const last = s?.snap && s.level && s.at !== undefined ? { snap: s.snap, at: s.at, level: s.level } : undefined;
  return [last, s?.fuller].find((r) => r && !isStale(r) && RANK[r.level] >= rank);
}

/** O retrato para quem pede: a tela quer o completo; o painel, ao menos o leve; o ícone, qualquer um. */
const usable = (s: FeedState | undefined, mode: Mode) => reading(s, RANK[mode]);

/** Abre a leitura e o SSE. `previous` para a conexão trocada, que segue até a primeira resposta desta. */
function connect(server: Server, mode: Mode, manual = false, previous?: () => void): Connection {
  const key = connectionKey(server);
  let alive = true;
  let retired = false;
  let source: EventSourceLike | null = null;
  let timer: ReturnType<typeof setTimeout> | null = null;
  let watchdog: ReturnType<typeof setTimeout> | null = null;
  let expiry: ReturnType<typeof setTimeout> | null = null;
  let tries = 0;
  // Falha de outra conexão (antes de fechar, estacionar ou trocar de modo) não vale para esta: até a primeira
  // tentativa dela, carregando. A falha da expiração é sempre a desta, porque a leitura boa (`keep`) a apaga.
  const before = states.get(key);
  const retained = before?.snap && !isStale(before);
  const kept = { snap: before?.snap, level: before?.level, at: before?.at, fuller: before?.fuller };
  if (retained) publish(key, { ...kept, refreshing: true, manualRefresh: manual });
  else if (manual || before?.failure || before?.refreshing) publish(key, kept);
  const unwatch = () => { if (watchdog) clearTimeout(watchdog); watchdog = null; };
  const close = () => { unwatch(); source?.close(); source = null; };
  const handOver = () => { previous?.(); previous = undefined; };
  const halt = () => { alive = false; if (timer) clearTimeout(timer); if (expiry) clearTimeout(expiry); timer = expiry = null; close(); handOver(); };
  // Avisa quando vence o próximo dos retratos guardados; religar a conexão não renova o prazo deles.
  const expire = () => {
    if (expiry) clearTimeout(expiry);
    expiry = null;
    const s = states.get(key);
    const valid = [s, s?.fuller].flatMap((r) => (r?.at !== undefined && !isStale(r) ? [r.at] : []));
    if (!valid.length) return;
    expiry = setTimeout(() => { expiry = null; if (alive) { publish(key, { ...states.get(key) }); expire(); } }, Math.min(...valid) + STATUS_STALE_MS - Date.now() + 1);
  };
  expire();
  const keep = (snap: StatusSnapshot) => {
    const last = states.get(key);
    // Servidor antigo responde o leve ao pedido do ícone, e ele já serve ao painel: só o leve traz as sessões.
    const level = mode === 'icon' && snap.sessions ? 'panel' : mode;
    const shown = keepUnchanged(last?.snap, snap);
    const older = reading(last, RANK[level] + 1);
    // Os avisos vêm em todo nível: o painel aberto pelo guardado não pode negar o número que o ícone já mostra.
    const fuller = older && older.snap.attention !== shown.attention ? { ...older, snap: { ...older.snap, attention: shown.attention } } : older;
    publish(key, { snap: shown, level, at: Date.now(), fuller });
    expire();
  };
  // Estacionado com a conexão aberta: para tudo e avisa quem assina, que passa a mostrar "parado".
  const stopIfParked = () => {
    if (!isServerParked(server.id)) return false;
    halt();
    publish(key, { ...states.get(key) });
    return true;
  };
  const later = () => {
    if (!alive || timer || stopIfParked()) return;
    timer = setTimeout(() => { timer = null; if (alive && !stopIfParked()) void load(); }, RETRY_MS[Math.min(tries++, RETRY_MS.length - 1)]);
  };
  // Caiu ou ficou mudo (rede, servidor reiniciando): relê o retrato e reabre com espera crescente.
  const drop = () => {
    if (!alive || !source) return;
    // Trocada, a falha e a nova tentativa são da conexão que entrou no lugar.
    if (retired) { halt(); return; }
    close();
    publish(key, { ...states.get(key), refreshing: true });
    later();
  };
  const arm = () => {
    unwatch();
    watchdog = setTimeout(() => { watchdog = null; drop(); }, STATUS_WATCHDOG_MS);
  };
  const open = () => {
    if (stopIfParked()) return;
    const stream = openStatusStream(server, undefined, REQUEST[mode]);
    source = stream;
    arm();
    stream.addEventListener('ping', () => { if (alive && source === stream && !stopIfParked()) arm(); });
    stream.addEventListener(STATUS_EVENT, (ev) => {
      if (!alive || source !== stream || stopIfParked()) return;
      arm();
      const snap = parseStatusEvent(ev.data);
      if (!snap) return;
      tries = 0;
      keep(snap);
    });
    stream.onerror = () => { if (source === stream) drop(); };
  };
  const load = async (requested = false) => {
    try {
      const snap = await getStatus(server, REQUEST[mode]);
      if (!alive) return;
      handOver();
      keep(snap);
      open();
    } catch (e) {
      if (!alive) return;
      handOver();
      const failure = failureOf(e);
      registrarDiag({ evento: 'status.leitura_falhou', nivel: 'aviso', codigo: failure.reason ?? (failure.code ? String(failure.code) : 'rede') });
      // O retrato fica ao lado da falha: quem assina o mostra enquanto ele serve (ainda no prazo, e completo para a
      // tela) e mostra o erro depois. Tenta de novo com o mesmo recuo.
      close();
      const last = states.get(key);
      publish(key, { ...last, failure, refreshing: false, manualRefresh: false, refreshFailed: requested || last?.refreshFailed });
      expire();
      later();
    }
  };
  void load(manual);
  return { stop: halt, retire: () => { retired = true; return !!source; } };
}

/** Conexão nova quando a tela ou o painel abre ou fecha, para o retrato vir no modo de quem pede mais. */
function settle(server: Server, feed: Feed) {
  const mode: Mode = feed.screen ? 'screen' : feed.panel ? 'panel' : 'icon';
  if (mode === feed.mode) return;
  feed.mode = mode;
  const previous = feed.connection;
  // Nada guardado serve a quem chegou: a anterior segue até a primeira resposta, porque sem ninguém assinando o servidor
  // larga o retrato pronto e a resposta espera uma coleta nova.
  const overlap = !usable(states.get(connectionKey(server)), mode) && previous.retire();
  if (!overlap) previous.stop();
  feed.connection = connect(server, mode, false, overlap ? previous.stop : undefined);
}

function subscribe(server: Server, mode: Mode): () => void {
  const key = connectionKey(server);
  // O retrato de outra credencial ou de outro endereço do mesmo servidor não volta.
  for (const other of states.keys()) if (other !== key && other.startsWith(`${server.id}\n`)) states.delete(other);
  let feed = feeds.get(key);
  if (!feed) {
    const kept = states.get(key);
    if (kept?.snap && isStale(kept)) publish(key, {});
    feed = { screen: 0, panel: 0, icon: 0, mode, connection: connect(server, mode) };
    feeds.set(key, feed);
  }
  feed[mode]++;
  settle(server, feed);
  // Pela chave, não pelo objeto: "Tentar de novo" troca a conexão e leva a contagem junto.
  return () => {
    const current = feeds.get(key);
    if (!current) return;
    current[mode] = Math.max(0, current[mode] - 1);
    if (current.screen + current.panel + current.icon > 0) { settle(server, current); return; }
    current.connection.stop();
    feeds.delete(key);
  };
}

/** O SSE anterior perde a vez antes da releitura, inclusive se ainda houver eventos a caminho. */
function restart(server: Server) {
  const key = connectionKey(server);
  const feed = feeds.get(key);
  if (!feed) return;
  feed.connection.stop();
  feed.connection = connect(server, feed.mode, true);
}

// só para testes
export function _resetStatusFeedsForTests(): void {
  feeds.forEach((f) => f.connection.stop());
  feeds.clear();
  states.clear();
  peerFeeds.forEach((f) => clearInterval(f.timer));
  peerFeeds.clear();
  peerStates.clear();
  peerBusy.clear();
  peerBackoff.clear();
  peerAway.clear();
}

// Só em desenvolvimento: `EXPO_PUBLIC_STATUS_PREVIEW` com a URL de um retrato em JSON alimenta o ícone e a tela sem
// servidor, relido a cada 5 s; `#ok` tira os problemas sérios, e a URL sem resposta mostra o servidor fora do ar.
const PREVIEW = typeof __DEV__ !== 'undefined' && __DEV__ ? process.env.EXPO_PUBLIC_STATUS_PREVIEW : undefined;
export const STATUS_PREVIEW = !!PREVIEW;

let preview: { snap?: StatusSnapshot; downSince?: number } = {};
let loadPreview = () => {};
let stopPreview = () => {};
const previewWatchers = new Set<() => void>();

function startPreview() {
  const [url, variant] = (PREVIEW ?? '').split('#');
  let alive = true;
  // Uma leitura lenta que volta depois de uma mais nova não troca o que a mais nova mostrou.
  let started = 0;
  let shown = 0;
  const show = (n: number, next: () => typeof preview) => {
    if (!alive || n <= shown) return;
    shown = n;
    preview = next();
    previewWatchers.forEach((fn) => fn());
  };
  loadPreview = () => {
    const n = ++started;
    fetch(url).then((r) => r.json()).then((raw: StatusSnapshot) => show(n, () => ({ snap: variant !== 'ok' ? raw : { ...raw,
      attention: raw.attention.filter((a) => a.severity !== 'bad'), machines: raw.machines?.filter((mc) => mc.state !== 'down') } })))
      .catch(() => show(n, () => (preview.downSince ? preview : { downSince: Date.now() })));
  };
  loadPreview();
  const timer = setInterval(loadPreview, 5000);
  stopPreview = () => { alive = false; clearInterval(timer); };
}

// O ícone, o painel e a tela dividem uma leitura: o primeiro liga, o último desliga.
function watchPreview(fn: () => void) {
  previewWatchers.add(fn);
  if (previewWatchers.size === 1) startPreview();
  return () => { previewWatchers.delete(fn); if (!previewWatchers.size) stopPreview(); };
}

function usePreviewStatus(_mode?: Mode, _active?: boolean, _targetId?: string): { view: StatusView; retry: () => void; serverId?: string; server?: Server; live?: boolean } {
  const label = useServers((s) => s.servers.find((x) => x.id === s.activeId)?.label) ?? 'PC';
  const state = useSyncExternalStore(watchPreview, () => preview);
  const retry = () => loadPreview();
  if (state.downSince) return { view: { kind: 'down', label, since: state.downSince }, retry };
  return { view: state.snap ? { kind: 'ok', label, snap: state.snap } : { kind: 'loading', label }, retry, live: true };
}

/**
 * Retrato de um servidor (por padrão o ativo) e o SSE dele, com o app em primeiro plano e o servidor respondendo.
 * `active` diz se quem chama está à vista (a tela em foco, o ícone sem nada por cima). `screen` pede o retrato
 * completo; `panel`, o leve; `icon` se contenta com o que o ícone fechado lê.
 * Estacionado ou fora do ar, nada sai do aparelho: quem assina só informa.
 */
function useLiveStatus(mode: Mode, active: boolean, targetId?: string): { view: StatusView; retry: () => void; serverId?: string; server?: Server; live?: boolean } {
  const server = useServers((s) => {
    const own = statusServers(s.servers, s.activeId);
    if (targetId) return own.find((x) => x.id === targetId) ?? null;
    return own[0] ?? null;
  });
  // O store recria o servidor quando muda outro campo (rótulo); a conexão só reabre quando muda o que ela
  // usa: id, token e endereço.
  const serverRef = useRef(server);
  serverRef.current = server;
  const serverId = server?.id;
  const token = server?.token;
  const base = server ? baseOf(server) : null;
  const key = server ? connectionKey(server) : undefined;
  const bucket = useSessions((s) => s.byServer?.find((b) => b.server.id === server?.id));
  const offline = bucket?.error === 'offline';
  const down = !!server && (offline || isServerParked(server.id));
  const [foreground, setForeground] = useState(AppState.currentState === 'active');
  const state = useSyncExternalStore(
    useCallback((fn: () => void) => (key ? watch(key, fn) : () => {}), [key]),
    () => (key ? states.get(key) : undefined),
  );

  // A lista ao vivo é quem diz que o servidor caiu ou voltou.
  useEffect(() => useSessions.getState().retain(), []);
  useEffect(() => {
    const sub = AppState.addEventListener('change', (next) => setForeground(next === 'active'));
    return () => sub.remove();
  }, []);

  const live = !!server && !down && foreground;
  useEffect(() => (active && live && serverRef.current ? subscribe(serverRef.current, mode) : undefined), [mode, active, serverId, token, base, live]);

  const retry = useCallback(() => {
    const current = serverRef.current;
    if (!current) return;
    if (down) useSessions.getState().reconnect();
    else restart(current);
  }, [down]);

  if (!server) return { view: { kind: 'none' }, retry };
  const label = server.label;
  const at = { retry, serverId, server, live };
  if (down) return { view: { kind: 'down', label, since: bucket?.offlineSince }, ...at };
  // Retrato vencido (sem leitura boa no prazo, com ou sem conexão aberta) ou de menos para quem pede: carregando ou o erro,
  // não o estado de antes.
  const shown = usable(state, mode);
  if (shown) return { view: { kind: 'ok', label, snap: shown.snap, failure: state?.failure,
    refreshing: state?.refreshing, manualRefresh: state?.manualRefresh, refreshFailed: state?.refreshFailed }, ...at };
  if (state?.failure) return { view: { kind: 'error', label, failure: state.failure, refreshFailed: state.refreshFailed }, ...at };
  return { view: { kind: 'loading', label }, ...at };
}

/** Prévia de desenvolvimento: a outra máquina `id` vem de `peer-<id>.json` ao lado do retrato de `EXPO_PUBLIC_STATUS_PREVIEW`. */
function previewPeer(id: string): Promise<StatusSnapshot> {
  const [url] = (PREVIEW ?? '').split('#');
  return fetch(new URL(`peer-${encodeURIComponent(id)}.json`, url).toString())
    .then((r) => (r.ok ? r.json() as Promise<StatusSnapshot> : Promise.reject(new Error(`HTTP ${r.status}`))));
}

// Retratos dos outros servidores próprios do app, lidos direto em cada um (`GET /api/status`): um pedido por vez,
// relido no menor intervalo pedido, no nível mais alto pedido (`screen` > `panel` > `icon`). O último bom fica depois de soltar.
type PeerSub = { every: number; mode: Mode; fetch: (mode: Mode) => Promise<StatusSnapshot> };
type PeerFeed = { subs: Set<PeerSub>; period?: number; timer?: ReturnType<typeof setInterval> };
const peerFeeds = new Map<string, PeerFeed>();
const peerStates = new Map<string, FeedState>();
const peerBusy = new Map<string, { manual: boolean; pending: boolean }>();
// Falhas seguidas esperam cada vez mais antes de tentar de novo; a série some com leitura boa, "Tentar de novo" ou a
// máquina saindo e voltando à lista. O diário leva uma linha por série, não uma por releitura.
const PEER_BACKOFF_MS = [30_000, 60_000, 120_000, 300_000, 600_000];
// Cobre a espera inicial de coleta do servidor (`FIRST_WAIT`) quando o ícone ficou fechado e o retrato expirou.
const OTHER_SERVER_STATUS_TIMEOUT_MS = 30_000;
const peerBackoff = new Map<string, { streak: number; until: number }>();
// Máquinas que saíram da lista (fora do ar ou removidas): ao voltar, a série recomeça.
const peerAway = new Set<string>();
const peerKey = (s: Server) => `direct\n${connectionKey(s)}`;

function publishPeer(key: string, next: FeedState) {
  peerStates.set(key, next);
  watchers.get(key)?.forEach((fn) => fn());
}

const wantedMode = (feed: PeerFeed): Mode => {
  let best: Mode = 'icon';
  for (const s of feed.subs) if (RANK[s.mode] > RANK[best]) best = s.mode;
  return best;
};

/** `force`: pedido da pessoa, que passa por cima da espera das falhas. */
function loadPeer(key: string, force = false) {
  const feed = peerFeeds.get(key);
  if (!feed) return;
  const running = peerBusy.get(key);
  if (running) {
    if (force && !running.manual && !running.pending) {
      running.pending = true;
      publishPeer(key, { ...peerStates.get(key), refreshing: true, refreshFailed: false });
    }
    return;
  }
  if (force) {
    peerBackoff.delete(key);
    publishPeer(key, { ...peerStates.get(key), refreshing: true, refreshFailed: false });
  } else if ((peerBackoff.get(key)?.until ?? 0) > Date.now()) return;
  const request = { manual: force, pending: false };
  const fetcher = [...feed.subs][0]?.fetch;
  if (!fetcher) return;
  peerBusy.set(key, request);
  const mode = wantedMode(feed);
  fetcher(mode).then((snap) => {
    peerBackoff.delete(key);
    const level: Mode = mode === 'icon' && snap.sessions ? 'panel' : mode;
    const prev = peerStates.get(key);
    const shown = keepUnchanged(prev?.snap, snap);
    const older = prev?.snap && prev.level && prev.at !== undefined && RANK[prev.level] > RANK[level]
      ? { snap: prev.snap, at: prev.at, level: prev.level }
      : prev?.fuller && RANK[prev.fuller.level] > RANK[level] ? prev.fuller : undefined;
    const fuller = older && older.snap.attention !== shown.attention
      ? { ...older, snap: { ...older.snap, attention: shown.attention } }
      : older;
    publishPeer(key, { snap: shown, at: Date.now(), level, fuller, refreshing: request.pending && peerFeeds.has(key) });
  }, (e: unknown) => {
    const failure = failureOf(e);
    const streak = (peerBackoff.get(key)?.streak ?? 0) + 1;
    if (streak === 1) registrarDiag({ evento: 'status.peer_failed', nivel: 'aviso', codigo: failure.reason ?? (failure.code ? String(failure.code) : 'rede') });
    peerBackoff.set(key, { streak, until: Date.now() + PEER_BACKOFF_MS[Math.min(streak, PEER_BACKOFF_MS.length) - 1] });
    const last = peerStates.get(key);
    publishPeer(key, { ...last, failure, refreshing: request.pending && peerFeeds.has(key), refreshFailed: force || last?.refreshFailed });
  }).finally(() => {
    peerBusy.delete(key);
    // Leitura mais leve que terminou com alguém já pedindo mais detalhe: a mais detalhada sai agora, sem esperar.
    const now = peerFeeds.get(key);
    if (request.pending) loadPeer(key, true);
    else if (now && RANK[wantedMode(now)] > RANK[mode]) loadPeer(key);
  });
}

function subscribePeer(key: string, sub: PeerSub): () => void {
  const feed = peerFeeds.get(key) ?? { subs: new Set<PeerSub>() };
  peerFeeds.set(key, feed);
  const before = feed.subs.size ? wantedMode(feed) : 'icon';
  feed.subs.add(sub);
  const upgraded = RANK[wantedMode(feed)] > RANK[before];
  const retime = () => {
    const period = Math.min(...[...feed.subs].map((s) => s.every));
    if (period === feed.period) return;
    clearInterval(feed.timer);
    feed.period = period;
    feed.timer = setInterval(() => loadPeer(key), period);
  };
  retime();
  if (upgraded || feed.subs.size === 1) loadPeer(key);
  return () => {
    feed.subs.delete(sub);
    if (feed.subs.size) { retime(); return; }
    clearInterval(feed.timer);
    peerFeeds.delete(key);
  };
}

/** Retratos das máquinas de `EXPO_PUBLIC_STATUS_PREVIEW` (`peer-<id>.json`) quando não há servidores reais no app. */
export function usePreviewPeers(ids: readonly string[], { every, active }: { every: number; active: boolean }) {
  const list = ids.join('\n');
  const [version, setVersion] = useState(0);
  useEffect(() => {
    if (!PREVIEW || !list) return;
    const offs = list.split('\n').map((id) => watch(`preview\n#${id}`, () => setVersion((v) => v + 1)));
    return () => offs.forEach((off) => off());
  }, [list]);
  useEffect(() => {
    if (!PREVIEW || !active || !list) return;
    const offs = list.split('\n').map((id) =>
      subscribePeer(`preview\n#${id}`, { every, mode: 'screen', fetch: () => previewPeer(id) }),
    );
    return () => offs.forEach((off) => off());
  }, [active, list, every]);
  const peers = useMemo(() => {
    const out: Record<string, FeedState> = {};
    if (PREVIEW && list) for (const id of list.split('\n')) {
      const st = peerStates.get(`preview\n#${id}`);
      if (st) out[id] = st;
    }
    return out;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [list, version]);
  const reload = useCallback((id: string) => { if (PREVIEW) loadPeer(`preview\n#${id}`, true); }, []);
  return { peers, reload };
}

/**
 * Retratos dos outros servidores próprios do app, lidos direto em cada um (`GET /api/status`), relidos a cada `every`
 * enquanto `active` e com o app em primeiro plano. Não depende do `peers.json` de nenhum outro servidor.
 */
export function useServersStatus(servers: readonly Server[], { mode, every, active }: { mode: Mode; every: number; active: boolean }) {
  const [foreground, setForeground] = useState(AppState.currentState === 'active');
  useEffect(() => {
    const sub = AppState.addEventListener('change', (next) => setForeground(next === 'active'));
    return () => sub.remove();
  }, []);
  const { entries, map } = useMemo(() => {
    const nextMap = new Map<string, Server>();
    const keys: { id: string; key: string; server: Server }[] = [];
    for (const s of servers) {
      nextMap.set(s.id, s);
      keys.push({ id: s.id, key: peerKey(s), server: s });
    }
    return { entries: keys, map: nextMap };
  }, [servers]);
  const byId = useRef(map);
  byId.current = map;
  // A lista vira texto: um array novo com os mesmos servidores/rotas não reinicia a leitura.
  const sig = entries.map((e) => `${e.id}\t${e.key}`).join('\n\n');
  const [version, setVersion] = useState(0);
  useEffect(() => {
    if (!sig) return;
    const offs = entries.map(({ key }) => watch(key, () => setVersion((v) => v + 1)));
    return () => offs.forEach((off) => off());
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [sig]);
  // Máquina que saiu da lista (offline ou removida) e voltou: a série de falhas recomeça.
  const shown = useRef<Set<string>>(new Set());
  useEffect(() => {
    const now = new Set(entries.map((e) => e.key));
    for (const k of shown.current) if (!now.has(k)) peerAway.add(k);
    for (const k of now) if (peerAway.delete(k)) peerBackoff.delete(k);
    shown.current = now;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [sig]);
  useEffect(() => {
    if (!active || !foreground || !sig) return;
    // Cada assinatura captura o próprio `Server`, então sair de uma lista não derruba outro assinante do mesmo servidor.
    const offs = entries.map(({ key, server }) =>
      subscribePeer(key, { every, mode, fetch: (m) => getStatus(server, { ...REQUEST[m], timeoutMs: OTHER_SERVER_STATUS_TIMEOUT_MS }) }),
    );
    return () => offs.forEach((off) => off());
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [active, foreground, sig, every, mode]);
  const { peers, iconPeers } = useMemo(() => {
    const out: Record<string, FeedState> = {};
    const forIcon: Record<string, FeedState> = {};
    for (const { id, key } of entries) {
      const st = peerStates.get(key);
      if (!st) continue;
      forIcon[id] = st;
      if (mode === 'icon') { out[id] = st; continue; }
      const last = st.snap && st.level && st.at !== undefined ? { snap: st.snap, at: st.at, level: st.level } : undefined;
      const best = [last, st.fuller].find((r) => r && RANK[r.level] >= RANK[mode]);
      out[id] = best ? { ...st, snap: best.snap, at: best.at, level: best.level }
        : { failure: st.failure, refreshing: st.refreshing, refreshFailed: st.refreshFailed };
    }
    return { peers: out, iconPeers: forIcon };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [sig, mode, version]);
  const reload = useCallback((id: string) => {
    const s = byId.current.get(id);
    if (s) loadPeer(peerKey(s), true);
  }, []);
  return { peers, iconPeers, reload };
}

export const useStatus: typeof useLiveStatus = PREVIEW ? usePreviewStatus : useLiveStatus;
