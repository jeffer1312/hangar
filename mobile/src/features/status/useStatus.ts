import { useCallback, useEffect, useMemo, useRef, useState, useSyncExternalStore } from 'react';
import { AppState } from 'react-native';
import { STATUS_EVENT, baseOf, getPeerStatus, getStatus, isServerParked, openStatusStream, parseStatusEvent, registrarDiag,
  type EventSourceLike, type PeerState, type Server, type StatusFailure, type StatusRequestOptions, type StatusSnapshot } from '@hangar/core';
import { useServers } from '../../stores/servers';
import { useSessions } from '../../stores/sessions';

export type StatusView =
  | { kind: 'none' }
  | { kind: 'loading'; label: string }
  | { kind: 'down'; label: string; since?: number }
  | { kind: 'error'; label: string; failure: StatusFailure }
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
// `light` é o modo da leitura que trouxe o retrato; `icon`, se ele só serve ao ícone fechado; `at`, a hora da última
// leitura boa.
export type FeedState = PeerState & { light?: boolean; icon?: boolean; refreshing?: boolean; manualRefresh?: boolean; refreshFailed?: boolean };
const isStale = (s: FeedState) => Date.now() - (s.at ?? 0) > STATUS_STALE_MS;
type Mode = 'screen' | 'panel' | 'icon';
const REQUEST: Record<Mode, StatusRequestOptions> = { screen: { light: false }, panel: { light: true }, icon: { light: true, icon: true } };
type Feed = Record<Mode, number> & { mode: Mode; stop: () => void };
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

/** O retrato serve a quem pede: a tela quer o completo; o painel, ao menos o leve; o ícone, qualquer um. Vencido, não serve. */
const usable = (s: FeedState | undefined, mode: Mode): s is FeedState & { snap: StatusSnapshot } =>
  !!s?.snap && !isStale(s) && (mode === 'icon' || (mode === 'panel' ? !s.icon : !s.light));

/**
 * Abre a leitura e o SSE; devolve quem para tudo. `previous` para a conexão trocada, que segue até a primeira resposta
 * desta: sem ninguém assinando, o servidor larga o retrato pronto e quem abre o painel espera uma coleta nova.
 */
function connect(server: Server, mode: Mode, manual = false, previous?: () => void): () => void {
  const key = connectionKey(server);
  let alive = true;
  let source: EventSourceLike | null = null;
  let timer: ReturnType<typeof setTimeout> | null = null;
  let watchdog: ReturnType<typeof setTimeout> | null = null;
  let expiry: ReturnType<typeof setTimeout> | null = null;
  let tries = 0;
  // Falha de outra conexão (antes de fechar, estacionar ou trocar de modo) não vale para esta: até a primeira
  // tentativa dela, carregando. A falha da expiração é sempre a desta, porque a leitura boa (`keep`) a apaga.
  const before = states.get(key);
  const retained = before?.snap && !isStale(before);
  if (retained) publish(key, { snap: before.snap, light: before.light, icon: before.icon, at: before.at, refreshing: true, manualRefresh: manual });
  else if (manual || before?.failure || before?.refreshing) publish(key, { snap: before?.snap, light: before?.light, icon: before?.icon, at: before?.at });
  const unwatch = () => { if (watchdog) clearTimeout(watchdog); watchdog = null; };
  const close = () => { unwatch(); source?.close(); source = null; };
  const handOver = () => { previous?.(); previous = undefined; };
  const halt = () => { alive = false; if (timer) clearTimeout(timer); if (expiry) clearTimeout(expiry); timer = expiry = null; close(); handOver(); };
  const expire = (ms: number) => {
    if (expiry) clearTimeout(expiry);
    expiry = setTimeout(() => { expiry = null; if (alive) publish(key, { ...states.get(key) }); }, ms + 1);
  };
  // Religar a conexão não renova o prazo dos dados guardados.
  if (retained) expire(STATUS_STALE_MS - (Date.now() - (before.at ?? 0)));
  const keep = (snap: StatusSnapshot) => {
    // Servidor antigo responde o leve ao pedido do ícone, e ele já serve ao painel: só o leve traz as sessões.
    publish(key, { snap: keepUnchanged(states.get(key)?.snap, snap), light: mode !== 'screen', icon: mode === 'icon' && !snap.sessions, at: Date.now() });
    expire(STATUS_STALE_MS);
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
      later();
    }
  };
  void load(manual);
  return halt;
}

/** Conexão nova quando a tela ou o painel abre ou fecha, para o retrato vir no modo de quem pede mais. */
function settle(server: Server, feed: Feed) {
  const mode: Mode = feed.screen ? 'screen' : feed.panel ? 'panel' : 'icon';
  if (mode === feed.mode) return;
  feed.mode = mode;
  feed.stop = connect(server, mode, false, feed.stop);
}

