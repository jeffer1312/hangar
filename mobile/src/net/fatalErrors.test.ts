import { afterEach, beforeEach, expect, it, vi } from 'vitest';

const disk = vi.hoisted(() => new Map<string, string>());
const storage = vi.hoisted(() => ({ fail: false }));
vi.mock('../stores/prefs', () => ({ prefs: {
  getString: (key: string) => disk.get(key),
  set: (key: string, value: string) => { if (storage.fail) throw Error('storage-failed'); disk.set(key, value); },
} }));

beforeEach(() => { disk.clear(); storage.fail = false; vi.resetModules(); });
afterEach(() => { vi.useRealTimers(); });

async function boot() {
  const errors = await import('./fatalErrors');
  let handler = (_error: unknown, _fatal?: boolean) => {};
  let decorator: ((data: any) => any) | undefined;
  let listener: ((data: any) => void) | undefined;
  const original = vi.fn((_error: unknown, _fatal?: boolean) => {});
  const runtime = {
    errorUtils: { getGlobalHandler: () => original, setGlobalHandler: (next: typeof handler) => { handler = next; } },
    exceptions: { unstable_setExceptionDecorator: (next: typeof decorator) => { decorator = next; } },
    registerExceptionListener: (next: typeof listener) => { listener = next; },
    metadata: { platform: 'ios', version: '0.1.0', runtime: 'native-2', updateId: 'ota-one' },
  };
  errors.installFatalErrorCapture(runtime);
  return { errors, runtime, original, report: (error: unknown, fatal = true) => handler(error, fatal),
    decorate: (data: any) => decorator?.(data), native: (data: any) => listener?.(data) };
}

it('grava antes de encadear o fatal original e recupera após reiniciar o JS', async () => {
  const app = await boot();
  app.errors.setFatalErrorRoute(['s', '[server]', '[name]', 'activity']);
  const error = Object.assign(new TypeError("Cannot read properties of undefined (reading 'map')"), {
    stack: 'TypeError: private-message\n    at SubagentLive (file:///private/app/main.jsbundle:1:9234)',
    componentStack: '\n    at Activity (file:///private/app/main.jsbundle:1:4567)',
  });
  app.original.mockImplementation(() => {
    expect(app.errors.readFatalErrorState()?.report.route).toBe('/s/[server]/[name]/activity');
    throw Error('native-abort');
  });
  expect(() => app.report(error)).toThrow('native-abort');
  expect(app.original).toHaveBeenCalledWith(error, true);
  vi.resetModules();
  const recovered = (await import('./fatalErrors')).readFatalErrorState()?.report;
  expect(recovered).toMatchObject({ name: 'TypeError', metadata: { runtime: 'native-2', updateId: 'ota-one' },
    stack: '    at SubagentLive (main.jsbundle:1:9234)', componentStack: '    at Activity (main.jsbundle:1:4567)' });
  expect(recovered?.message).toContain('Cannot read properties of undefined');
  expect(JSON.stringify(recovered)).not.toContain('private-message');
});

it('captura fatal do React e da esteira nativa sem alterar o relatório original', async () => {
  const app = await boot();
  const data = { isFatal: true, name: 'Error', message: 'Maximum update depth exceeded.',
    componentStack: '\n    at Activity (main.jsbundle:1:45)',
    stack: [{ methodName: 'Activity', file: 'file:///private/main.jsbundle', lineNumber: 1, column: 45 }] };
  expect(app.decorate(data)).toBe(data);
  expect(app.errors.readFatalErrorState()?.report.message).toBe('Maximum update depth exceeded.');
  vi.resetModules();
  const second = await boot();
  second.native(data);
  expect(second.errors.readFatalErrorState()?.report.stack).toContain('Activity@main.jsbundle:1:45');
});

it('ignora erro não fatal e instala uma vez', async () => {
  const app = await boot();
  const set = vi.spyOn(app.runtime.errorUtils, 'setGlobalHandler');
  app.errors.installFatalErrorCapture(app.runtime);
  expect(set).not.toHaveBeenCalled();
  app.report(Error('nonfatal'), false);
  expect(app.original).toHaveBeenCalledOnce();
  expect(app.errors.readFatalErrorState()).toBeNull();
});

