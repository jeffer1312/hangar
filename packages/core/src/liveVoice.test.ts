import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { configureApi } from './apiEnv';
import {
  forgetVoiceMemory, isLiveVoiceState, listVoiceMemory, liveVoiceBackstageKeys, liveVoiceBarLevel, liveVoiceBlocked, liveVoiceOffered, liveVoiceRms, liveVoiceStatus,
  loadLiveVoiceSettings, parseLiveVoiceMessage, saveLiveVoiceSettings, voiceMemorySummary,
  type LiveVoiceSettings, type LiveVoiceSettingsReply, type LiveVoiceState,
} from './liveVoice';

const server = { id: 'voice-a', label: 'A', baseUrl: 'https://voice-a.test', token: 'token-a' };
const settings: LiveVoiceSettings = {
  voice: 'sol', codex_account: 'default', style: 'conversational',
  organizer: { direct: { model: null, effort: 'medium', tier: null }, plan: { model: 'gpt-6.1-sol', effort: 'high', tier: 'fast' } },
};
const reply = { enabled: true, codex: true, jev: false, voices: ['sol'], settings, call: { active: false, client: null } };

export const state: LiveVoiceState = {
  phase: 'live', mode: 'direct', activity: 'idle', draft: null, error: null, plan: null,
  effective: { model: 'gpt-6.1-sol', effort: 'medium', tier: null }, context: { used: 12, window: 200000 },
  limits: { five_hour: { used_percent: 10, resets_at: null }, seven_day: null }, backstage: [],
  thought: '', action: null, followed: [], server: 'A', client: 'mobile', memory: 0, progress: null,
};

beforeEach(() => configureApi({
  getBaseUrl: () => 'https://active-b.test', getToken: () => 'token-b', origin: null,
  onUnauthorized: vi.fn(), createEventSource: () => { throw new Error('unexpected_stream'); },
}));
afterEach(() => vi.restoreAllMocks());

describe('configuração da voz no servidor escolhido', () => {
  it('GET e PUT usam A com B ativo e salvam o objeto inteiro, inclusive null', async () => {
    const fetch = vi.spyOn(globalThis, 'fetch')
      .mockResolvedValueOnce(Response.json(reply))
      .mockResolvedValueOnce(Response.json({ settings }));
    expect(await loadLiveVoiceSettings(server)).toEqual(reply);
    expect(await saveLiveVoiceSettings(server, settings)).toEqual(settings);
    for (const [url, init] of fetch.mock.calls) {
      expect(String(url)).toBe('https://voice-a.test/api/voice/settings');
      expect(init?.headers).toEqual(expect.objectContaining({ Authorization: 'Bearer token-a' }));
    }
    expect(fetch.mock.calls[1][1]).toMatchObject({ method: 'PUT', body: JSON.stringify(settings) });
  });

  it('preserva código e detalhe da recusa em vez de trocar por erro genérico', async () => {
    vi.spyOn(globalThis, 'fetch').mockResolvedValue(Response.json({ error_code: 'settings_write_failed', detail: 'disk_full' }, { status: 500 }));
    await expect(saveLiveVoiceSettings(server, settings)).rejects.toMatchObject({
      code: 'settings_write_failed', detail: 'disk_full', status: 500,
    });
  });

  it('rejeita resposta e PUT incompletos de forma visível', async () => {
    const fetch = vi.spyOn(globalThis, 'fetch').mockResolvedValue(Response.json({ enabled: true, settings }));
    await expect(loadLiveVoiceSettings(server)).rejects.toMatchObject({ code: 'invalid_response' });
    // A fronteira também se protege de callers JS ou conteúdo persistido inválido.
    const broken = { ...settings, organizer: { direct: settings.organizer.direct } };
    // @ts-expect-error o PUT exige os dois modos
    await expect(saveLiveVoiceSettings(server, broken)).rejects.toMatchObject({ code: 'invalid_body' });
    expect(fetch).toHaveBeenCalledTimes(1);
  });

  it('lista e apaga a memória de A; lista malformada não vira vazia', async () => {
    const entry = { id: 'm/1', kind: 'preferencia', text: 'curto', learned: '2026-10-15', confirmed: '2026-10-15' };
    const fetch = vi.spyOn(globalThis, 'fetch')
      .mockResolvedValueOnce(Response.json({ entries: [entry] }))
      .mockResolvedValueOnce(Response.json({ ok: true }))
      .mockResolvedValueOnce(Response.json({ entries: [{}] }));
    expect(await listVoiceMemory(server)).toEqual([entry]);
    await forgetVoiceMemory(server, 'm/1');
    expect(String(fetch.mock.calls[1][0])).toBe('https://voice-a.test/api/voice/memory/m%2F1');
    expect(fetch.mock.calls[1][1]?.method).toBe('DELETE');
    await expect(listVoiceMemory(server)).rejects.toMatchObject({ code: 'invalid_response' });
  });
});

