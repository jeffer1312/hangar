import { acceptUpdateWarningsEm, getAtualizacaoEm, getAutoReportEm, getIdentificadorEm, getTelemetry, getUpdateNotesEm, iniciarAtualizacaoEm, knowsTelemetryScope, type TelemetrySetting, type UpdateAcceptResult } from './api';
import { isOwnMachine } from './machineImport';
import { errorClass, registrar as registerDiagnostic } from './diag';
import type { Server } from './servers';
import type { Atualizacao, AtualizacaoEstado, UpdateMode, UpdateNotes } from './types';
import * as m from './paraglide/messages';

export type UpdateHoldReason = 'branch' | 'mudancas' | 'rodando' | 'falta';
export type UpdateClassification = 'iniciar' | 'em_dia' | `travado:${UpdateHoldReason}`;
export type UpdateFollow = 'rodando' | 'esperando' | 'atualizado' | 'atualizado_manual' | 'falhou';

export type UpdateSnapshot = {
  atualizacao_disponivel?: boolean;
  pending_warning?: boolean;
  versoes?: Partial<Atualizacao['versoes']>;
  pre_voo?: Partial<Atualizacao['pre_voo']>;
  estado?: { fase?: string };
};

/** Versão nova de fato, ou disco à frente do processo; o aviso pendente sozinho não conta. */
export function hasRealUpdate(snapshot: UpdateSnapshot): boolean {
  const clean = (version: string | undefined) => version?.replace(/(?:-dirty)+$/, '');
  const disk = clean(snapshot.versoes?.repo);
  const live = clean(snapshot.versoes?.backend);
  return snapshot.atualizacao_disponivel === true || (disk !== undefined && live !== undefined && disk !== live);
}

/** Mesmo pré-voo do nativo; o canal do app local não participa das outras máquinas. */
export function classify(snapshot: UpdateSnapshot): UpdateClassification {
  // Aviso pendente pede a folha mesmo sem versão nova; quem decide se inicia é `afterAccept`.
  if (!hasRealUpdate(snapshot) && snapshot.pending_warning !== true) return 'em_dia';
  const pre = snapshot.pre_voo;
  // Aceitar o aviso não faz `git pull`: edição ou branch de trabalho não o seguram. Com versão nova, o `iniciar`
  // depois do aceite é que recusa, com o motivo.
  const warning = snapshot.pending_warning === true;
  if (!warning && pre?.branch_de_trabalho === true) return 'travado:branch';
  if (!warning && ((pre?.sujo ?? 0) > 0 || (pre?.ahead ?? 0) > 0 || pre?.divergiu === true)) return 'travado:mudancas';
  if (snapshot.estado?.fase === 'rodando') return 'travado:rodando';
  if (pre?.pode === false) return 'travado:falta';
  return 'iniciar';
}

function timestamp(value: string): { seconds: number; fraction: string } | null {
  const parts = /^(\d{4}-\d{2}-\d{2}[Tt]\d{2}:\d{2}:\d{2})(?:\.(\d{1,9}))?([Zz]|[+-]\d{2}:\d{2})$/.exec(value);
  if (!parts) return null;
  const seconds = Date.parse(`${parts[1]}${parts[3]}`);
  // O estado Python usa microssegundos; Date.parse sozinho perderia essa ordem.
  return Number.isFinite(seconds) ? { seconds, fraction: (parts[2] ?? '').padEnd(9, '0') } : null;
}

function afterBaseline(ts: string | undefined, baseline: string | null | undefined): boolean {
  if (baseline == null) return true;
  if (ts === undefined) return false;
  const current = timestamp(ts);
  const previous = timestamp(baseline);
  if (!current || !previous) return ts !== baseline;
  return current.seconds > previous.seconds || (current.seconds === previous.seconds && current.fraction > previous.fraction);
}

/** O desfecho precisa ser posterior ao GET anterior ao iniciar, independentemente do pid. */
export function follow(state: AtualizacaoEstado, baseTs?: string | null): UpdateFollow {
  if (state.fase === 'rodando') return 'rodando';
  if (state.fase !== 'pronto' || !afterBaseline(state.ts, baseTs)) return 'esperando';
  if (state.ok !== true) return 'falhou';
  return state.reiniciar_manual === true ? 'atualizado_manual' : 'atualizado';
}