it('preserva o original mesmo quando o armazenamento falha', async () => {
  const app = await boot();
  storage.fail = true;
  const warn = vi.spyOn(console, 'warn').mockImplementation(() => {});
  try {
    app.report(Error('failure'));
    expect(app.original).toHaveBeenCalledOnce();
    expect(warn).toHaveBeenCalledWith('fatal_error_capture_failed');
  } finally { warn.mockRestore(); }
});

it('remove credenciais, caminho privado, query, dados interpolados e mensagem desconhecida', async () => {
  const app = await boot();
  const error = Error('Cannot read "texto privado da conversa" token=super-secret https://server.test/s/private?token=other-secret');
  error.stack = `${error.message}\nfn@https://server.test/private/index.bundle?token=other-secret:1:99\nBearer super-secret`;
  app.report(error);
  const text = JSON.stringify(app.errors.readFatalErrorState()?.report);
  for (const secret of ['texto privado', 'super-secret', 'other-secret', 'server.test', '/private/']) expect(text).not.toContain(secret);
  expect(text).toContain('index.bundle:1:99');
  vi.resetModules();
  const next = await boot();
  next.report(Error('texto livre de uma conversa'));
  expect(next.errors.readFatalErrorState()?.report.message).toBe('[redacted]');
});

it('reenvia ao diário após reiniciar e só confirma após aceitação, sem apagar o relatório', async () => {
  const app = await boot();
  app.report(new TypeError('Cannot read property of undefined'));
  vi.resetModules();
  const recovered = await import('./fatalErrors');
  const send = vi.fn().mockResolvedValueOnce(false).mockResolvedValueOnce(true);
  await recovered.replayFatalError(send);
  await recovered.replayFatalError(send);
  await recovered.replayFatalError(send);
  expect(send).toHaveBeenCalledTimes(2);
  expect(send.mock.calls[0][0]).toMatchObject({ name: 'TypeError', route: '/startup' });
  expect(recovered.readFatalErrorState()).not.toBeNull();
});

it('registra um novo fatal mesmo depois de outro erro fatal tratado pelo ambiente de desenvolvimento', async () => {
  const app = await boot();
  app.report(new TypeError('Cannot read property of undefined'));
  app.errors.setFatalErrorRoute(['config', 'sobre']);
  app.report(new RangeError('Maximum call stack size exceeded'));
  expect(app.errors.readFatalErrorState()?.report).toMatchObject({ name: 'RangeError', route: '/config/sobre' });
});

it('não vaza dados anexados depois de posições da pilha ou de um diagnóstico conhecido', async () => {
  const app = await boot();
  const error = Error('Cannot read properties of undefined (reading \'map\'): texto da conversa');
  error.stack = 'Error: texto da conversa\n    at Activity (main.jsbundle:1:99) texto da conversa\nfn@main.jsbundle:1:40 token=secret';
  app.report(error);
  const report = JSON.stringify(app.errors.readFatalErrorState()?.report);
  expect(report).not.toContain('texto da conversa');
  expect(report).not.toContain('secret');
  expect(report).toContain('main.jsbundle:1:99');
});

it('não confirma um erro novo enquanto envia o relatório anterior', async () => {
  const app = await boot();
  app.report(new TypeError('Cannot read property of undefined'));
  let done!: (ok: boolean) => void;
  const send = vi.fn(() => new Promise<boolean>(resolve => { done = resolve; }));
  const pending = app.errors.replayFatalError(send);
  await app.errors.replayFatalError(send);
  const saved = JSON.parse(disk.get('diagnostics.lastFatalError')!);
  saved.report.timestamp = '2099-01-01T00:00:00Z';
  disk.set('diagnostics.lastFatalError', JSON.stringify(saved));
  done(true); await pending;
  expect(send).toHaveBeenCalledOnce();
  expect(JSON.parse(disk.get('diagnostics.lastFatalError')!).pending).toBe(true);
});

