import { afterEach, beforeEach, expect, it, vi } from 'vitest';

const disk = vi.hoisted(() => new Map<string, string>());
const state = vi.hoisted(() => ({
  own: false, invite: false,
  changed: undefined as (() => void) | undefined,
  foreground: undefined as ((state: string) => void) | undefined,
  unconfirmed: false,
  routes: undefined as (() => void) | undefined,
}));
vi.mock('@hangar/core', async (original) => {
  const core = await original<typeof import('@hangar/core')>();
  return { ...core,
    baseOf: (server: Parameters<typeof core.baseOf>[0]) => (state.unconfirmed ? core.UNCONFIRMED_BASE : core.baseOf(server)),
    subscribeRoutes: (fn: () => void) => { state.routes = fn; return () => {}; } };
});
vi.mock('../stores/prefs', () => ({ prefs: { getString: (key: string) => disk.get(key), set: (key: string, value: string) => disk.set(key, value) } }));
vi.mock('../stores/servers', () => ({ useServers: {
  getState: () => ({ servers: state.own ? [{ baseUrl: 'https://own.test', token: 'private-token' }] : [],
    active: () => state.own ? { baseUrl: 'https://own.test', token: 'private-token', invite: state.invite } : null }),
  subscribe: (fn: () => void) => { state.changed = fn; },
} }));
vi.mock('react-native', () => ({ Platform: { OS: 'ios' }, AppState: {
  addEventListener: (_: string, fn: (value: string) => void) => { state.foreground = fn; },
} }));
vi.mock('./appMemory', () => ({ recordMemory: async () => {}, watchMemoryWarnings: () => {} }));
vi.mock('expo-updates', () => ({ updateId: null, runtimeVersion: 'native-9' }));
vi.mock('expo-constants', () => ({ default: { expoConfig: { version: '0.1.0' } } }));
const report = { timestamp: '2026-10-18T10:26:00.000Z', name: 'TypeError', message: 'Cannot read property of undefined',
  route: '/s/[server]/[name]/activity', stack: 'Activity@main.jsbundle:1:99', componentStack: '',
  metadata: { platform: 'ios', runtime: 'native-2', updateId: 'ota-one' } };

beforeEach(() => {
  vi.resetModules(); vi.useFakeTimers();
  state.own = false; state.invite = false; state.changed = undefined; state.foreground = undefined; state.unconfirmed = false; state.routes = undefined;
  disk.clear(); disk.set('diagnostics.lastFatalError', JSON.stringify({ report, pending: true }));
});
afterEach(() => { vi.clearAllTimers(); vi.useRealTimers(); vi.restoreAllMocks(); });

it('espera credenciais próprias e confirma o diário depois do ACK do servidor', async () => {
  const fetch = vi.spyOn(globalThis, 'fetch').mockResolvedValue(new Response('{"gravadas":2}'));
  (await import('./diag')).iniciarDiag();
  await vi.advanceTimersByTimeAsync(0);
  expect(fetch).not.toHaveBeenCalled();
  state.own = true;
  state.changed?.();
  await vi.advanceTimersByTimeAsync(0);
  expect(fetch).toHaveBeenCalledWith('https://own.test/api/diag', expect.anything());
  const body = JSON.parse(fetch.mock.calls[0][1]!.body as string);
  expect(body.eventos).toEqual([expect.objectContaining({ evento: 'js.fatal', ts: report.timestamp,
    detalhe: report.message, pilha: report.stack, tela: report.route }), expect.anything()]);
  // A queda para a telemetria: só o nome do erro e o modelo da rota.
  const { cli, seq, ...crash } = body.eventos[1];
  expect(typeof cli).toBe('string'); expect(typeof seq).toBe('number');
  // A queda é de outro binário: o runtime vem do relatório dela, não do app que a reenvia.
  // A versão do app que reenvia não é a da queda: sem saber a dela, fica de fora.
  expect(crash).toEqual({ evento: 'app.crash', ts: report.timestamp, codigo: 'TypeError', tela: report.route, cliente: 'ios', runtime: 'native-2' });
  expect(body.eventos[0]).toMatchObject({ runtime: 'native-2' });
  expect(body.eventos[0]).not.toHaveProperty('versao');
  expect(JSON.stringify(body)).not.toContain('private-token');
  expect(JSON.parse(disk.get('diagnostics.lastFatalError')!).pending).toBe(false);
}, 20000);