/** A linha do relatório automático de uma falha, pelo que o servidor juntou ao estado. */
export function updateReportLine(state: AtualizacaoEstado | undefined): string | undefined {
  if (state?.relatorio === 'pendente') return m.update_report_pending();
  if (state?.relatorio) return m.update_report_sent({ code: state.relatorio });
  if (state?.relatorio_erro) return m.update_report_failed({ reason: state.relatorio_erro });
  return undefined;
}

export function ownUpdatableServers(list: readonly Server[]): Server[] {
  return list.filter((server) => isOwnMachine(server) && !server.disabled);
}

/** As máquinas próprias em que `isPending` vale para a leitura: uma pergunta só cobre todas.
 *  Falha de leitura vai ao diário com `failure` e a pergunta fica para a próxima abertura. */
async function unanswered<T, R>(list: readonly Server[], read: (server: Server) => Promise<T>, pending: (server: Server, answer: T) => R | undefined,
  failure: string): Promise<R[]> {
  const reads = await Promise.all(ownUpdatableServers(list).map((server) => read(server).then((answer) => ({ result: pending(server, answer) }), (error: unknown) => {
    registerDiagnostic({ evento: failure, nivel: 'aviso', codigo: error instanceof Error ? error.name : 'erro', classe: errorClass(error) }, server.baseUrl);
    return { result: undefined };
  })));
  return reads.flatMap(({ result }) => result === undefined ? [] : [result]);
}

/** Relatório automático sem resposta; servidor sem o recurso fica de fora. */
export function autoReportUnanswered(list: readonly Server[], fetcher?: typeof fetch): Promise<Server[]> {
  return unanswered(list, (server) => getAutoReportEm(server, fetcher), (server, answer) => answer === null ? server : undefined, 'auto_report.read_failed');
}

export type PendingTelemetry = { server: Server; shown: TelemetrySetting };

/** O GET vincula cada máquina ao aviso que ela pode receber, até a pessoa responder; `notice` é a máquina
 *  ligada pelo padrão que ainda não viu o cartão informativo. */
export function telemetryUnanswered(list: readonly Server[], fetcher?: typeof fetch): Promise<PendingTelemetry[]> {
  return unanswered(list, (server) => getTelemetry(server, fetcher), (server, shown) =>
    (shown?.consent === null || shown?.notice === true) && !shown.disabled_by && knowsTelemetryScope(shown.consent_scope) ? { server, shown } : undefined, 'telemetry.read_failed');
}

/** O que a pessoa aceitou na folha para uma máquina: os ids lidos e, com o aviso da migração, o modo. */
/** `incomplete`: as notas vieram sem os avisos da versão nova; aceita-se, e nada de `iniciar` por cima deles. */
export interface UpdateAcceptance { ids: string[]; mode?: UpdateMode; incomplete?: boolean }
export type AfterAccept = 'started' | 'start' | 'done';

/** `null` = servidor antigo, sem a rota: inicia como antes. Aceite gravado sem lançar inicia só com versão nova. */
export function afterAccept(accepted: UpdateAcceptResult | null | undefined, snapshot: UpdateSnapshot): AfterAccept {
  if (accepted === null) return 'start';
  if (accepted?.started) return 'started';
  return hasRealUpdate(snapshot) ? 'start' : 'done';
}

/** Aviso do alvo de agora que o modal não mostrou (versão publicada depois dele): lança, nada é aceito nem iniciado. */
export async function refuseUnseenWarnings(server: Server, acceptance: UpdateAcceptance | undefined, fetcher?: typeof fetch): Promise<void> {
  const notes = await getUpdateNotesEm(server, fetcher);
  const shown = acceptance?.ids ?? [];
  if (notes?.warnings?.some((warning) => !shown.includes(warning.id))) throw new Error(m.update_new_warnings());
  // O modal leu os avisos da versão nova e agora não deu: não há como saber se ela trouxe outro.
  if (notes?.incomplete && !acceptance?.incomplete) throw new Error(m.update_notes_failed());
}