it.each([
  ['ReferenceError', "Property 'private-key' doesn't exist", 'Property [redacted] doesn\'t exist'],
  ['RangeError', 'Out of memory', 'Out of memory'],
  ['TypeError', 'target.render is not a function (it is undefined)', '[redacted] is not a function'],
])('preserva a causa de %s do Hermes sem o valor variável', async (name, message, expected) => {
  const app = await boot();
  app.report(Object.assign(Error(message), { name }));
  expect(app.errors.readFatalErrorState()?.report.message).toBe(expected);
});

it('preserva posições do bytecode Hermes sem nome de arquivo', async () => {
  const app = await boot();
  const error = Error('Out of memory');
  error.stack = 'RangeError: private-text\nSubagentLive@1:9234\nglobal code@1:4567';
  app.report(error);
  expect(app.errors.readFatalErrorState()?.report.stack).toBe('SubagentLive@1:9234\nglobal code@1:4567');
});

it('preserva a pilha do bundle de OTA, que no iOS mora em Application Support', async () => {
  const app = await boot();
  const ota = '/var/mobile/Containers/Data/Application/AB12/Library/Application Support/.expo-internal/01a1748f.hbc';
  const error = Error('Out of memory');
  error.stack = `Error: private-text\n    at Chat (address at ${ota}:1:9234)\nSubagentLive@${ota}:1:4567\n    at Activity (file://${ota}:1:45)`;
  app.report(error);
  const report = app.errors.readFatalErrorState()?.report;
  expect(report?.stack).toBe('    at Chat (address at 01a1748f.hbc:1:9234)\nSubagentLive@01a1748f.hbc:1:4567\n    at Activity (01a1748f.hbc:1:45)');
  expect(JSON.stringify(report)).not.toContain('Containers');
});

it.each(['Rendered more hooks texto da conversa.', "Couldn't find the header height texto da conversa.", 'Invalid hook call texto da conversa.'])('não aceita texto livre depois de um prefixo conhecido: %s', async message => {
  const app = await boot();
  app.report(Error(message));
  expect(app.errors.readFatalErrorState()?.report.message).toBe('[redacted]');
});

it('avisa uma vez por erro e de novo quando surge outro', async () => {
  const app = await boot();
  expect(app.errors.takeFatalErrorNotice()).toBe(false);
  app.decorate({ isFatal: true, name: 'Error', message: 'Out of memory' });
  expect(app.errors.takeFatalErrorNotice()).toBe(true);
  expect(app.errors.takeFatalErrorNotice()).toBe(false);
  expect(app.errors.readFatalErrorState()?.report.message).toBe('Out of memory');
  app.decorate({ isFatal: true, name: 'Error', message: 'Maximum update depth exceeded.' });
  expect(app.errors.takeFatalErrorNotice()).toBe(true);
});

const meta = { platform: 'ios', version: '0.1.0', runtime: 'native-8', updateId: 'ota-two', embedded: false };
const crash = { timestamp: '2026-12-13T10:00:00.000Z', appVersion: '0.1.0', appBuild: '42', exceptionType: 10, exceptionCode: 0, signal: 6,
  terminationReason: 'Namespace SIGNAL, Code 6 Abort trap: 6', exceptionClass: 'NSException', exceptionName: 'NSInvalidArgumentException',
  frames: ['libsystem_kernel.dylib+0x9f10', 'Hangar+0x1a2b3c', '?+0x10'], sameBinary: true };

// O módulo do iOS: guarda a última queda até o JS ler, e avisa quando chega outra.
function fakeNative(first?: object) {
  let pending: string | null = first ? JSON.stringify(first) : null;
  let listener: (() => void) | undefined;
  return {
    pending: vi.fn(() => pending),
    consume: vi.fn((json: string) => { if (pending === json) pending = null; }),
    addListener: vi.fn((_event: 'crash', next: () => void) => { listener = next; }),
    deliver(next: object) { pending = JSON.stringify(next); listener?.(); },
  };
}

