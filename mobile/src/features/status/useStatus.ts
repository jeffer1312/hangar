import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from 'react';
import { AppState } from 'react-native';
import { STATUS_EVENT, baseOf, getStatus, isServerParked, openStatusStream, parseStatusEvent, registrarDiag,
  type EventSourceLike, type Server, type StatusSnapshot } from '@hangar/core';
import { useServers } from '../../stores/servers';
import { useSessions } from '../../stores/sessions';

/** `reason` é o `code` do erro (ex.: `server_identity_unconfirmed`), quando ele vem. */
export type StatusFailure = { code?: number; reason?: string; detail: string };

export type StatusView =
  | { kind: 'none' }
  | { kind: 'loading'; label: string }
  | { kind: 'down'; label: string; since?: number }
  | { kind: 'error'; label: string; failure: StatusFailure }
  | { kind: 'ok'; label: string; snap: StatusSnapshot };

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
// Sem a tela aberta o retrato vem leve (sem as séries longas); abrir ou fechar a tela troca a conexão.
// O último retrato fica por servidor depois de fechar, para a volta não piscar o carregando.
type FeedState = { snap?: StatusSnapshot; failure?: StatusFailure; at?: number };
const isStale = (s: FeedState) => Date.now() - (s.at ?? 0) > STATUS_STALE_MS;
type Feed = { screen: number; icon: number; light: boolean; stop: () => void };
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

/** Abre a leitura e o SSE; devolve quem para tudo. */
function connect(server: Server, light: boolean): () => void {
  let alive = true;
  let source: EventSourceLike | null = null;
  let timer: ReturnType<typeof setTimeout> | null = null;
  let watchdog: ReturnType<typeof setTimeout> | null = null;
  let tries = 0;
  // Troca leve↔completo com retrato bom: a releitura que falha mantém o retrato e tenta de novo.
  let had = !!states.get(server.id)?.snap;
  const unwatch = () => { if (watchdog) clearTimeout(watchdog); watchdog = null; };
  const close = () => { unwatch(); source?.close(); source = null; };
  const halt = () => { alive = false; if (timer) clearTimeout(timer); timer = null; close(); };
  const keep = (snap: StatusSnapshot) => publish(server.id, { snap: keepUnchanged(states.get(server.id)?.snap, snap), at: Date.now() });
  // Estacionado com a conexão aberta: para tudo e avisa quem assina, que passa a mostrar "parado".
  const stopIfParked = () => {
    if (!isServerParked(server.id)) return false;
    halt();
    publish(server.id, { ...states.get(server.id) });
    return true;
  };
  const later = () => {
    if (!alive || timer || stopIfParked()) return;
    timer = setTimeout(() => { timer = null; if (alive && !stopIfParked()) void load(); }, RETRY_MS[Math.min(tries++, RETRY_MS.length - 1)]);
  };
  // Caiu ou ficou mudo (rede, servidor reiniciando): relê o retrato e reabre com espera crescente.
  const drop = () => { close(); later(); };
  const arm = () => {
    unwatch();
    watchdog = setTimeout(() => { watchdog = null; drop(); }, STATUS_WATCHDOG_MS);
  };
  const open = () => {
    if (stopIfParked()) return;
    source = openStatusStream(server, undefined, { light });
    arm();
    source.addEventListener('ping', () => { if (alive && !stopIfParked()) arm(); });
    source.addEventListener(STATUS_EVENT, (ev) => {
      if (!alive || stopIfParked()) return;
      arm();
      const snap = parseStatusEvent(ev.data);
      if (!snap) return;
      tries = 0;
      keep(snap);
    });
    source.onerror = drop;
  };
  const load = async () => {
    try {
      const snap = await getStatus(server, { light });
      if (!alive) return;
      had = true;
      keep(snap);
      open();
    } catch (e) {
      if (!alive) return;
      const failure = failureOf(e);
      registrarDiag({ evento: 'status.leitura_falhou', nivel: 'aviso', codigo: failure.reason ?? (failure.code ? String(failure.code) : 'rede') });
      // Com retrato, ele fica; sem retrato, o erro aparece. Nos dois casos tenta de novo com o mesmo recuo.
      if (!had) publish(server.id, { failure });
      later();
    }
  };
  void load();
  return halt;
}

type Mode = 'screen' | 'icon';

/** Conexão nova quando a tela abre ou fecha, para o retrato trocar entre leve e completo. */
function settle(server: Server, feed: Feed) {
  const light = feed.screen === 0;
  if (light === feed.light) return;
  feed.stop();
  feed.light = light;
  feed.stop = connect(server, light);
}

