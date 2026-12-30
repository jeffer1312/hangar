import { afterEach, describe, expect, it, vi } from 'vitest';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { configureApi, _resetApiEnvForTests, type ApiEnv, type EventSourceLike } from './apiEnv';
import { configureDiag, _resetDiagForTests } from './diag';
import { getLocale, overwriteGetLocale } from './paraglide/runtime';
import * as m from './paraglide/messages';
import {
  _resetStatusEventRejectsForTests, connectFailureText, connectStageView, fitBands, getStatus, healthOf, statusBands, openStatusStream, parseStatusEvent, type StatusBandPoint, type StatusHealth,
  type StatusNamedUse, type StatusPart, type StatusPcBlock, type StatusSessionUse, type StatusShare,
  type StatusAppReport, type StatusAttention, type StatusAttentionTarget, type StatusConnectStage, type StatusConnectState, type StatusDeadSession,
  type StatusDirSize, type StatusDiskUse, type StatusExit, type StatusExitKind, type StatusExitsBlock, type StatusHostBlock,
  type StatusHourBucket, type StatusLeftoversBlock, type StatusMachine, type StatusMachineState, type StatusOutsideBlock,
  type StatusPoint, type StatusRouteStat, type StatusServerBlock, type StatusSessionsBlock, type StatusSeverity,
  type StatusSlowBlock, type StatusSnapshot, type StatusUpdateBlock, type StatusUpdateResult, type StatusUsage,
  type StatusWatchdogEvent, type StatusWatchdogKind,
} from './status';

// O contrato é o Rust: a fixture que o `hangar-api` serializa é lida daqui, sem cópia.
const FIXTURE = join(import.meta.dirname, '..', '..', '..', 'crates/hangar-api/tests/fixtures/status.json');
const fixture = (): Record<string, unknown> => JSON.parse(readFileSync(FIXTURE, 'utf8'));
// Os mesmos casos do resumo do ícone valem para a cópia em Rust do nativo.
const HEALTH_CASES = join(import.meta.dirname, 'statusHealth.fixtures.json');
type HealthCase = { name: string; snapshot: StatusSnapshot; expected: StatusHealth };

// Conferência em tempo de execução presa aos tipos: o `Shape<T>` obriga uma entrada por campo do tipo
// (e só eles), e campo opcional no tipo exige `opt(...)`. Assim um campo renomeado em qualquer dos
// lados quebra o teste.
type Check = (v: unknown, path: string) => string[];
type Opt = { opt: Check };
// `{} extends Pick<T, K>` e não `undefined extends T[K]`: com `-?` o TS tira o `undefined` de `T[K]`.
type Shape<T> = { [K in keyof T]-?: {} extends Pick<T, K> ? Opt : Check };

const prim = (kind: 'string' | 'number' | 'boolean'): Check => (v, p) => (typeof v === kind ? [] : [`${p}: esperava ${kind}`]);
const str = prim('string');
const num = prim('number');
const bool = prim('boolean');
const opt = (check: Check): Opt => ({ opt: check });
const enumOf = <T extends string>(all: Record<T, true>): Check => (v, p) =>
  (typeof v === 'string' && v in all ? [] : [`${p}: valor fora do enum (${String(v)})`]);
const list = (item: Check): Check => (v, p) =>
  (Array.isArray(v) ? v.flatMap((x, i) => item(x, `${p}[${i}]`)) : [`${p}: esperava lista`]);
const triple: Check = (v, p) =>
  (Array.isArray(v) && v.length === 3 ? v.flatMap((x, i) => num(x, `${p}[${i}]`)) : [`${p}: esperava 3 números`]);
function obj<T>(shape: Shape<T>): Check {
  return (v, p) => {
    if (!v || typeof v !== 'object' || Array.isArray(v)) return [`${p}: esperava objeto`];
    const rec = v as Record<string, unknown>;
    const spec = shape as unknown as Record<string, Check | Opt>;
    const errors = Object.keys(rec).filter((k) => !(k in spec)).map((k) => `${p}.${k}: campo que o tipo não tem`);
    for (const [k, s] of Object.entries(spec)) {
      if (typeof s === 'function') errors.push(...(k in rec ? s(rec[k], `${p}.${k}`) : [`${p}.${k}: obrigatório ausente`]));
      else if (k in rec) errors.push(...s.opt(rec[k], `${p}.${k}`));
    }
    return errors;
  };
}