it('converte a queda nativa no relatório guardado, sem texto livre', async () => {
  const errors = await import('./fatalErrors');
  const native = fakeNative({ ...crash, exceptionName: 'RCTFatalException: texto da conversa', frames: [...crash.frames, 'texto livre'] });
  errors.installNativeCrashCapture(native, meta);
  const report = errors.readFatalErrorState()?.report;
  expect(report).toMatchObject({ kind: 'native', name: 'SIGABRT', message: 'EXC_CRASH · SIGABRT', route: '', timestamp: crash.timestamp,
    stack: crash.frames.join('\n'), componentStack: '', metadata: { platform: 'ios', version: '0.1.0', runtime: 'native-8' },
    native: { exceptionType: 10, exceptionCode: 0, signal: 6, terminationReason: crash.terminationReason, exceptionClass: 'NSException',
      appBuild: '42', frames: crash.frames } });
  expect(report?.native?.exceptionName).toBeUndefined();
  // A atualização pelo ar de agora não é a da vida que caiu.
  expect(report?.metadata).not.toHaveProperty('updateId');
  expect(JSON.stringify(report)).not.toContain('texto');
  expect(native.consume).toHaveBeenCalledOnce();
  expect(errors.takeFatalErrorNotice()).toBe(true);
});

it('lê o relatório do JS gravado sem os campos da queda nativa', async () => {
  const report = { timestamp: '2026-10-18T10:26:00.000Z', name: 'TypeError', message: 'Out of memory', route: '/startup',
    stack: '', componentStack: '', metadata: { platform: 'ios', runtime: 'native-7' } };
  disk.set('diagnostics.lastFatalError', JSON.stringify({ report, pending: true }));
  const errors = await import('./fatalErrors');
  expect(errors.readFatalErrorState()?.report).toEqual(report);
  expect(errors.fatalTelemetryEvent(report)).toEqual({ evento: 'app.crash', ts: report.timestamp, codigo: 'TypeError', tela: '/startup' });
});

it.each([null, undefined])('binário sem o módulo nativo (%s) não faz nada', async (native) => {
  const errors = await import('./fatalErrors');
  expect(() => errors.installNativeCrashCapture(native, meta)).not.toThrow();
  expect(errors.readFatalErrorState()).toBeNull();
  expect(disk.size).toBe(0);
});

it('a queda nativa que chega depois da abertura avisa uma vez', async () => {
  const errors = await import('./fatalErrors');
  const native = fakeNative();
  errors.installNativeCrashCapture(native, meta);
  // A abertura (`_layout`) já olhou e não havia nada.
  expect(errors.takeFatalErrorNotice()).toBe(false);
  const toast = vi.fn();
  const stop = errors.onFatalErrorStored(() => { if (errors.takeFatalErrorNotice()) toast(); });
  native.deliver(crash);
  // O passado do MetricKit pode vir de novo: a mesma queda não troca o relatório nem avisa outra vez.
  native.deliver(crash);
  expect(toast).toHaveBeenCalledOnce();
  expect(errors.readFatalErrorState()?.report.name).toBe('SIGABRT');
  stop();
  native.deliver({ ...crash, timestamp: '2026-12-13T11:00:00.000Z', signal: 5, exceptionType: 6 });
  expect(toast).toHaveBeenCalledOnce();
  expect(errors.readFatalErrorState()?.report.name).toBe('SIGTRAP');
});

it('o abort que segue um fatal do JS completa o mesmo relatório, sem novo aviso nem nova contagem', async () => {
  // O fatal do JS um minuto antes do abort que o iOS conta.
  vi.useFakeTimers({ toFake: ['Date'] });
  vi.setSystemTime(new Date('2026-12-13T09:59:00.000Z'));
  try {
    const app = await boot();
    app.report(new TypeError('Cannot read property of undefined'));
    expect(app.errors.takeFatalErrorNotice()).toBe(true);
    const stored = vi.fn();
    app.errors.onFatalErrorStored(stored);
    app.errors.installNativeCrashCapture(fakeNative({ ...crash, exceptionName: 'RCTFatalException' }), meta);
    const report = app.errors.readFatalErrorState()!.report;
    expect(report).toMatchObject({ name: 'TypeError', route: '/startup', timestamp: '2026-12-13T09:59:00.000Z',
      native: { signal: 6, exceptionName: 'RCTFatalException' } });
    expect(report.kind).toBeUndefined();
    // A tela ouve para mostrar o lado nativo; o aviso não se repete.
    expect(stored).toHaveBeenCalledOnce();
    expect(app.errors.takeFatalErrorNotice()).toBe(false);
    expect(app.errors.fatalTelemetryEvent(report)).toMatchObject({ codigo: 'TypeError' });
  } finally { vi.useRealTimers(); }
});