function subscribe(server: Server, mode: Mode): () => void {
  const key = connectionKey(server);
  // O retrato de outra credencial ou de outro endereço do mesmo servidor não volta.
  for (const other of states.keys()) if (other !== key && other.startsWith(`${server.id}\n`)) states.delete(other);
  let feed = feeds.get(key);
  if (!feed) {
    const kept = states.get(key);
    if (kept?.snap && isStale(kept)) publish(key, {});
    feed = { screen: 0, panel: 0, icon: 0, mode, stop: () => {} };
    feed.stop = connect(server, mode);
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
    current.stop();
    feeds.delete(key);
  };
}

/** O SSE anterior perde a vez antes da releitura, inclusive se ainda houver eventos a caminho. */
function restart(server: Server) {
  const key = connectionKey(server);
  const feed = feeds.get(key);
  if (!feed) return;
  feed.stop();
  feed.stop = connect(server, feed.mode, true);
}

// só para testes
export function _resetStatusFeedsForTests(): void {
  feeds.forEach((f) => f.stop());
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

function usePreviewStatus(): { view: StatusView; retry: () => void; serverId?: string; server?: Server; live?: boolean } {
  const label = useServers((s) => s.servers.find((x) => x.id === s.activeId)?.label) ?? 'PC';
  const [state, setState] = useState<{ snap?: StatusSnapshot; downSince?: number }>({});
  const retry = useRef<() => void>(() => {});
  useEffect(() => {
    const [url, variant] = (PREVIEW ?? '').split('#');
    let alive = true;
    // Uma leitura lenta que volta depois de uma mais nova não troca o que a mais nova mostrou.
    let started = 0;
    let shown = 0;
    const load = () => {
      const n = ++started;
      const current = () => {
        if (!alive || n <= shown) return false;
        shown = n;
        return true;
      };
      return fetch(url).then((r) => r.json()).then((raw: StatusSnapshot) => {
        if (current()) setState({ snap: variant !== 'ok' ? raw : { ...raw, attention: raw.attention.filter((a) => a.severity !== 'bad'),
          machines: raw.machines?.filter((mc) => mc.state !== 'down') } });
      }).catch(() => { if (current()) setState((s) => (s.downSince ? s : { downSince: Date.now() })); });
    };
    retry.current = load;
    void load();
    const timer = setInterval(load, 5000);
    return () => { alive = false; clearInterval(timer); };
  }, []);
  if (state.downSince) return { view: { kind: 'down', label, since: state.downSince }, retry: () => retry.current() };
  return { view: state.snap ? { kind: 'ok', label, snap: state.snap } : { kind: 'loading', label }, retry: () => retry.current(), live: true };
}

/**
 * Retrato do servidor ativo e o SSE dele, com o app em primeiro plano e o servidor respondendo.
 * `active` diz se quem chama está à vista (a tela em foco, o ícone sem nada por cima). `screen` pede o retrato
 * completo; `panel`, o leve; `icon` se contenta com o que o ícone fechado lê.
 * Estacionado ou fora do ar, nada sai do aparelho: quem assina só informa.
 */
function useLiveStatus(mode: Mode, active: boolean): { view: StatusView; retry: () => void; serverId?: string; server?: Server; live?: boolean } {
  const server = useServers((s) => s.servers.find((x) => x.id === s.activeId) ?? null);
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
  if (usable(state, mode)) return { view: { kind: 'ok', label, snap: state.snap, failure: state.failure,
    refreshing: state.refreshing, manualRefresh: state.manualRefresh, refreshFailed: state.refreshFailed }, ...at };
  if (state?.failure) return { view: { kind: 'error', label, failure: state.failure }, ...at };
  return { view: { kind: 'loading', label }, ...at };
}

/** Prévia de desenvolvimento: a outra máquina `id` vem de `peer-<id>.json` ao lado do retrato de `EXPO_PUBLIC_STATUS_PREVIEW`. */
function previewPeer(id: string): Promise<StatusSnapshot> {
  const [url] = (PREVIEW ?? '').split('#');
  return fetch(new URL(`peer-${encodeURIComponent(id)}.json`, url).toString())
    .then((r) => (r.ok ? r.json() as Promise<StatusSnapshot> : Promise.reject(new Error(`HTTP ${r.status}`))));
}

// Retratos de outras máquinas divididos entre o ícone e a tela, por servidor e máquina, como os do daqui: um pedido por vez,
// relido no menor intervalo pedido, completo se alguém pede completo. O último bom fica depois de soltar.
type PeerSub = { every: number; light: boolean };
type PeerFeed = { subs: Set<PeerSub>; fetch: (light: boolean) => Promise<StatusSnapshot>; period?: number; timer?: ReturnType<typeof setInterval> };
const peerFeeds = new Map<string, PeerFeed>();
const peerStates = new Map<string, FeedState>();
const peerBusy = new Map<string, { manual: boolean; pending: boolean }>();
// Falhas seguidas esperam cada vez mais antes de tentar de novo; a série some com leitura boa, "Tentar de novo" ou a
// máquina saindo e voltando à lista daqui. O diário leva uma linha por série, não uma por releitura.
const PEER_BACKOFF_MS = [30_000, 60_000, 120_000, 300_000, 600_000];
const peerBackoff = new Map<string, { streak: number; until: number }>();
// Máquinas que saíram da lista daqui (fora ou removidas): ao voltar, a série recomeça.
const peerAway = new Set<string>();
const peerKey = (conn: string, id: string) => `${conn}\n#${id}`;

function publishPeer(key: string, next: FeedState) {
  peerStates.set(key, next);
  watchers.get(key)?.forEach((fn) => fn());
}

const wantsFull = (feed: PeerFeed) => [...feed.subs].some((s) => !s.light);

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
  peerBusy.set(key, request);
  const light = !wantsFull(feed);
  feed.fetch(light).then((snap) => {
    peerBackoff.delete(key);
    publishPeer(key, { snap: keepUnchanged(peerStates.get(key)?.snap, snap), at: Date.now(), light, refreshing: request.pending && peerFeeds.has(key) });
  }, (e: unknown) => {
    const failure = failureOf(e);
    const streak = (peerBackoff.get(key)?.streak ?? 0) + 1;
    if (streak === 1) registrarDiag({ evento: 'status.peer_failed', nivel: 'aviso', codigo: failure.reason ?? (failure.code ? String(failure.code) : 'rede') });
    peerBackoff.set(key, { streak, until: Date.now() + PEER_BACKOFF_MS[Math.min(streak, PEER_BACKOFF_MS.length) - 1] });
    const last = peerStates.get(key);
    publishPeer(key, { ...last, failure, refreshing: request.pending && peerFeeds.has(key), refreshFailed: force || last?.refreshFailed });
  }).finally(() => {
    peerBusy.delete(key);
    // Leitura leve que terminou com alguém já pedindo a completa: a completa sai agora, sem esperar o intervalo.
    const now = peerFeeds.get(key);
    if (request.pending) loadPeer(key, true);
    else if (light && now && wantsFull(now)) loadPeer(key);
  });
}