describe('quem fala: Codex ou Google', () => {
  const row = (id: string, reason: string | null) => ({ id, available: reason === null, reason });
  const chosen = (provider: string, codex: string | null, google: string | null): LiveVoiceSettingsReply =>
    ({ ...reply, codex: codex !== 'codex_missing', providers: [row('codex', codex), row('google', google)], settings: { ...settings, provider } });

  it.each([
    { name: 'Codex pronto não depende do Google', value: chosen('codex', null, 'google_missing'), blocked: null, offered: true },
    { name: 'Codex sem conta', value: chosen('codex', 'no_account', null), blocked: 'no_account', offered: true },
    { name: 'Google pronto sem Codex', value: chosen('google', 'codex_missing', null), blocked: null, offered: true },
    { name: 'Google sem login', value: chosen('google', null, 'google_signed_out'), blocked: 'google_signed_out', offered: true },
    { name: 'Google sem os Termos aceitos', value: chosen('google', null, 'google_terms'), blocked: 'google_terms', offered: true },
    { name: 'sem Codex, os Termos do Google mantêm o botão', value: chosen('codex', 'codex_missing', 'google_terms'), blocked: 'codex_missing', offered: true },
    { name: 'login do Google ainda sem resposta não segura', value: chosen('google', null, 'google_checking'), blocked: null, offered: true },
    { name: 'sem Codex, o login do Google mantém o botão', value: chosen('codex', 'codex_missing', 'google_signed_out'), blocked: 'codex_missing', offered: true },
    { name: 'sem Codex, a conferência do Google mantém o botão', value: chosen('codex', 'codex_missing', 'google_checking'), blocked: 'codex_missing', offered: true },
    { name: 'sem nenhum dos dois', value: chosen('codex', 'codex_missing', 'google_missing'), blocked: 'codex_missing', offered: false },
    { name: 'servidor antigo', value: { ...reply, enabled: false }, blocked: 'no_account', offered: true },
    { name: 'servidor antigo sem Codex', value: { ...reply, codex: false }, blocked: 'codex_missing', offered: false },
  ])('$name', ({ value, blocked, offered }) => {
    expect(liveVoiceBlocked(value)).toBe(blocked);
    expect(liveVoiceOffered(value)).toBe(offered);
  });

  it('lê a lista de fornecedores e o convidado sem ela', async () => {
    const full = chosen('google', null, null);
    vi.spyOn(globalThis, 'fetch').mockResolvedValueOnce(Response.json(full)).mockResolvedValueOnce(Response.json({ ...reply, providers: null }))
      .mockResolvedValueOnce(Response.json({ ...reply, providers: [{ id: 'google' }] }));
    expect(await loadLiveVoiceSettings(server)).toEqual(full);
    expect((await loadLiveVoiceSettings(server)).providers).toBeNull();
    await expect(loadLiveVoiceSettings(server)).rejects.toMatchObject({ code: 'invalid_response' });
  });
});