it('no iOS 16, sem o nome RCTFatal, o abort horas depois ainda é a mesma queda; outro sinal é queda nova', async () => {
  vi.useFakeTimers({ toFake: ['Date'] });
  vi.setSystemTime(new Date('2026-12-13T07:00:00.000Z'));
  try {
    const app = await boot();
    app.report(new TypeError('Cannot read property of undefined'));
    expect(app.errors.takeFatalErrorNotice()).toBe(true);
    const { exceptionName: _ios17Only, ...ios16 } = crash;
    const native = fakeNative(ios16);
    app.errors.installNativeCrashCapture(native, meta);
    expect(app.errors.readFatalErrorState()?.report).toMatchObject({ name: 'TypeError', native: { signal: 6 } });
    expect(app.errors.takeFatalErrorNotice()).toBe(false);
    native.deliver({ ...ios16, timestamp: '2026-12-13T11:00:00.000Z', signal: 11, exceptionType: 1 });
    expect(app.errors.readFatalErrorState()?.report).toMatchObject({ kind: 'native', name: 'SIGSEGV' });
    expect(app.errors.takeFatalErrorNotice()).toBe(true);
  } finally { vi.useRealTimers(); }
});

it('a queda nativa guardada durante um envio pede outro envio quando ele termina', async () => {
  vi.useFakeTimers({ toFake: ['Date'] });
  vi.setSystemTime(new Date('2026-12-13T07:00:00.000Z'));
  try {
    const app = await boot();
    app.report(new TypeError('Cannot read property of undefined'));
    const sent: string[] = [];
    let done!: (ok: boolean) => void;
    const send = vi.fn((report: { name: string }) => { sent.push(report.name); return sent.length === 1 ? new Promise<boolean>((resolve) => { done = resolve; }) : Promise.resolve(true); });
    app.errors.onFatalErrorStored(() => { void app.errors.replayFatalError(send); });
    const first = app.errors.replayFatalError(send);
    app.errors.installNativeCrashCapture(fakeNative({ ...crash, timestamp: '2026-12-13T10:00:00.000Z', signal: 11, exceptionType: 1 }), meta);
    done(true); await first;
    await Promise.resolve();
    expect(sent).toEqual(['TypeError', 'SIGSEGV']);
  } finally { vi.useRealTimers(); }
});

it('a queda nativa traz a tela da vida que caiu, não a desta abertura', async () => {
  vi.useFakeTimers({ toFake: ['Date'] });
  try {
    vi.setSystemTime(new Date('2026-12-13T09:00:00.000Z'));
    (await import('./fatalErrors')).setFatalErrorRoute(['s', '[server]', '[name]']);
    vi.resetModules(); vi.setSystemTime(new Date('2026-12-13T10:05:00.000Z'));
    const errors = await import('./fatalErrors');
    // O index.js liga a captura antes da primeira tela; o MetricKit entrega quando a abertura já desenhou outra.
    const native = fakeNative();
    errors.installNativeCrashCapture(native, meta);
    errors.setFatalErrorRoute(['index']);
    native.deliver(crash);
    expect(errors.readFatalErrorState()?.report.route).toBe('/s/[server]/[name]');
    expect(errors.nativeCrashReport({ ...crash, sameBinary: false }, meta)?.route).toBe('');
  } finally { vi.useRealTimers(); }
});