/** Aceita os avisos e inicia conforme `afterAccept`; `null` = nada foi iniciado. Sem `snapshot`, relê o estado. */
export async function acceptAndStart(server: Server, acceptance: UpdateAcceptance | undefined, snapshot?: UpdateSnapshot,
  fetcher?: typeof fetch): Promise<{ ok: boolean; pid: number } | null> {
  await refuseUnseenWarnings(server, acceptance, fetcher);
  const accepted =acceptance?.ids.length ? await acceptUpdateWarningsEm(server, acceptance.ids, acceptance.mode, fetcher) : undefined;
  if (accepted?.started) return { ok: true, pid: accepted.pid! };
  const next = afterAccept(accepted, accepted === null ? {} : snapshot ?? await getAtualizacaoEm(server, false, fetcher));
  if (next === 'start' && acceptance?.incomplete) throw new Error(m.update_accept_incomplete());
  return next === 'start' ? iniciarAtualizacaoEm(server, fetcher) : null;
}

/** As máquinas próprias, uma por identidade; `last` vence como representante da dele. */
export async function distinctMachines(servers: readonly Server[], opts: Pick<UpdateAllOptions, 'last' | 'fetch'> = {}): Promise<Server[]> {
  return (await readMachines(servers, opts)).targets;
}

/** `offline`: já sabida fora do ar (`known`, sem pedido nenhum) ou sem resposta à identidade (rede ou prazo, não um status HTTP). */
async function readMachines(servers: readonly Server[], opts: Pick<UpdateAllOptions, 'last' | 'fetch'>
  & { known?: (serverId: string) => boolean; identifyMs?: number }): Promise<{ targets: Server[]; offline: Set<string> }> {
  const candidates = ownUpdatableServers(servers);
  const offline = new Set<string>();
  const identities = await Promise.all(candidates.map(async (server) => {
    // Sem a identidade, um endereço parado da mesma máquina que outro vivo (rede local e Tailscale) não se junta a ele e
    // aparece como linha própria fora do ar; aceito, porque o vivo segue na rodada.
    if (opts.known?.(server.id)) { offline.add(server.id); return ''; }
    try {
      const response = await getIdentificadorEm(server, opts.fetch, opts.identifyMs);
      return typeof response.identificador === 'string' ? response.identificador.trim() : '';
    } catch (error) {
      registerDiagnostic({ evento: 'update_all.identity_failed', nivel: 'aviso',
        codigo: error instanceof Error ? error.name : 'erro' }, server.baseUrl);
      // Resposta ilegível (SyntaxError) veio de quem atendeu: só rede e prazo contam como desligada.
      if (httpStatus(error) === undefined && !(error instanceof SyntaxError)) offline.add(server.id);
      return '';
    }
  }));
  const representatives = new Map<string, Server>();
  candidates.forEach((server, index) => {
    const identity = identities[index];
    if (identity && (!representatives.has(identity) || server.id === opts.last)) representatives.set(identity, server);
  });
  return { offline, targets: candidates.filter((server, index) => !identities[index] || representatives.get(identities[index]) === server) };
}

/** `version`: "no ar → nova", da busca feita aqui; vazia quando o servidor não informa as duas. */
export interface MachineNotes { server: Server; notes: UpdateNotes | null; version?: string }
/** `failed`: todas as que ficam de fora; `offline` é a parte delas que está fora do ar; `reasons`, o motivo das outras. */
export interface PreparedUpdateAll { run: MachineNotes[]; failed: Server[]; offline: Server[]; reasons?: Readonly<Record<string, string>> }

/** O que a consulta antes da folha achou em cada máquina, para a linha dela aparecer enquanto as outras respondem. */
export interface UpdateAllCheck {
  status: 'consultando' | 'disponivel' | 'em_dia' | 'travado' | 'fora_do_ar' | 'falhou';
  reason?: UpdateHoldReason;
  error?: string;
}

export interface PrepareUpdateAllOptions extends Pick<UpdateAllOptions, 'last' | 'fetch'> {
  /** Máquina que o app já sabe fora do ar: fica de fora sem pedido nenhum, em vez de esperar o prazo. */
  knownOffline?: (serverId: string) => boolean;
  onCheck?: (serverId: string, check: UpdateAllCheck) => void;
  /** As que seguem depois da identidade: endereços repetidos da mesma máquina saem da lista. */
  onTargets?: (servers: Server[]) => void;
}

function checkOf(snapshot: UpdateSnapshot): UpdateAllCheck {
  const classification = classify(snapshot);
  if (classification === 'iniciar') return { status: 'disponivel' };
  if (classification === 'em_dia') return { status: 'em_dia' };
  return { status: 'travado', reason: classification.slice(8) as UpdateHoldReason };
}