const point = obj<StatusPoint>({ ts: str, v: num });
const usage = obj<StatusUsage>({ key: str, count: num, rss_bytes: opt(num), cpu_pct: opt(num) });
const disk = obj<StatusDiskUse>({ used: num, total: num });
const dir = obj<StatusDirSize>({ bytes: opt(num), computing: bool });
const share = obj<StatusShare>({ rss_bytes: num, cpu_pct: opt(num) });
const snapshot = obj<StatusSnapshot>({
  generated_at: str,
  server: opt(obj<StatusServerBlock>({
    version: str, commit: opt(str), pid: num, started_at: str, rss_bytes: num, cpu_pct: opt(num),
    rss_series: list(point), cpu_series: list(point), rss_avg_bytes: opt(num), cpu_avg_pct: opt(num),
  })),
  exits: opt(obj<StatusExitsBlock>({
    items: list(obj<StatusExit>({
      ts: str, kind: enumOf<StatusExitKind>({ crash: true, update: true, requested: true }),
      cause: opt(str), from: opt(str), to: opt(str), error_lines: list(str),
    })),
  })),
  update: opt(obj<StatusUpdateBlock>({
    channel: str, installed: str, available: opt(str), last_check: opt(str),
    last_result: opt(obj<StatusUpdateResult>({ ts: str, ok: bool, step: opt(str) })),
  })),
  machines: opt(list(obj<StatusMachine>({
    id: str, label: str, this_machine: bool,
    state: enumOf<StatusMachineState>({ ok: true, down: true, unknown: true }),
    down_since: opt(str), latency_ms: opt(num), server_version: opt(str), outdated: bool, lan: bool,
    app: opt(obj<StatusAppReport>({ version: str, rss_bytes: num, cpu_pct: num, platform: str, host: str })),
  }))),
  sessions: opt(obj<StatusSessionsBlock>({
    open: num, by_provider: list(usage), by_process: list(usage),
    dead: list(obj<StatusDeadSession>({ name: str, cause: str })),
    asleep: num, queued: num, oldest_queued_secs: opt(num),
    items: opt(list(obj<StatusSessionUse>({
      name: str, provider: str, headless: bool, asleep: bool, state: str, rss_bytes: opt(num), cpu_pct: opt(num),
      created_at: opt(str), cpu_series: list(num),
    }))),
  })),
  slow: opt(obj<StatusSlowBlock>({
    hours: list(obj<StatusHourBucket>({ hour_start: str, slow: num, errors: num })),
    top_routes: list(obj<StatusRouteStat>({ route: str, count: num, worst_ms: opt(num), last_code: num })),
    watchdog: list(obj<StatusWatchdogEvent>({
      ts: str, kind: enumOf<StatusWatchdogKind>({ late: true, withheld: true }), ms: opt(num),
    })),
  })),
  host: opt(obj<StatusHostBlock>({
    mem_total: num, mem_available: num, swap_total: num, swap_used: num, load: opt(triple), cpus: num,
    disk_home: disk, disk_tmp: opt(disk), dir_hangar: dir, dir_build_cache: dir, cpu_pct: opt(num),
  })),
  outside: opt(obj<StatusOutsideBlock>({
    connect: opt(obj<StatusConnectState>({
      enabled: bool, running: bool, error: opt(str),
      stage: opt(obj<StatusConnectStage>({ step: str, done_bytes: opt(num), total_bytes: opt(num), code: opt(str), at: opt(str) })),
    })), funnel: opt(bool), keyring_locked: opt(bool),
  })),
  leftovers: opt(obj<StatusLeftoversBlock>({ tmux_orphans: opt(list(str)), cano_orphans: opt(num) })),
  pc: opt(obj<StatusPcBlock>({
    hangar: share, agents: share, rest: share,
    hangar_parts: list(obj<StatusPart>({ key: str, count: num, rss_bytes: opt(num), cpu_pct: opt(num), cpu_series: list(num) })),
    rest_top: list(obj<StatusNamedUse>({ name: str, rss_bytes: num })),
    cpu_history: list(obj<StatusBandPoint>({ ts: str, hangar: num, agents: num, rest: num })),
  })),
  attention: list(obj<StatusAttention>({
    severity: enumOf<StatusSeverity>({ bad: true, warn: true }),
    code: str,
    target: enumOf<StatusAttentionTarget>({
      server: true, exits: true, machines: true, sessions: true, slow: true, host: true, outside: true,
    }),
    args: list(str),
  })),
});