it('a queda nativa antes da primeira tela sai como /startup, não com a tela de outra abertura', async () => {
  let errors = await import('./fatalErrors');
  errors.installNativeCrashCapture(fakeNative(), meta);
  errors.setFatalErrorRoute(['s', '[server]', '[name]']);
  // A vida 2 cai na abertura, antes de desenhar a primeira tela.
  vi.resetModules();
  errors = await import('./fatalErrors');
  errors.installNativeCrashCapture(fakeNative(), meta);
  vi.resetModules();
  errors = await import('./fatalErrors');
  errors.installNativeCrashCapture(fakeNative(), meta);
  expect(errors.nativeCrashReport(crash, meta)?.route).toBe('/startup');
});

it('a mesma queda nativa entregue de novo noutra abertura não entra outra vez na fila', async () => {
  vi.useFakeTimers({ toFake: ['Date'] });
  try {
    vi.setSystemTime(new Date('2026-12-15T09:00:00.000Z'));
    let app = await boot();
    app.errors.installNativeCrashCapture(fakeNative(), meta);
    app.errors.setFatalErrorRoute(['s', '[server]', '[name]']);
    const x = { ...crash, timestamp: '2026-12-15T09:05:00.000Z' };
    vi.resetModules(); vi.setSystemTime(new Date('2026-12-15T09:10:00.000Z'));
    app = await boot();
    app.errors.installNativeCrashCapture(fakeNative(x), meta);
    app.errors.setFatalErrorRoute(['index']);
    app.report(new TypeError('Cannot read property of undefined'));
    // A confirmação ao iOS falhou: a mesma queda volta na abertura seguinte.
    vi.resetModules(); vi.setSystemTime(new Date('2026-12-15T09:20:00.000Z'));
    app = await boot();
    app.errors.installNativeCrashCapture(fakeNative(x), meta);
    const sent: string[] = [];
    await app.errors.replayFatalError(async (report) => { sent.push(report.name); return true; });
    expect(sent.filter((name) => name === 'SIGABRT')).toHaveLength(1);
  } finally { vi.useRealTimers(); }
});

it('os quadros cabem no campo do diário sem cortar um endereço no meio', async () => {
  const errors = await import('./fatalErrors');
  const frames = Array.from({ length: 8 }, (_, i) => `ExpoModulesCoreWithAVeryLongFrameworkName${i}+0x1a2b3c4d`);
  const sent = (errors.fatalTelemetryEvent(errors.nativeCrashReport({ ...crash, frames }, meta)!) as { frames: string }).frames;
  expect(sent.length).toBeLessThanOrEqual(300);
  expect(sent.split(' ').every((frame) => frame.endsWith('+0x1a2b3c4d'))).toBe(true);
});

it('queda de um binário anterior não leva o runtime do app instalado agora', async () => {
  const errors = await import('./fatalErrors');
  expect(errors.nativeCrashReport({ ...crash, sameBinary: false }, meta)?.metadata.runtime).toBeUndefined();
  expect(errors.nativeCrashReport(crash, meta)?.metadata.runtime).toBe('native-8');
});

it('um abort três aberturas depois do fatal do JS é queda nova, com aviso', async () => {
  vi.useFakeTimers({ toFake: ['Date'] });
  vi.setSystemTime(new Date('2026-12-13T07:00:00.000Z'));
  const app = await boot();
  app.report(new TypeError('Cannot read property of undefined'));
  expect(app.errors.takeFatalErrorNotice()).toBe(true);
  for (let i = 0; i < 3; i++) { vi.resetModules(); await boot(); }
  vi.resetModules();
  const later = await boot();
  later.errors.installNativeCrashCapture(fakeNative({ ...crash, timestamp: '2026-12-13T07:01:00.000Z' }), meta);
  expect(later.errors.readFatalErrorState()?.report).toMatchObject({ kind: 'native', name: 'SIGABRT' });
  expect(later.errors.takeFatalErrorNotice()).toBe(true);
});

it('o fatal do JS ainda não enviado vai à telemetria antes da queda nativa que tomou o lugar dele', async () => {
  vi.useFakeTimers({ toFake: ['Date'] });
  vi.setSystemTime(new Date('2026-12-13T07:00:00.000Z'));
  const app = await boot();
  app.report(new TypeError('Cannot read property of undefined'));
  app.errors.installNativeCrashCapture(fakeNative({ ...crash, timestamp: '2026-12-13T07:01:00.000Z', signal: 11, exceptionType: 1 }), meta);
  const sent: string[] = [];
  await app.errors.replayFatalError(async (report) => { sent.push(report.name); return true; });
  expect(sent).toEqual(['TypeError', 'SIGSEGV']);
  sent.length = 0;
  await app.errors.replayFatalError(async (report) => { sent.push(report.name); return true; });
  expect(sent).toEqual([]);
});