describe('resumo da Memória do Hangar', () => {
  const config = { enabled: true, generation: 1, capture_since: 0, summary: 'manual' };
  const serve = (routes: Record<string, (body: { place?: string }) => Response>) => vi.spyOn(globalThis, 'fetch').mockImplementation(async (url, init) => {
    const answer = routes[new URL(String(url)).pathname];
    if (!answer) throw new Error(`rota inesperada: ${String(url)}`);
    return answer(init?.body ? JSON.parse(String(init.body)) : {});
  });

  it('traz as notas de cada lugar que tem alguma, com o nome do projeto', async () => {
    serve({
      '/api/memory/config': () => Response.json(config),
      '/api/memory/places': () => Response.json({ layers: [{ id: 'pessoal', count: 2 }, { id: 'conhecimento', count: 0 }],
        projects: [{ id: 'vazio', label: 'vazio', count: 0 }, { id: 'p1', label: 'loja', count: 3 }] }),
      '/api/memory/place': ({ place }) => Response.json({ notes: [{ title: `nota de ${place}` }], total: 1 }),
    });
    expect(await voiceMemorySummary(server)).toEqual([
      { place: 'pessoal', title: 'nota de pessoal' }, { place: 'projeto', project: 'loja', title: 'nota de projeto:p1' },
    ]);
  });

  it('desligada ou fechada a quem pede é o arquivo da voz; falha de verdade aparece', async () => {
    serve({ '/api/memory/config': () => Response.json({ ...config, enabled: false }) });
    expect(await voiceMemorySummary(server)).toBeNull();
    serve({ '/api/memory/config': () => Response.json({ detail: 'x' }, { status: 403 }) });
    expect(await voiceMemorySummary(server)).toBeNull();
    serve({ '/api/memory/config': () => Response.json({ detail: 'x' }, { status: 500 }) });
    await expect(voiceMemorySummary(server)).rejects.toMatchObject({ status: 500 });
  });
});