/** Avisos de cada máquina a atualizar; quem não responde fica de fora (`failed`), `null` = servidor antigo. */
export async function prepareUpdateAll(servers: readonly Server[], opts: PrepareUpdateAllOptions = {}): Promise<PreparedUpdateAll> {
  const report = (server: Server, check: UpdateAllCheck) => opts.onCheck?.(server.id, check);
  for (const server of ownUpdatableServers(servers)) {
    report(server, { status: opts.knownOffline?.(server.id) ? 'fora_do_ar' : 'consultando' });
  }
  // A folha espera todas as identidades antes de ler: máquina que não diz quem é em 5 s está fora.
  const { targets, offline } = await readMachines(servers, { ...opts, known: opts.knownOffline, identifyMs: 5000 });
  opts.onTargets?.(targets);
  const reasons: Record<string, string> = {};
  const leaveOut = (server: Server, error: string): null => {
    reasons[server.id] = error;
    report(server, { status: 'falhou', error });
    return null;
  };
  const read = await Promise.all(targets.map(async (server): Promise<MachineNotes | null> => {
    // Máquina desligada atrás de VPN não recusa a conexão: a busca esperaria o prazo inteiro e prenderia a folha.
    if (offline.has(server.id)) { report(server, { status: 'fora_do_ar' }); return null; }
    // Busca o alvo antes: sem isso os avisos podem ser os da versão anterior. Sem a busca, a máquina fica de fora como
    // falha, igual ao app nativo: a linha vermelha nunca é uma máquina que segue atualizando.
    let snapshot: Atualizacao;
    try {
      snapshot = await getAtualizacaoEm(server, true, opts.fetch);
    } catch (error) {
      registerDiagnostic({ evento: 'update_all.search_failed', nivel: 'aviso', codigo: error instanceof Error ? error.name : 'erro' }, server.baseUrl);
      return leaveOut(server, errorMessage(error));
    }
    try {
      const notes = await getUpdateNotesEm(server, opts.fetch);
      report(server, checkOf(snapshot));
      const v = snapshot.versao_legivel;
      return { server, notes, version: v?.backend && v.remoto ? `${v.backend} → ${v.remoto}` : '' };
    } catch (error) {
      registerDiagnostic({ evento: 'update_all.notes_failed', nivel: 'aviso',
        codigo: error instanceof Error ? error.name : 'erro' }, server.baseUrl);
      return leaveOut(server, m.update_notes_failed());
    }
  }));
  return { run: read.filter((entry): entry is MachineNotes => entry !== null), reasons,
    failed: targets.filter((_, index) => !read[index]), offline: targets.filter((server) => offline.has(server.id)) };
}

export interface UpdateAllState {
  status: 'consultando' | 'iniciando' | 'em_dia' | 'travado' | 'fora_do_ar' | UpdateFollow;
  reason?: UpdateHoldReason;
  error?: string;
  errorCode?: 'silent' | 'timeout';
  /** Campos originais do motor: passo, total, texto, erro e avisos. */
  state?: AtualizacaoEstado;
  preflight?: Atualizacao['pre_voo'];
  warnings: string[];
}

export interface UpdateAllOptions {
  /** Servidor da página PWA: seu reinício só começa depois das outras máquinas. */
  last?: string;
  /** Aceite da folha por id de servidor, gravado antes de iniciar cada máquina. */
  accept?: Readonly<Record<string, UpdateAcceptance>>;
  /** O que `prepareUpdateAll` já leu: as máquinas não são identificadas de novo e a busca não se repete. */
  prepared?: PreparedUpdateAll;
  fetch?: typeof fetch;
  now?: () => number;
  sleep?: (ms: number) => Promise<void>;
}

export interface UpdateAllResult { server: Server; state: UpdateAllState }

const POLL_MS = 2000;
const SILENT_READS = 300;
const FOLLOW_CEILING_MS = 30 * 60 * 1000;
/** O servidor tenta o relatório automático por até ~11 min quando o worker limita. */
const REPORT_WAIT_MS = 12 * 60 * 1000;
const errorMessage = (error: unknown): string => error instanceof Error ? error.message : String(error);
const httpStatus = (error: unknown): unknown =>
  typeof error === 'object' && error !== null && 'status' in error ? error.status : undefined;