it('a queda nativa ainda não enviada vai à telemetria antes do fatal do JS que tomou o lugar dela', async () => {
  vi.useFakeTimers({ toFake: ['Date'] });
  vi.setSystemTime(new Date('2026-12-13T07:00:00.000Z'));
  const app = await boot();
  app.errors.installNativeCrashCapture(fakeNative({ ...crash, timestamp: '2026-12-13T06:59:00.000Z', signal: 11, exceptionType: 1 }), meta);
  app.report(new TypeError('Cannot read property of undefined'));
  const sent: string[] = [];
  await app.errors.replayFatalError(async (report) => { sent.push(report.name); return true; });
  expect(sent).toEqual(['SIGSEGV', 'TypeError']);
});

it('a queda guardada durante um envio que falha pede outro envio', async () => {
  vi.useFakeTimers({ toFake: ['Date'] });
  vi.setSystemTime(new Date('2026-12-13T07:00:00.000Z'));
  const app = await boot();
  app.report(new TypeError('Cannot read property of undefined'));
  let fail!: (error: Error) => void;
  const listener = vi.fn(() => { void app.errors.replayFatalError(async () => true); });
  app.errors.onFatalErrorStored(listener);
  const first = app.errors.replayFatalError(() => new Promise<boolean>((_, reject) => { fail = reject; }));
  app.errors.installNativeCrashCapture(fakeNative({ ...crash, timestamp: '2026-12-13T07:01:00.000Z', signal: 11, exceptionType: 1 }), meta);
  listener.mockClear();
  fail(new Error('offline'));
  await expect(first).rejects.toThrow('offline');
  expect(listener).toHaveBeenCalledOnce();
});

it('o mesmo fatal do JS capturado duas vezes vai à telemetria uma vez só', async () => {
  const app = await boot();
  const error = new TypeError('Cannot read property of undefined');
  app.report(error);
  app.decorate({ isFatal: true, name: 'TypeError', message: error.message, stack: error.stack });
  const sent: string[] = [];
  await app.errors.replayFatalError(async (report) => { sent.push(report.name); return true; });
  expect(sent).toEqual(['TypeError']);
});

it('a queda nativa só sai do iOS depois de gravada; se a gravação falha, fica para a próxima', async () => {
  const errors = await import('./fatalErrors');
  const native = fakeNative(crash);
  storage.fail = true;
  const warn = vi.spyOn(console, 'warn').mockImplementation(() => {});
  try { errors.installNativeCrashCapture(native, meta); } finally { warn.mockRestore(); storage.fail = false; }
  expect(native.consume).not.toHaveBeenCalled();
  expect(native.pending()).not.toBeNull();
  native.deliver(crash);
  expect(native.consume).toHaveBeenCalledOnce();
  expect(native.pending()).toBeNull();
  expect(errors.readFatalErrorState()?.report.name).toBe('SIGABRT');
});

it('resumo nativo ilegível sai do iOS em vez de travar', async () => {
  const errors = await import('./fatalErrors');
  const native = fakeNative();
  native.pending.mockReturnValueOnce('{quebrado');
  const warn = vi.spyOn(console, 'warn').mockImplementation(() => {});
  try { errors.installNativeCrashCapture(native, meta); } finally { warn.mockRestore(); }
  expect(native.consume).toHaveBeenCalledWith('{quebrado');
  expect(errors.readFatalErrorState()).toBeNull();
});

it('o mesmo fatal do JS em outra abertura conta de novo', async () => {
  const app = await boot();
  app.report(new TypeError('Cannot read property of undefined'));
  vi.resetModules();
  const next = await boot();
  next.report(new TypeError('Cannot read property of undefined'));
  const sent: string[] = [];
  await next.errors.replayFatalError(async (report) => { sent.push(report.name); return true; });
  expect(sent).toEqual(['TypeError', 'TypeError']);
});