describe('protocolo público e níveis puros', () => {
  const fullState: LiveVoiceState = {
    ...state, draft: 'draft-fixture', plan: { path: '/plan-fixture.md', markdown: '# plan-fixture' },
    backstage: [{ kind: 'heard', text: 'heard-fixture' }, { kind: 'result', text: 'result-fixture' }, { kind: 'answer', text: 'answer-fixture' },
      { kind: 'you', text: 'you-fixture', at: 1_000, live: false }, { kind: 'voice', text: 'voice-fixture', at: 2_000, live: true }],
    action: { kind: 'tool', text: 'action-fixture' }, thought: 'thought-fixture', progress: 'progress-fixture',
    followed: [{ server: 'peer-fixture', name: 'session-fixture' }],
  };

  it.each([
    { field: 'mode', patch: { mode: 'future-mode' }, normalized: { mode: null } },
    { field: 'activity', patch: { activity: 'future-activity' }, normalized: { activity: null } },
    { field: 'backstage.kind', patch: { backstage: [{ kind: 'future-backstage', text: 'backstage-fixture' }] },
      normalized: { backstage: [{ kind: null, text: 'backstage-fixture' }] } },
    { field: 'action.kind', patch: { action: { kind: 'future-action', text: 'action-fixture' } },
      normalized: { action: { kind: null, text: 'action-fixture' } } },
    { field: 'combined', patch: { mode: 'future-mode', activity: 'future-activity',
      backstage: [{ kind: 'heard', text: 'heard-fixture' }, { kind: 'future-backstage', text: 'backstage-fixture' }],
      action: { kind: 'future-action', text: 'action-fixture' } },
      normalized: { mode: null, activity: null,
        backstage: [{ kind: 'heard', text: 'heard-fixture' }, { kind: null, text: 'backstage-fixture' }],
        action: { kind: null, text: 'action-fixture' } } },
  ])('normaliza somente o enum futuro ($field), preservando o retrato completo', ({ patch, normalized }) => {
    const incoming = { ...fullState, ...patch };
    expect(isLiveVoiceState(incoming)).toBe(false);
    const message = parseLiveVoiceMessage(JSON.stringify({ type: 'state', state: incoming }));
    expect(message).toEqual({ type: 'state', state: { ...fullState, ...normalized } });
    if (message?.type !== 'state') throw new Error('missing-state');
    expect(isLiveVoiceState(message.state)).toBe(true);
  });

  it.each([
    { mode: 'direct', activity: 'idle', kind: 'tool' },
    { mode: 'plan', activity: 'thinking', kind: 'search' },
    { mode: 'direct', activity: 'searching', kind: 'command' },
    { mode: 'plan', activity: 'working', kind: 'tool' },
  ])('preserva enums reconhecidos ($mode/$activity/$kind)', ({ mode, activity, kind }) => {
    const known = { ...fullState, mode, activity, action: { kind, text: 'action-fixture' } };
    expect(parseLiveVoiceMessage(JSON.stringify({ type: 'state', state: known }))).toEqual({ type: 'state', state: known });
  });

  it('aceita o retrato neutro e mantém a chamada ouvindo sem inventar atividade', () => {
    const neutral: LiveVoiceState = { ...fullState, mode: null, activity: null,
      backstage: [{ kind: null, text: 'backstage-fixture' }], action: { kind: null, text: 'action-fixture' } };
    expect(isLiveVoiceState(neutral)).toBe(true);
    expect(parseLiveVoiceMessage(JSON.stringify({ type: 'state', state: neutral }))).toEqual({ type: 'state', state: neutral });
    expect(liveVoiceStatus(true, 'idle', false, neutral.activity)).toBe('listening');
  });

  it.each([
    { field: 'missing-mode', patch: { mode: undefined } },
    { field: 'mode', patch: { mode: 42 } },
    { field: 'activity', patch: { activity: false } },
    { field: 'backstage', patch: { backstage: {} } },
    { field: 'backstage-item', patch: { backstage: [null] } },
    { field: 'backstage.kind', patch: { backstage: [{ kind: {}, text: 'backstage-fixture' }] } },
    { field: 'backstage.text', patch: { backstage: [{ kind: 'future-backstage', text: 42 }] } },
    { field: 'action', patch: { action: [] } },
    { field: 'action.kind', patch: { action: { text: 'action-fixture' } } },
    { field: 'action.text', patch: { action: { kind: 'future-action', text: false } } },
    { field: 'draft', patch: { draft: {} } },
    { field: 'error', patch: { error: { code: 'error-fixture', text: 42 } } },
    { field: 'plan', patch: { plan: { path: '/plan-fixture.md', markdown: null } } },
    { field: 'limits', patch: { limits: { five_hour: { used_percent: '25', resets_at: null }, seven_day: null } } },
    { field: 'context', patch: { context: { used: '12', window: null } } },
    { field: 'context.window', patch: { context: { used: 12, window: '200000' } } },
    { field: 'followed', patch: { followed: [{ server: 'peer-fixture' }] } },
    { field: 'server', patch: { server: null } },
  ])('continua recusando estrutura malformada ($field) mesmo com enum futuro', ({ patch }) => {
    expect(parseLiveVoiceMessage(JSON.stringify({ type: 'state', state: { ...fullState, mode: 'future-mode', ...patch } }))).toBeNull();
  });

  it('preserva context.window nulo no protocolo JSON', () => {
    const incoming = { ...state, context: { used: 12, window: null } };
    expect(parseLiveVoiceMessage(JSON.stringify({ type: 'state', state: incoming }))).toEqual({ type: 'state', state: incoming });
  });

  it('aceita o retrato completo e não aceita started público ou state incompleto', () => {
    expect(parseLiveVoiceMessage(JSON.stringify({ type: 'state', state }))).toEqual({ type: 'state', state });
    expect(parseLiveVoiceMessage('{')).toBeNull();
    expect(parseLiveVoiceMessage(JSON.stringify({ type: 'started', sdp: 'x' }))).toBeNull();
    expect(parseLiveVoiceMessage(JSON.stringify({ type: 'state', state: { mode: 'direct' } }))).toBeNull();
    expect(parseLiveVoiceMessage(JSON.stringify({ type: 'tool', call: 7, name: 'future_tool', args: {} })))
      .toEqual({ type: 'tool', call: 7, name: 'future_tool', args: {} });
  });

  it('aceita o que foi feito e o que faltou; servidor antigo não os manda', () => {
    const session = { server: '', name: 'teste' };
    const told: LiveVoiceState = { ...state, done: [{ id: 2, text: 'Fechou a sessão teste', asked: 'fecha a teste', at: 1_000, session }],
      unfulfilled: { id: 3, text: 'A backup continua aberta.', action: null, dismiss: 'Deixar aberta', session: null } };
    expect(parseLiveVoiceMessage(JSON.stringify({ type: 'state', state: told }))).toEqual({ type: 'state', state: told });
    expect(isLiveVoiceState(state)).toBe(true);
    expect(isLiveVoiceState({ ...told, unfulfilled: null })).toBe(true);
    expect(isLiveVoiceState({ ...told, unfulfilled: { id: 3, text: 'x', dismiss: 'Entendi', session: null } })).toBe(true);
    expect(isLiveVoiceState({ ...told, done: [{ id: 2 }] })).toBe(false);
  });

  it('lê a ação em andamento; fora do formato ela some e o retrato fica', () => {
    const read = (doing: unknown) => {
      const message = parseLiveVoiceMessage(JSON.stringify({ type: 'state', state: { ...state, doing } }));
      return message?.type === 'state' ? message.state.doing : 'recusado';
    };
    const closing = { id: 4, text: 'Fechando a sessão teste', session: { server: '', name: 'teste' } };
    expect(read(closing)).toEqual(closing);
    expect(read({ ...closing, session: null })).toEqual({ ...closing, session: null });
    expect(read(null)).toBeNull();
    expect(read(undefined)).toBeUndefined();
    expect(read({ id: 4 })).toBeNull();
  });

  it('audioLevel é RMS cru; ganho só entra na barra', () => {
    expect(liveVoiceRms({ audioLevel: 0.03 })).toBe(0.03);
    expect(liveVoiceBarLevel(0.03)).toBe(0.16);
    expect(liveVoiceRms({ audioLevel: 0 })).toBe(0);
    expect(liveVoiceRms({ audioLevel: NaN })).toBeNull();
  });

  it('usa delta de energia/duração e distingue falta de amostra de silêncio medido', () => {
    const previous = { totalAudioEnergy: 1, totalSamplesDuration: 10 };
    expect(liveVoiceRms({ totalAudioEnergy: 1.0025, totalSamplesDuration: 11 }, previous)).toBeCloseTo(0.05);
    expect(liveVoiceRms(previous, previous)).toBeNull();
    expect(liveVoiceRms({ totalAudioEnergy: 0, totalSamplesDuration: 1 }, { totalAudioEnergy: 0, totalSamplesDuration: 0 })).toBe(0);
    expect(liveVoiceRms({ totalAudioEnergy: 0.2, totalSamplesDuration: 1 }, previous)).toBeNull();
    expect(liveVoiceRms({})).toBeNull();
  });

  it('chave dos bastidores não muda quando a janela desliza nem quando a parcial fecha', () => {
    const lines = [{ kind: 'you' as const, at: 1 }, { kind: 'voice' as const, at: 2 }, { kind: 'heard' as const, at: 2 }, { kind: 'heard' as const, at: 2 }];
    expect(liveVoiceBackstageKeys(lines)).toEqual(['you-1', 'voice-2', 'heard-2', 'heard-2-1']);
    expect(liveVoiceBackstageKeys(lines.slice(1))).toEqual(['voice-2', 'heard-2', 'heard-2-1']);
    expect(liveVoiceBackstageKeys([{ kind: null }]), 'servidor antigo, sem hora').toEqual(['i0']);
  });
});
