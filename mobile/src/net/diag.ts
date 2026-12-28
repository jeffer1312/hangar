import { AppState, Platform } from 'react-native';
import { runtimeVersion, updateId } from 'expo-updates';
import Constants from 'expo-constants';
import { baseOf, configureDiag, criarTransporteDiag, errorClass, getTelemetry, isOwnMachine, isServerParked, registrarDiag,
  SETTINGS_CONSENT_SCOPE, subscribeRoutes, TELEMETRY_CONSENT_SCOPE, UNCONFIRMED_BASE, UNREACHABLE_DELAYS_MS, type EventoDiag, type Server,
  type TelemetrySetting } from '@hangar/core';
import { useServers } from '../stores/servers';
import { fatalTelemetryEvent, onFatalErrorStored, replayFatalError, type FatalErrorReport } from './fatalErrors';
import { setTelemetrySavedListener } from './telemetrySaved';
import { holdDiagUploads, isDiagUploadHeld, releaseDiagHold, setDiagHoldFlushListener } from './diagHold';
import { createForegroundReturnTracker } from './foregroundTracker';
import { recordMemory, watchMemoryWarnings } from './appMemory';

let iniciado = false;
// O tempo na tela sai neste compasso; o servidor recusa mais que isso num evento.
const VISIBLE_EVERY_MS = 5 * 60 * 1000;
const trimBase = (base: string) => base.replace(/\/+$/, '');
const destination = (server: Server) => trimBase(server.baseUrl);
type SettingsSnapshot = Pick<EventoDiag, 'values' | 'device'> & {
  cliente: 'ios' | 'android'; ts: string; snapshot_period: string;
};
export { onTelemetrySaved } from './telemetrySaved';
export { DIAG_HOLD_GRACE_MS, holdDiagUploads, isDiagUploadHeld, _resetDiagHoldForTests } from './diagHold';

export function withMachineRequestDiagnostics(fetcher: typeof fetch): typeof fetch {
  return async (input, init) => {
    let url: URL;
    try { url = new URL(typeof input === 'string' ? input : input instanceof URL ? input.href : input.url); }
    catch { return fetcher(input, init); }
    if (!/^\/api\/(peers(?:\/.*)?|sessions)$/.test(url.pathname)) return fetcher(input, init);
    const started = Date.now();
    const own = useServers.getState().servers.filter(isOwnMachine);
    const source = own.find((s) => url.href.startsWith(`${trimBase(baseOf(s))}/api/`)
      || url.href.startsWith(`${destination(s)}/api/`));
    const server = source ?? own[0];
    const report = (code: string) => server && registrarDiag({
      evento: 'machines.request_failed', nivel: 'aviso', codigo: code, ms: Date.now() - started,
      local_only: !source,
      operacao: url.host,
      detalhe: `${init?.method ?? 'GET'} ${url.pathname}`,
    }, destination(server));
    try {
      const response = await fetcher(input, init);
      if (!response.ok) report(String(response.status));
      return response;
    } catch (error) {
      const name = error instanceof Error ? error.name : '';
      const signal = init?.signal;
      report(name === 'TimeoutError' || signal?.aborted && signal.reason?.name === 'TimeoutError'
        ? 'timeout' : name === 'AbortError' || signal?.aborted ? 'cancelled' : 'network');
      throw error;
    }
  };
}