function subscribe(server: Server, mode: Mode): () => void {
  const key = connectionKey(server);
  let feed = feeds.get(key);
  if (!feed) {
    const kept = states.get(server.id);
    if (kept?.snap && isStale(kept)) publish(server.id, {});
    feed = { screen: 0, icon: 0, light: mode === 'icon', stop: () => {} };
    feed.stop = connect(server, feed.light);
    feeds.set(key, feed);
  }
  feed[mode]++;
  settle(server, feed);
  // Pela chave, não pelo objeto: "Tentar de novo" troca a conexão e leva a contagem junto.
  return () => {
    const current = feeds.get(key);
    if (!current) return;
    current[mode] = Math.max(0, current[mode] - 1);
    if (current.screen + current.icon > 0) { settle(server, current); return; }
    current.stop();
    feeds.delete(key);
  };
}

/** Tenta de novo do zero: some o último retrato e a conexão aberta relê. */
function restart(server: Server) {
  publish(server.id, {});
  const feed = feeds.get(connectionKey(server));
  if (!feed) return;
  feed.stop();
  feed.stop = connect(server, feed.light);
}

// só para testes
export function _resetStatusFeedsForTests(): void {
  feeds.forEach((f) => f.stop());
  feeds.clear();
  states.clear();
}

// Só em desenvolvimento: `EXPO_PUBLIC_STATUS_PREVIEW` com a URL de um retrato em JSON alimenta o ícone e a tela sem
// servidor, relido a cada 5 s; `#ok` tira os problemas sérios, e a URL sem resposta mostra o servidor fora do ar.
const PREVIEW = typeof __DEV__ !== 'undefined' && __DEV__ ? process.env.EXPO_PUBLIC_STATUS_PREVIEW : undefined;

function usePreviewStatus(): { view: StatusView; retry: () => void; serverId?: string } {
  const label = useServers((s) => s.servers.find((x) => x.id === s.activeId)?.label) ?? 'PC';
  const [state, setState] = useState<{ snap?: StatusSnapshot; downSince?: number }>({});
  useEffect(() => {
    const [url, variant] = (PREVIEW ?? '').split('#');
    let alive = true;
    const load = () => fetch(url).then((r) => r.json()).then((raw: StatusSnapshot) => {
      if (alive) setState({ snap: variant !== 'ok' ? raw : { ...raw, attention: raw.attention.filter((a) => a.severity !== 'bad'),
        machines: raw.machines?.filter((mc) => mc.state !== 'down') } });
    }).catch(() => { if (alive) setState((s) => (s.downSince ? s : { downSince: Date.now() })); });
    void load();
    const timer = setInterval(load, 5000);
    return () => { alive = false; clearInterval(timer); };
  }, []);
  const retry = () => {};
  if (state.downSince) return { view: { kind: 'down', label, since: state.downSince }, retry };
  return { view: state.snap ? { kind: 'ok', label, snap: state.snap } : { kind: 'loading', label }, retry };
}

/**
 * Retrato do servidor ativo e o SSE dele, com o app em primeiro plano e o servidor respondendo.
 * `active` diz se quem chama está à vista (a tela em foco, o ícone sem nada por cima). `screen` pede o retrato
 * completo; `icon` se contenta com o leve.
 * Estacionado ou fora do ar, nada sai do aparelho: quem assina só informa.
 */
function useLiveStatus(mode: Mode, active: boolean): { view: StatusView; retry: () => void; serverId?: string } {
  const server = useServers((s) => s.servers.find((x) => x.id === s.activeId) ?? null);
  // O store recria o servidor quando muda outro campo (rótulo); a conexão só reabre quando muda o que ela
  // usa: id, token e endereço.
  const serverRef = useRef(server);
  serverRef.current = server;
  const serverId = server?.id;
  const token = server?.token;
  const base = server ? baseOf(server) : null;
  const bucket = useSessions((s) => s.byServer?.find((b) => b.server.id === server?.id));
  const offline = bucket?.error === 'offline';
  const down = !!server && (offline || isServerParked(server.id));
  const [foreground, setForeground] = useState(AppState.currentState === 'active');
  const state = useSyncExternalStore(
    useCallback((fn: () => void) => (serverId ? watch(serverId, fn) : () => {}), [serverId]),
    () => (serverId ? states.get(serverId) : undefined),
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
    restart(current);
  }, [down]);

  if (!server) return { view: { kind: 'none' }, retry };
  const label = server.label;
  if (down) return { view: { kind: 'down', label, since: bucket?.offlineSince }, retry, serverId };
  // Retrato velho sem conexão aberta (antes do efeito que reassina): carregando, não o estado de antes.
  const stale = !!state?.snap && !feeds.has(connectionKey(server)) && isStale(state);
  if (state?.snap && !stale) return { view: { kind: 'ok', label, snap: state.snap }, retry, serverId };
  if (state?.failure) return { view: { kind: 'error', label, failure: state.failure }, retry, serverId };
  return { view: { kind: 'loading', label }, retry, serverId };
}

export const useStatus: typeof useLiveStatus = PREVIEW ? usePreviewStatus : useLiveStatus;