const MINIMAL = { generated_at: '2026-11-17T14:23:05Z', attention: [] };
const BLOCKS = ['server', 'exits', 'update', 'machines', 'sessions', 'slow', 'host', 'outside', 'leftovers', 'pc'] as const;

const target = { id: 'b', label: 'Servidor B', baseUrl: 'https://b.test', token: 'token-b' };
function stubSource(): EventSourceLike {
  return { addEventListener() {}, close() {}, onerror: null, onopen: null, readyState: 0 };
}
function setup(origin: string | null) {
  const create = vi.fn<ApiEnv['createEventSource']>(() => stubSource());
  configureApi({ getBaseUrl: () => 'https://a.test', getToken: () => 'token-a', onUnauthorized() {}, origin, createEventSource: create });
  return create;
}
afterEach(() => { vi.restoreAllMocks(); _resetApiEnvForTests(); });

describe('retrato de status: contrato C1', () => {
  it('a fixture do Rust tem todos os blocos e casa com o tipo', () => {
    const raw = fixture();
    for (const block of BLOCKS) expect(raw[block], block).toBeDefined();
    expect(snapshot(raw, '$')).toEqual([]);
  });

  it('campo renomeado ou enum novo no Rust aparece na conferência', () => {
    const raw = fixture() as { server: Record<string, unknown>; exits: { items: { kind: string }[] } };
    raw.server.rss = raw.server.rss_bytes;
    delete raw.server.rss_bytes;
    raw.exits.items[0].kind = 'killed';
    expect(snapshot(raw, '$')).toEqual([
      '$.server.rss: campo que o tipo não tem',
      '$.server.rss_bytes: obrigatório ausente',
      '$.exits.items[0].kind: valor fora do enum (killed)',
    ]);
  });

  it('o retrato mínimo é válido e chega com os blocos ausentes', () => {
    expect(snapshot(MINIMAL, '$')).toEqual([]);
    const snap = parseStatusEvent(JSON.stringify(MINIMAL));
    expect(snap).toEqual(MINIMAL);
    for (const block of BLOCKS) expect(snap?.[block], block).toBeUndefined();
  });

  it('evento que não é retrato vira null', () => {
    expect(parseStatusEvent('')).toBeNull();
    expect(parseStatusEvent('{')).toBeNull();
    expect(parseStatusEvent('null')).toBeNull();
    expect(parseStatusEvent('{"attention":[]}')).toBeNull();
    expect(parseStatusEvent('{"generated_at":"x"}')).toBeNull();
  });

  it('quadro descartado vai ao diário, uma vez por tipo de falha', () => {
    const registrar = vi.fn();
    configureDiag({ registrar, novoReq: () => '' });
    _resetStatusEventRejectsForTests();
    try {
      parseStatusEvent('{');
      parseStatusEvent('{"x"');
      parseStatusEvent('null');
      parseStatusEvent('{"attention":[]}');
      parseStatusEvent(JSON.stringify(MINIMAL));
      expect(registrar.mock.calls.map(([ev]) => ev)).toEqual([
        { evento: 'status.evento_invalido', nivel: 'aviso', codigo: 'json_invalido' },
        { evento: 'status.evento_invalido', nivel: 'aviso', codigo: 'nao_objeto' },
        { evento: 'status.evento_invalido', nivel: 'aviso', codigo: 'sem_campos_raiz' },
      ]);
    } finally {
      _resetDiagForTests();
    }
  });
});