/** Publica só representantes de máquinas distintas e devolve seus desfechos na ordem da lista. */
export async function updateAll(
  servers: readonly Server[],
  onChange: (serverId: string, state: UpdateAllState) => void,
  opts: UpdateAllOptions = {},
): Promise<UpdateAllResult[]> {
  const now = opts.now ?? (() => performance.now());
  const sleep = opts.sleep ?? ((ms) => new Promise<void>((resolve) => setTimeout(resolve, ms)));
  // Preparadas, as que chegam já são uma por máquina.
  const unique = opts.prepared ? ownUpdatableServers(servers) : await distinctMachines(servers, opts);
  const searched = new Set(opts.prepared?.run.map((entry) => entry.server.id));

  async function run(server: Server): Promise<UpdateAllResult> {
    let previous = '';
    const publish = (value: UpdateAllState): UpdateAllState => {
      const signature = JSON.stringify(value);
      if (signature !== previous) { previous = signature; onChange(server.id, value); }
      return value;
    };
    const finish = (value: UpdateAllState): UpdateAllResult => ({ server, state: publish(value) });
    publish({ status: 'consultando', warnings: [] });
    let snapshot: Atualizacao;
    try {
      // Buscada antes da folha: a leitura sem procurar traz o alvo daquela busca e o estado de agora.
      snapshot = await getAtualizacaoEm(server, !searched.has(server.id), opts.fetch);
    } catch (error) {
      return finish({ status: httpStatus(error) !== undefined ? 'falhou' : 'fora_do_ar', error: errorMessage(error), warnings: [] });
    }
    const classification = classify(snapshot);
    if (classification === 'em_dia') return finish({ status: 'em_dia', warnings: [] });
    if (classification !== 'iniciar') return finish({ status: 'travado', reason: classification.slice(8) as UpdateHoldReason,
      state: snapshot.estado, preflight: snapshot.pre_voo, warnings: [] });

    const baseTs = snapshot.estado.ts;
    const startedAt = now();
    publish({ status: 'iniciando', warnings: [] });
    // Aviso pendente sem aceite desta máquina: "em dia" esconderia a migração que segue pendente.
    if (snapshot.pending_warning === true && !opts.accept?.[server.id]) {
      return finish({ status: 'falhou', error: m.update_all_warning_not_accepted({ server: server.label }), warnings: [] });
    }
    try {
      if (!await acceptAndStart(server, opts.accept?.[server.id], snapshot, opts.fetch)) return finish({ status: 'em_dia', warnings: [] });
    } catch (error) {
      return finish({ status: 'falhou', error: errorMessage(error), warnings: [] });
    }
    let silent = 0;
    let failedAt: number | undefined;
    let failure: UpdateAllState | undefined;
    let latest: UpdateAllState = { status: 'esperando', warnings: [] };
    for (;;) {
      let waitReport = false;
      await sleep(POLL_MS);
      let value: UpdateAllState;
      try {
        const { estado: state } = await getAtualizacaoEm(server, false, opts.fetch);
        silent = 0;
        const status = follow(state, baseTs);
        value = { status, state, warnings: state.avisos ?? [] };
        if (status === 'falhou') value.error = state.erro?.replace(/\.+$/, '') || '?';
        const reportPending = status === 'falhou' && state.relatorio === 'pendente';
        if (reportPending) { failedAt ??= now(); failure = value; }
        waitReport = reportPending && now() - failedAt! < REPORT_WAIT_MS;
        if ((status === 'atualizado' || status === 'atualizado_manual' || status === 'falhou') && !waitReport) return finish(value);
      } catch (error) {
        const status = httpStatus(error);
        if (status === 401 || status === 403) {
          return finish({ status: 'falhou', error: errorMessage(error), state: latest.state, warnings: latest.warnings });
        }
        silent++;
        value = { ...latest, status: 'esperando', error: errorMessage(error) };
      }
      if (silent >= SILENT_READS || (now() - startedAt >= FOLLOW_CEILING_MS && !waitReport)) {
        // Já falhou e só esperava o relatório: o motivo da falha vale mais que o limite da espera.
        if (failure) return finish(failure);
        return finish({ status: 'falhou', errorCode: silent >= SILENT_READS ? 'silent' : 'timeout',
          state: value.state, warnings: value.warnings });
      }
      latest = publish(value);
    }
  }

  // O representante de last também fica para o fim quando outro endereço aponta à mesma máquina.
  const results = await Promise.all(unique.filter((server) => server.id !== opts.last).map(run));
  const last = unique.find((server) => server.id === opts.last);
  if (last) results.push(await run(last));
  return unique.map((server) => results.find((result) => result.server === server)!);
}