it('não envia ao convidado e conserva o pendente em falha HTTP ou ACK inválido', async () => {
  state.own = true; state.invite = true;
  // Só as respostas do envio da queda; o aviso do motivo sai pelo envio comum e recebe a confirmação certa.
  const replies: Response[] = [];
  const fetch = vi.spyOn(globalThis, 'fetch').mockImplementation(async (_url, init) => {
    const eventos = JSON.parse((init as RequestInit).body as string).eventos as { evento: string }[];
    if (eventos.some((e) => e.evento === 'js.fatal')) return replies.shift() ?? new Response('{"gravadas":2}');
    return new Response(JSON.stringify({ gravadas: eventos.length }));
  });
  (await import('./diag')).iniciarDiag();
  await vi.advanceTimersByTimeAsync(0);
  expect(fetch).not.toHaveBeenCalled();
  state.invite = false;
  replies.push(new Response('{}', { status: 503 }));
  state.changed?.(); await vi.advanceTimersByTimeAsync(0);
  expect(JSON.parse(disk.get('diagnostics.lastFatalError')!).pending).toBe(true);
  // Só o js.fatal gravado: a queda também tem de chegar.
  replies.push(new Response('{"gravadas":1}'));
  state.changed?.(); await vi.advanceTimersByTimeAsync(0);
  expect(JSON.parse(disk.get('diagnostics.lastFatalError')!).pending).toBe(true);
  state.changed?.(); await vi.advanceTimersByTimeAsync(0);
  expect(JSON.parse(disk.get('diagnostics.lastFatalError')!).pending).toBe(false);
}, 20000);

it('a queda nativa do iPhone vai só como app.crash, com o sinal, os quadros do app e sem texto do aparelho', async () => {
  const native = { ...report, kind: 'native', name: 'SIGABRT', message: 'EXC_CRASH · SIGABRT', route: '', stack: 'Hangar+0x1a2b', componentStack: '',
    metadata: { platform: 'ios', version: '0.1.0', runtime: 'native-8' },
    native: { exceptionType: 10, signal: 6, terminationReason: 'Namespace SIGNAL, Code 6', exceptionClass: 'NSException', frames: ['Hangar+0x1a2b'] } };
  disk.set('diagnostics.lastFatalError', JSON.stringify({ report: native, pending: true }));
  state.own = true;
  const fetch = vi.spyOn(globalThis, 'fetch').mockResolvedValue(new Response('{"gravadas":1}'));
  (await import('./diag')).iniciarDiag();
  await vi.advanceTimersByTimeAsync(0);
  expect(fetch).toHaveBeenCalledWith('https://own.test/api/diag', expect.anything());
  const body = JSON.parse(fetch.mock.calls[0][1]!.body as string);
  expect(body.eventos).toHaveLength(1);
  const { cli, seq, ...crash } = body.eventos[0];
  expect(typeof cli).toBe('string'); expect(typeof seq).toBe('number');
  expect(crash).toEqual({ evento: 'app.crash', nivel: 'erro', ts: report.timestamp, codigo: 'native_crash', exit: 'sigabrt', frames: 'Hangar+0x1a2b', cliente: 'ios', runtime: 'native-8', versao: '0.1.0' });
  for (const text of ['Namespace', 'NSException', 'SIGABRT']) expect(JSON.stringify(body)).not.toContain(text);
  expect(JSON.parse(disk.get('diagnostics.lastFatalError')!).pending).toBe(false);
}, 20000);

it('a queda que falhou ao sair tenta de novo sozinha, sem esperar outra mudança no app', async () => {
  state.own = true;
  const fetch = vi.spyOn(globalThis, 'fetch').mockRejectedValueOnce(new TypeError('Network request failed'))
    .mockImplementation(async (_url, init) => new Response(JSON.stringify({ gravadas: JSON.parse((init as RequestInit).body as string).eventos.length })));
  (await import('./diag')).iniciarDiag();
  await vi.advanceTimersByTimeAsync(0);
  expect(JSON.parse(disk.get('diagnostics.lastFatalError')!).pending).toBe(true);
  await vi.advanceTimersByTimeAsync(10_000);
  expect(fetch.mock.calls.filter(([, init]) => ((init as RequestInit).body as string).includes('js.fatal')).length).toBe(2);
  expect(JSON.parse(disk.get('diagnostics.lastFatalError')!).pending).toBe(false);
}, 20000);