describe('healthOf: resumo do ícone', () => {
  const cases = JSON.parse(readFileSync(HEALTH_CASES, 'utf8')) as HealthCase[];

  it('os casos compartilhados são retratos válidos', () => {
    expect(cases.length).toBeGreaterThan(0);
    for (const c of cases) expect(snapshot(c.snapshot, c.name)).toEqual([]);
  });

  it.each(cases.map((c) => [c.name, c] as const))('%s', (_name, c) => {
    expect(healthOf(c.snapshot)).toEqual(c.expected);
  });

  it('a queda passada nunca entra no número, mesmo sozinha entre avisos sérios', () => {
    const crash: StatusAttention = { severity: 'bad', code: 'exits_crash', target: 'exits', args: ['3'] };
    expect(healthOf({ ...MINIMAL, attention: [crash, crash] })).toEqual({ bad: 0, warn: 2, glow: 'ok' });
  });
});

describe('getStatus e openStatusStream', () => {
  it('getStatus pede /api/status no servidor escolhido com o token dele', async () => {
    setup(null);
    const fetch = vi.spyOn(globalThis, 'fetch').mockResolvedValueOnce(new Response(JSON.stringify(MINIMAL)));
    const snap = await getStatus(target);
    const [url, init] = fetch.mock.calls[0];
    expect(url).toBe('https://b.test/api/status');
    expect(init?.method ?? 'GET').toBe('GET');
    expect(new Headers(init?.headers).get('Authorization')).toBe('Bearer token-b');
    expect(snap).toEqual(MINIMAL);
    expect(snap.server).toBeUndefined();
  });

  it('a versão leve pede ?light=1 no retrato e no stream', async () => {
    let create = setup(null);
    const fetch = vi.spyOn(globalThis, 'fetch').mockResolvedValueOnce(new Response(JSON.stringify(MINIMAL)));
    await getStatus(target, { light: true });
    expect(fetch.mock.calls[0][0]).toBe('https://b.test/api/status?light=1');
    openStatusStream(target, 'diag-x', { light: true });
    const parsed = new URL(create.mock.calls[0][0]);
    expect(parsed.searchParams.get('light')).toBe('1');
    expect(parsed.searchParams.get('token')).toBe('token-b');

    create = setup('https://b.test');
    openStatusStream(target, '', { light: true });
    expect(create.mock.calls[0][0]).toBe('https://b.test/api/status/events?light=1');
  });

  it('o nível do ícone vai junto do leve, que é o que o servidor antigo entende', async () => {
    const create = setup('https://b.test');
    const fetch = vi.spyOn(globalThis, 'fetch').mockImplementation(async () => new Response(JSON.stringify(MINIMAL)));
    await getStatus(target, { light: true, icon: true });
    expect(new URL(String(fetch.mock.calls[0][0]), 'https://b.test').search).toBe('?light=1&icon=1');
    openStatusStream(target, '', { light: true, icon: true });
    expect(create.mock.calls[0][0]).toBe('https://b.test/api/status/events?light=1&icon=1');
    // Sozinho não vale: o completo não vira o do ícone.
    await getStatus(target, { icon: true });
    expect(new URL(String(fetch.mock.calls[1][0]), 'https://b.test').search).toBe('');
  });

  it('fora da origem, o stream leva token e diag_req; na mesma origem, vai com cookie', () => {
    let create = setup('https://app.test');
    openStatusStream(target, 'diag-x');
    const [url, opts] = create.mock.calls[0];
    const parsed = new URL(url);
    expect(`${parsed.origin}${parsed.pathname}`).toBe('https://b.test/api/status/events');
    expect(parsed.searchParams.get('token')).toBe('token-b');
    expect(parsed.searchParams.get('diag_req')).toBe('diag-x');
    expect(opts.withCredentials).toBe(false);

    create = setup('https://b.test');
    openStatusStream(target, '');
    expect(create.mock.calls[0][0]).toBe('https://b.test/api/status/events');
    expect(create.mock.calls[0][1].withCredentials).toBe(true);
  });
});

// Os mesmos casos de `bands_round_to_half_a_percent_and_never_pass_one_turn` (desktop-native/src/app/status/model.rs).
describe('fitBands', () => {
  it('bordas em passos de 0,5 % e nunca mais de uma volta', () => {
    const thirds = fitBands([0.6, 0.6, 0.6]);
    [0.335, 0.33, 0.335].forEach((v, i) => expect(thirds[i]).toBeCloseTo(v, 9));
    expect(thirds.reduce((a, b) => a + b, 0)).toBeLessThanOrEqual(1 + 1e-9);
    // O ruído abaixo de meio ponto dá as mesmas frações: o anel não reanima.
    expect(fitBands([0.101, 0.25, 0.15])).toEqual(fitBands([0.1, 0.25, 0.15]));
    expect(fitBands([0.11, 0.25, 0.15])).not.toEqual(fitBands([0.1, 0.25, 0.15]));
  });

  it('valor não finito ou negativo vira zero', () => {
    expect(fitBands([Number.NaN, -0.2, Number.POSITIVE_INFINITY])).toEqual([0, 0, 0]);
    [0, 0.25, 0.1].forEach((v, i) => expect(fitBands([Number.NaN, 0.25, 0.1])[i]).toBeCloseTo(v, 9));
  });
});