it('a mesma queda nativa lida de novo não vai duas vezes à telemetria', async () => {
  const errors = await import('./fatalErrors');
  errors.storeNativeCrash(crash, meta);
  errors.storeNativeCrash(crash, meta);
  const sent: string[] = [];
  await errors.replayFatalError(async (report) => { sent.push(report.name); return true; });
  expect(sent).toEqual(['SIGABRT']);
});

it('a queda nativa vai à telemetria só com códigos fechados', async () => {
  const errors = await import('./fatalErrors');
  const event = (summary: object) => errors.fatalTelemetryEvent(errors.nativeCrashReport(summary, meta)!);
  expect(event(crash)).toEqual({ evento: 'app.crash', nivel: 'erro', ts: crash.timestamp, codigo: 'native_crash', exit: 'sigabrt',
    frames: 'Hangar+0x1a2b3c' });
  expect(event({ ...crash, signal: 5 })).toMatchObject({ exit: 'sigtrap' });
  expect(event({ ...crash, signal: 31 })).toMatchObject({ exit: 'signal_other' });
  expect(event({ timestamp: crash.timestamp })).toMatchObject({ codigo: 'native_crash', exit: 'none' });
  expect(errors.nativeCrashReport({ ...crash, timestamp: 'ontem' }, meta)).toBeNull();
});

it('a queda nativa leva ao diário a tela em que o app estava', async () => {
  let errors = await import('./fatalErrors');
  errors.installNativeCrashCapture(fakeNative(), meta);
  errors.setFatalErrorRoute(['s', '[server]', '[name]']);
  vi.resetModules();
  errors = await import('./fatalErrors');
  errors.installNativeCrashCapture(fakeNative(), meta);
  expect(errors.fatalTelemetryEvent(errors.nativeCrashReport(crash, meta)!)).toMatchObject({ codigo: 'native_crash', tela: '/s/[server]/[name]' });
  expect(errors.fatalTelemetryEvent(errors.nativeCrashReport({ ...crash, sameBinary: false }, meta)!)).not.toHaveProperty('tela');
});

it('a queda nativa leva os quadros do código do app, sem os do sistema', async () => {
  const errors = await import('./fatalErrors');
  const frames = ['libsystem_kernel.dylib+0xb1fc', 'libc++abi.dylib+0x3d9c', 'libobjc.A.dylib+0x31414', 'CoreFoundation+0x25ca8',
    'React+0x2158a8', 'React+0x227c64', 'libdispatch.dylib+0x1ccc', 'UIKitCore+0xbaaa4', 'Hangar+0x584c', 'dyld+0x5524'];
  const event = errors.fatalTelemetryEvent(errors.nativeCrashReport({ ...crash, frames }, meta)!);
  expect(event).toMatchObject({ frames: 'React+0x2158a8 React+0x227c64 Hangar+0x584c' });
  const many = Array.from({ length: 12 }, (_, i) => `React+0x${(i + 1).toString(16)}`);
  expect(errors.fatalTelemetryEvent(errors.nativeCrashReport({ ...crash, frames: many }, meta)!))
    .toMatchObject({ frames: many.slice(0, 8).join(' ') });
});

it('o lado nativo que chega durante o envio do fatal do JS não pede outro envio', async () => {
  vi.useFakeTimers({ toFake: ['Date'] });
  vi.setSystemTime(new Date('2026-12-13T09:59:00.000Z'));
  try {
    const app = await boot();
    app.report(new TypeError('Cannot read property of undefined'));
    let done!: (ok: boolean) => void;
    const pending = app.errors.replayFatalError(() => new Promise<boolean>(resolve => { done = resolve; }));
    app.errors.installNativeCrashCapture(fakeNative(crash), meta);
    done(true); await pending;
    const saved = JSON.parse(disk.get('diagnostics.lastFatalError')!);
    expect(saved).toMatchObject({ pending: false, report: { name: 'TypeError', native: { signal: 6 } } });
  } finally { vi.useRealTimers(); }
});