it('o envio da queda que falha deixa o motivo no diário, uma vez por motivo', async () => {
  state.own = true;
  const fetch = vi.spyOn(globalThis, 'fetch').mockImplementation(async (_url, init) => {
    const eventos = JSON.parse((init as RequestInit).body as string).eventos as { evento: string }[];
    return eventos.some((e) => e.evento === 'js.fatal') ? new Response('{}', { status: 503 }) : new Response(JSON.stringify({ gravadas: eventos.length }));
  });
  (await import('./diag')).iniciarDiag();
  await vi.advanceTimersByTimeAsync(60_000);
  const failures = fetch.mock.calls.flatMap(([, init]) => JSON.parse((init as RequestInit).body as string).eventos)
    .filter((e: { evento: string }) => e.evento === 'app.crash_report_failed');
  expect(failures).toEqual([expect.objectContaining({ nivel: 'aviso', codigo: '503' })]);
  expect(JSON.parse(disk.get('diagnostics.lastFatalError')!).pending).toBe(true);
}, 20000);

it('recusa que não passa sozinha (4xx ou confirmação errada) não tenta de novo pelo relógio', async () => {
  state.own = true;
  for (const reply of [() => new Response('{}', { status: 403 }), () => new Response('{"gravadas":0}')]) {
    vi.resetModules();
    disk.set('diagnostics.lastFatalError', JSON.stringify({ report, pending: true }));
    const fetch = vi.spyOn(globalThis, 'fetch').mockImplementation(async (_url, init) => {
      const eventos = JSON.parse((init as RequestInit).body as string).eventos as { evento: string }[];
      return eventos.some((e) => e.evento === 'js.fatal') ? reply() : new Response(JSON.stringify({ gravadas: eventos.length }));
    });
    (await import('./diag')).iniciarDiag();
    await vi.advanceTimersByTimeAsync(120_000);
    expect(fetch.mock.calls.filter(([, init]) => ((init as RequestInit).body as string).includes('js.fatal'))).toHaveLength(1);
    fetch.mockRestore();
  }
}, 20000);

it('registro de queda ilegível deixa o motivo no diário e não fica tentando de novo', async () => {
  state.own = true;
  disk.set('diagnostics.lastFatalError', '{"report":{}}');
  const warn = vi.spyOn(console, 'warn').mockImplementation(() => {});
  const fetch = vi.spyOn(globalThis, 'fetch').mockImplementation(async (_url, init) =>
    new Response(JSON.stringify({ gravadas: JSON.parse((init as RequestInit).body as string).eventos.length })));
  (await import('./diag')).iniciarDiag();
  await vi.advanceTimersByTimeAsync(30_000);
  const failures = fetch.mock.calls.flatMap(([, init]) => JSON.parse((init as RequestInit).body as string).eventos)
    .filter((e: { evento: string }) => e.evento === 'app.crash_report_failed');
  expect(failures).toEqual([expect.objectContaining({ codigo: 'record_invalid' })]);
  expect(warn).toHaveBeenCalledWith('fatal_error_diary_replay_failed');
  expect(vi.getTimerCount()).toBeLessThanOrEqual(1);
}, 20000);

it('a queda guardada enquanto a rota não está provada vai quando a rota é confirmada', async () => {
  state.own = true; state.unconfirmed = true;
  const fetch = vi.spyOn(globalThis, 'fetch').mockResolvedValue(new Response('{"gravadas":2}'));
  (await import('./diag')).iniciarDiag();
  await vi.advanceTimersByTimeAsync(0);
  expect(fetch).not.toHaveBeenCalledWith('https://own.test/api/diag', expect.anything());
  state.unconfirmed = false;
  state.routes?.();
  await vi.advanceTimersByTimeAsync(0);
  expect(fetch).toHaveBeenCalledWith('https://own.test/api/diag', expect.anything());
}, 20000);