describe('statusBands', () => {
  const host = (total: number, available: number, cpu?: number) => ({ mem_total: total, mem_available: available, cpu_pct: cpu }) as StatusHostBlock;
  const share = (rss_bytes: number, cpu_pct?: number): StatusShare => ({ rss_bytes, cpu_pct });

  it('faixas sobre a memória total e a CPU da máquina', () => {
    const pc = { hangar: share(100, 2), agents: share(250, 20), rest: share(150, 8) } as StatusPcBlock;
    const bands = statusBands({ host: host(1000, 500, 30), pc })!;
    [0.1, 0.25, 0.15].forEach((v, i) => expect(bands.mem[i]).toBeCloseTo(v, 9));
    [0.02, 0.2, 0.08].forEach((v, i) => expect(bands.cpu[i]).toBeCloseTo(v, 9));
  });

  it('passou da volta: encolhe na proporção; sem faixas, o uso todo em Resto; sem máquina, null', () => {
    const pc = { hangar: share(600), agents: share(600, 90), rest: share(600, 50) } as StatusPcBlock;
    const over = statusBands({ host: host(1000, 0), pc })!;
    [0.335, 0.33, 0.335].forEach((v, i) => expect(over.mem[i]).toBeCloseTo(v, 9));
    [0, 0.645, 0.355].forEach((v, i) => expect(over.cpu[i]).toBeCloseTo(v, 9));
    const old = statusBands({ host: host(1000, 400, 33.3) })!;
    [0, 0, 0.6].forEach((v, i) => expect(old.mem[i]).toBeCloseTo(v, 9));
    [0, 0, 0.335].forEach((v, i) => expect(old.cpu[i]).toBeCloseTo(v, 9));
    expect(statusBands({ host: host(0, 0) })).toBeNull();
    expect(statusBands({})).toBeNull();
  });
});

describe('connectFailureText: código da ligação no aviso da tela Status', () => {
  it('traduz o código conhecido e deixa o resto de fora', () => {
    expect(connectFailureText('connect_certificate_timeout')).toBe(m.connect_failed_certificate());
    expect(connectFailureText('porta 8768 ocupada')).toBeUndefined();
    expect(connectFailureText('constructor')).toBeUndefined();
  });
});