/** `settings`: o retrato das preferências do aparelho, mandado uma vez por dia (UTC) ao servidor ativo. */
export function iniciarDiag(settings?: () => Pick<EventoDiag, 'values' | 'device'>): void {
  if (iniciado) return;
  iniciado = true;
  // O core resume a falha no resultado; registra aqui antes de perder o motivo do cancelamento.
  globalThis.fetch = withMachineRequestDiagnostics(globalThis.fetch.bind(globalThis));
  const cli = Math.random().toString(36).slice(2, 8);
  // A telemetria do servidor separa o tempo de tela e as rotas por cliente; o diário descarta o campo.
  const client = Platform.OS === 'ios' ? 'ios' : 'android';
  // Toda linha diz de qual app veio: a versão e o binário (`native-N`), que a OTA não troca.
  const build = { versao: Constants.expoConfig?.version, runtime: runtimeVersion ?? undefined };
  let seq = 0;
  const destinos = new Set<string>();
  let pendingSend = false;
  let pendingSettings = false;
  let pendingReplay = false;
  const transporte = criarTransporteDiag((destino) => {
    if (isDiagUploadHeld()) {
      pendingSend = true;
      return null;
    }
    const server = useServers.getState().servers.find((s) => destination(s) === destino && isOwnMachine(s));
    if (!server || isServerParked(server.id)) return null;
    const baseUrl = trimBase(baseOf(server));
    return baseUrl === UNCONFIRMED_BASE ? null : { baseUrl, token: server.token };
  });
  // A chave fica na máquina original, mesmo quando a rede local passa a responder.
  const ownActive = () => { const server = useServers.getState().active(); return server && isOwnMachine(server) ? server : undefined; };
  const registrar = (evento: EventoDiag, target?: string) => {
    const active = ownActive();
    let base: string;
    if (target === undefined) {
      if (!active) return;
      base = destination(active);
    } else {
      const route = trimBase(target);
      // Eventos do SSE trazem a rota usada; traduza para a identidade antes de enfileirar.
      const own = useServers.getState().servers.filter(isOwnMachine);
      const server = own.find((s) => destination(s) === route)
        ?? own.find((s) => trimBase(baseOf(s)) === route && route !== UNCONFIRMED_BASE);
      if (!server) return;
      base = destination(server);
    }
    if (!destinos.has(base)) {
      destinos.add(base);
      transporte.registrar(base, { evento: 'app.abriu', cli, seq: ++seq,
        ts: new Date().toISOString(), so: Platform.OS, navegador: 'Expo', vista: 'celular',
        versao: Constants.expoConfig?.version, detalhe: updateId ?? 'embutido' });
    }
    transporte.registrar(base, { ...evento, ...build, cliente: client, cli, seq: ++seq, ts: new Date().toISOString() });
  };
  configureDiag({ registrar, novoReq: () => `${cli}-${(++seq).toString(36)}` });
  // O motivo sai pelo envio comum, uma vez por motivo em cada abertura: as novas tentativas não enchem o diário.
  const replayFailures = new Set<string>();
  // Só a rede e o 5xx passam sozinhos e pedem nova tentativa pelo relógio; sem servidor ou rota, as inscrições
  // abaixo chamam de novo, e a recusa do servidor (4xx, confirmação errada) não melhora repetindo.
  let retryWanted = false;
  const replayFailed = (codigo: string, retry: boolean, classe?: string) => {
    if (retry) retryWanted = true;
    if (replayFailures.has(codigo)) return;
    replayFailures.add(codigo);
    registrar({ evento: 'app.crash_report_failed', nivel: 'aviso', codigo, classe });
  };
  let replayAttempt = 0;
  let replayTimer: ReturnType<typeof setTimeout> | undefined;
  const replay = () => {
    clearTimeout(replayTimer);
    retryWanted = false;
    void replayFatalError(sendFatal).catch(() => {
      // Só a leitura do registro guardado lança: ilegível não melhora sozinho, então não há nova tentativa.
      console.warn('fatal_error_diary_replay_failed');
      replayFailed('record_invalid', false);
      retryWanted = false;
    }).finally(() => {
      if (!retryWanted) return;
      // Sem isto, a queda que falhou ao sair só tentava de novo quando o servidor, a rota ou o primeiro plano mudassem.
      replayTimer = setTimeout(maybeReplay, UNREACHABLE_DELAYS_MS[Math.min(replayAttempt++, UNREACHABLE_DELAYS_MS.length - 1)]);
    });
  };
  const sendFatal = async (report: FatalErrorReport) => {
    const server = ownActive();
    if (!server || !server.token) return false;
    const base = trimBase(baseOf(server));
    if (base === UNCONFIRMED_BASE) return false;
    const event = {
      evento: 'js.fatal', nivel: 'erro', ts: report.timestamp, cli, seq: ++seq,
      codigo: report.name, tela: report.route, detalhe: report.message.slice(0, 300),
      pilha: (report.stack || report.componentStack).slice(0, 300),
      operacao: [report.metadata.runtime, report.metadata.updateId].filter(Boolean).join(' · '),
    };
    // A queda pode ter sido noutro binário: o runtime é o do relatório, nunca o do app que a reenvia.
    // A versão do app só vale quando a queda foi neste binário e nesta atualização; senão fica de fora.
    const sameBuild = (report.metadata.runtime ?? null) === (runtimeVersion ?? null) && (report.metadata.updateId ?? null) === (updateId ?? null);
    // A nativa traz a versão do binário que caiu, lida do próprio iOS.
    const versao = report.kind === 'native' ? report.metadata.version : sameBuild ? build.versao : undefined;
    const fatalBuild = { versao, runtime: report.metadata.runtime ?? undefined };
    const crash = { ...fatalTelemetryEvent(report), ...fatalBuild, cliente: client, cli, seq: ++seq };
    // A queda nativa não tem mensagem nem tela do JS: vai só a linha de códigos fechados.
    const eventos = report.kind === 'native' ? [crash] : [{ ...event, ...fatalBuild }, crash];
    let response: Response;
    try {
      response = await fetch(`${base}/api/diag`, {
        method: 'POST', headers: { 'Content-Type': 'application/json', Authorization: `Bearer ${server.token}` },
        body: JSON.stringify({ eventos }), signal: AbortSignal.timeout(8000),
      });
    } catch (e) {
      replayFailed(e instanceof Error ? e.name : 'erro', true, errorClass(e));
      return false;
    }
    if (!response.ok) { replayFailed(String(response.status), response.status >= 500); return false; }
    const ack: unknown = await response.json().catch(() => null);
    const recorded = !!ack && typeof ack === 'object' && 'gravadas' in ack && ack.gravadas === eventos.length;
    if (recorded) replayAttempt = 0;
    else replayFailed('ack_mismatch', false);
    return recorded;
  };
  const sendDiag = () => {
    if (isDiagUploadHeld()) {
      pendingSend = true;
      return;
    }
    void transporte.enviar();
  };
  const maybeReplay = () => {
    if (isDiagUploadHeld()) {
      pendingReplay = true;
      return;
    }
    replay();
  };
  maybeReplay();
  onFatalErrorStored(maybeReplay);
  // Só ao servidor ativo (o `registrar` sem destino); fora da tela não conta.
  let visibleSince: number | null = (AppState.currentState ?? 'active') === 'active' ? Date.now() : null;
  // Só minutos inteiros saem: o servidor arredonda cada evento, e idas curtas ao fundo somariam zero.
  let visibleRest = 0;
  let restSince: number | null = null;
  const visibleTime = () => {
    if (visibleSince === null) return;
    const now = Date.now();
    const elapsed = Math.max(0, now - visibleSince);
    const started = restSince ?? visibleSince;
    visibleRest = Math.min(visibleRest + elapsed, VISIBLE_EVERY_MS);
    visibleSince = now;
    const ms = visibleRest - (visibleRest % 60_000);
    visibleRest -= ms;
    restSince = visibleRest === 0 ? null : visibleRest <= elapsed ? now - visibleRest : started;
    if (ms > 0) registrar({ evento: 'app.visible_time', ms, started_at: new Date(started).toISOString() });
  };
  // A confirmação deste POST não se confunde com a baixa das entradas do diário.
  const settingsDay = new Map<string, string>();
  const inFlight = new Map<string, { server: Server }>();
  const snapshotTarget = () => {
    const server = ownActive();
    return server?.token && !isServerParked(server.id) && baseOf(server) !== UNCONFIRMED_BASE ? server : undefined;
  };
  const sameServer = (a: Server, b: Server | undefined) => !!b && a.id === b.id && a.token === b.token && destination(a) === destination(b);
  const settingsSnapshot = async (saved?: TelemetrySetting) => {
    const server = snapshotTarget();
    if (!settings || !server) return;
    const key = destination(server);
    // Dia já confirmado: só o dia novo ou um aceite salvo aqui (`saved`) pedem outra leitura.
    if (!saved && settingsDay.get(key)?.startsWith(`${server.id}:${new Date().toISOString().slice(0, 10)}:`)) return;
    const existing = inFlight.get(key);
    if (existing && sameServer(server, existing.server)) return;
    const flight = { server };
    inFlight.set(key, flight);
    const current = () => inFlight.get(key) === flight && sameServer(server, snapshotTarget());
    try {
      const state = saved ?? await getTelemetry(server);
      // Uma retenção iniciada enquanto o GET de consentimento estava em voo segura o POST automático.
      if (!saved && isDiagUploadHeld()) {
        pendingSettings = true;
        return;
      }
      const period = state?.snapshot_period;
      const covers = state?.consent_scope === SETTINGS_CONSENT_SCOPE || state?.consent_scope === TELEMETRY_CONSENT_SCOPE;
      if (!current() || !period || !covers || state.disabled_by) return;
      const ts = new Date().toISOString();
      const mark = `${server.id}:${ts.slice(0, 10)}:${period}`;
      if (settingsDay.get(key) === mark) return;
      const body: SettingsSnapshot = { ...settings(), cliente: client, ts, snapshot_period: period };
      const active = snapshotTarget();
      if (!active || !current()) return;
      const response = await fetch(`${trimBase(baseOf(active))}/api/telemetry`, {
        method: 'POST', headers: { 'Content-Type': 'application/json', Authorization: `Bearer ${active.token}` },
        body: JSON.stringify(body), signal: AbortSignal.timeout(8000),
      });
      if (!response.ok) {
        if (current() && response.status >= 500) console.warn('telemetry_settings_snapshot_failed');
        return;
      }
      const ack: unknown = await response.json();
      if (current() && ack && typeof ack === 'object' && 'snapshot_period' in ack && ack.snapshot_period === period) {
        settingsDay.set(key, mark);
      }
    } catch {
      // O próximo ciclo confere o aceite de novo, sem conservar os valores de uma captura recusada.
      if (current()) console.warn('telemetry_settings_snapshot_failed');
    } finally {
      if (inFlight.get(key) === flight) inFlight.delete(key);
    }
  };
  const maybeSettingsSnapshot = (saved?: TelemetrySetting) => {
    if (!saved && isDiagUploadHeld()) {
      pendingSettings = true;
      return;
    }
    void settingsSnapshot(saved);
  };
  setDiagHoldFlushListener(() => {
    if (pendingSettings) {
      pendingSettings = false;
      void settingsSnapshot();
    }
    if (pendingSend) {
      pendingSend = false;
      void transporte.enviar();
    }
    if (pendingReplay) {
      pendingReplay = false;
      replay();
    }
  });
  setTelemetrySavedListener((server, state) => {
    // Aceite novo em qualquer máquina vale a releitura dela; o envio imediato fica só para a ativa.
    settingsDay.delete(destination(server));
    inFlight.delete(destination(server));
    if (!sameServer(server, ownActive())) return;
    if (state.snapshot_period) void settingsSnapshot(state);
  });
  let lastRoute = '';
  const checkActiveRoute = () => {
    const s = snapshotTarget();
    const route = s ? JSON.stringify([s.id, destination(s), baseOf(s), s.token]) : '';
    if (route !== lastRoute) { lastRoute = route; maybeSettingsSnapshot(); }
  };
  checkActiveRoute();
  setInterval(() => {
    visibleTime();
    maybeSettingsSnapshot();
    // A leitura entra no mesmo envio.
    if (visibleSince !== null) void recordMemory('visible').finally(sendDiag);
    else sendDiag();
  }, VISIBLE_EVERY_MS);
  watchMemoryWarnings();
  useServers.subscribe(() => { checkActiveRoute(); sendDiag(); maybeReplay(); });
  // A rota confirmada é a primeira chance de mandar a queda guardada enquanto ela ainda não estava provada.
  subscribeRoutes(() => { checkActiveRoute(); sendDiag(); maybeReplay(); });
  const foregroundTracker = createForegroundReturnTracker(AppState.currentState ?? 'active');
  AppState.addEventListener('change', (estado) => {
    const { returnedFromBackground, enteredBackground } = foregroundTracker.onChange(estado);
    if (estado === 'active') { if (visibleSince === null) visibleSince = Date.now(); }
    else { visibleTime(); visibleSince = null; }
    registrar({ evento: estado === 'active' ? 'app.visivel' : 'app.oculto' });
    if (returnedFromBackground) {
      // Volta real do segundo plano: segura telemetria/diário enquanto lista e chat reconectam.
      holdDiagUploads();
      maybeSettingsSnapshot();
      sendDiag();
      maybeReplay();
      return;
    }
    if (enteredBackground) {
      // Ao ir para segundo plano, libera a espera e drena diário/telemetria/replay pendentes antes da suspensão.
      pendingSend = true;
      releaseDiagHold();
    }
  });
}