function subscribePeer(key: string, fetch: PeerFeed['fetch'], sub: PeerSub): () => void {
  const feed = peerFeeds.get(key) ?? { subs: new Set<PeerSub>(), fetch };
  peerFeeds.set(key, feed);
  feed.subs.add(sub);
  const retime = () => {
    const period = Math.min(...[...feed.subs].map((s) => s.every));
    if (period === feed.period) return;
    clearInterval(feed.timer);
    feed.period = period;
    feed.timer = setInterval(() => loadPeer(key), period);
  };
  retime();
  loadPeer(key);
  return () => {
    feed.subs.delete(sub);
    if (feed.subs.size) { retime(); return; }
    clearInterval(feed.timer);
    peerFeeds.delete(key);
  };
}

/**
 * Retratos de outras máquinas pela rota do servidor ativo (`/api/status/peer/{id}`), relidos a cada `every` enquanto
 * `active`. Quem pede completo não recebe o leve: espera a primeira leitura completa.
 */
export function usePeerStatus(server: Server | undefined, ids: readonly string[], { light, every, active }: { light: boolean; every: number; active: boolean }) {
  const serverRef = useRef(server);
  serverRef.current = server;
  const conn = server ? connectionKey(server) : PREVIEW ? 'preview' : undefined;
  // A lista vira texto: um array novo com as mesmas máquinas não reinicia a leitura.
  const list = ids.join('\n');
  const [version, setVersion] = useState(0);
  useEffect(() => {
    if (!conn || !list) return;
    const offs = list.split('\n').map((id) => watch(peerKey(conn, id), () => setVersion((v) => v + 1)));
    return () => offs.forEach((off) => off());
  }, [conn, list]);
  // Máquina que saiu da lista com esta tela aberta e voltou: o estado dela mudou, a série de falhas recomeça.
  const shown = useRef<string | null>(null);
  useEffect(() => {
    if (!conn) return;
    const now = new Set(list ? list.split('\n') : []);
    for (const id of shown.current ? shown.current.split('\n') : []) if (!now.has(id)) peerAway.add(peerKey(conn, id));
    for (const id of now) if (peerAway.delete(peerKey(conn, id))) peerBackoff.delete(peerKey(conn, id));
    shown.current = list;
  }, [conn, list]);
  useEffect(() => {
    if (!active || !conn || !list) return;
    const sub = { every, light };
    const offs = list.split('\n').map((id) => subscribePeer(peerKey(conn, id), (asLight) => {
      const s = serverRef.current;
      return s ? getPeerStatus(s, id, { light: asLight }) : previewPeer(id);
    }, sub));
    return () => offs.forEach((off) => off());
  }, [active, conn, list, every, light]);
  const peers = useMemo(() => {
    const out: Record<string, FeedState> = {};
    if (conn && list) for (const id of list.split('\n')) {
      const st = peerStates.get(peerKey(conn, id));
      if (st) out[id] = light || !st.light ? st : { failure: st.failure, refreshing: st.refreshing };
    }
    return out;
    // `version` é o aviso de que um retrato mudou.
  }, [conn, list, light, version]);
  const reload = useCallback((id: string) => { if (conn) loadPeer(peerKey(conn, id), true); }, [conn]);
  return { peers, reload };
}

export const useStatus: typeof useLiveStatus = PREVIEW ? usePreviewStatus : useLiveStatus;