describe('connectStageView: passo da ligação ao Connect', () => {
  const MIB = 1024 * 1024;
  const progressOf = (view: ReturnType<typeof connectStageView>) => view.kind === 'working' ? view.progress : undefined;
  const locale = getLocale();
  afterEach(() => overwriteGetLocale(() => locale));

  it('nome do servidor que coincide com propriedade herdada não vira texto', () => {
    overwriteGetLocale(() => 'pt');
    expect(connectStageView({ step: 'constructor' })).toEqual({ kind: 'working', text: 'Ligando…' });
    expect(connectStageView({ step: 'failed', code: 'toString', at: 'constructor' })).toEqual({ kind: 'failed', text: 'Algo deu errado ao ligar o Connect.' });
  });

  it('passo em andamento vira "Ligando: <passo>…", sem barra', () => {
    overwriteGetLocale(() => 'pt');
    expect(connectStageView({ step: 'certificate' })).toEqual({ kind: 'working', text: 'Ligando: Emitindo o certificado…' });
    expect(connectStageView({ step: 'tunnel_login' })).toEqual({ kind: 'working', text: 'Ligando: Abrindo o túnel…' });
  });

  it('download com total ganha barra e MB com uma casa', () => {
    overwriteGetLocale(() => 'pt');
    expect(connectStageView({ step: 'downloading_caddy', done_bytes: 12 * MIB, total_bytes: 40 * MIB })).toEqual({
      kind: 'working', text: 'Ligando: Baixando o Caddy…', progress: { fraction: 0.3, text: '12,0 de 40,0 MB' },
    });
    overwriteGetLocale(() => 'en');
    expect(progressOf(connectStageView({ step: 'downloading_caddy', done_bytes: 12.25 * MIB, total_bytes: 40 * MIB }))?.text).toBe('12.3 of 40.0 MB');
  });

  it('download sem total não inventa barra; byte além do total não passa de cheio', () => {
    overwriteGetLocale(() => 'pt');
    expect(connectStageView({ step: 'downloading_caddy', done_bytes: 5 * MIB })).toEqual({ kind: 'working', text: 'Ligando: Baixando o Caddy…' });
    expect(progressOf(connectStageView({ step: 'downloading_caddy', done_bytes: 41 * MIB, total_bytes: 40 * MIB }))?.fraction).toBe(1);
  });

  it('passo desconhecido (servidor mais novo) mostra o "Ligando…" genérico', () => {
    overwriteGetLocale(() => 'pt');
    expect(connectStageView({ step: 'warming_up' })).toEqual({ kind: 'working', text: 'Ligando…' });
  });

  it('pronto não pede linha própria', () => {
    expect(connectStageView({ step: 'ready' })).toEqual({ kind: 'ready' });
  });

  it('falha traduz o código e diz o passo em que parou, pelo `at` do servidor', () => {
    overwriteGetLocale(() => 'pt');
    // O túnel caiu enquanto o certificado saía: o passo vem do servidor, não da família do código.
    expect(connectStageView({ step: 'failed', code: 'connect_tunnel_down', at: 'certificate' })).toEqual({
      kind: 'failed', text: m.connect_failed_tunnel_down(), at: 'Parou em: Emitindo o certificado',
    });
  });

  it('falha sem `at` (servidor antigo) ou com passo desconhecido mostra só o erro', () => {
    overwriteGetLocale(() => 'pt');
    const text = m.connect_failed_certificate();
    expect(connectStageView({ step: 'failed', code: 'connect_certificate_timeout' })).toEqual({ kind: 'failed', text });
    expect(connectStageView({ step: 'failed', code: 'connect_certificate_timeout', at: 'warming_up' })).toEqual({ kind: 'failed', text });
  });

  it('cada código do servidor cai no texto da sua família', () => {
    const cases: [string, string][] = [
      ['connect_download_failed', m.connect_failed_download()],
      ['connect_binary_hash', m.connect_failed_binary()],
      ['connect_binary_missing', m.connect_failed_binary()],
      ['connect_binary_write_failed', m.connect_failed_write()],
      ['connect_private_failed', m.connect_failed_write()],
      ['connect_path_invalid', m.connect_failed_write()],
      ['connect_platform_unsupported', m.connect_failed_platform()],
      ['connect_program_blocked', m.connect_failed_program_blocked()],
      ['connect_program_missing', m.connect_failed_program_missing()],
      ['connect_start_failed', m.connect_failed_start()],
      ['connect_leftover_alive', m.connect_failed_start()],
      ['connect_child_failed', m.connect_failed_start()],
      ['connect_child_down', m.connect_failed_start()],
      ['connect_taskkill_missing', m.connect_failed_start()],
      ['connect_state_unreadable', m.connect_failed_start()],
      ['connect_service_invalid', m.connect_failed_start()],
      ['connect_port_is_main', m.connect_failed_port()],
      ['connect_port_busy', m.connect_failed_port()],
      ['connect_tunnel_login_refused', m.connect_failed_tunnel_login()],
      ['connect_tunnel_proxy_refused', m.connect_failed_tunnel_proxy()],
      ['connect_tunnel_down', m.connect_failed_tunnel_down()],
      ['connect_certificate_timeout', m.connect_failed_certificate()],
      ['connect_outside_unreachable', m.connect_failed_outside()],
      ['connect_algo_novo', m.connect_failed_generic()],
    ];
    for (const [code, text] of cases) expect(connectStageView({ step: 'failed', code }), code).toEqual({ kind: 'failed', text });
    expect(connectStageView({ step: 'failed' })).toEqual({ kind: 'failed', text: m.connect_failed_generic() });
  });
});
