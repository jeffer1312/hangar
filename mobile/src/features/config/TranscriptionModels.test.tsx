// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { TranscriptionModels as Catalog } from '@hangar/core';
import { TranscriptionModels } from './TranscriptionModels';
import { useServerConfig, type ServerConfig } from './serverConfig';
import * as m from '@hangar/core/src/paraglide/messages';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const A = { id: 'a', label: 'A', baseUrl: 'https://a.test', token: 't' };
const B = { id: 'b', label: 'B', baseUrl: 'https://b.test', token: 't' };
const calls = vi.hoisted(() => ({
  server: null as unknown, config: vi.fn(), patch: vi.fn(), list: vi.fn(), select: vi.fn(), measure: vi.fn(), toastErro: vi.fn(),
}));

vi.mock('../../stores/servers', () => ({
  useServers: (selector: (state: { active: () => unknown }) => unknown) => selector({ active: () => calls.server }),
}));
vi.mock('@hangar/core', async (original) => ({
  ...await original<typeof import('@hangar/core')>(),
  getConfigForServer: calls.config, patchConfigForServer: calls.patch,
  getTranscriptionModels: calls.list, selectTranscriptionModel: calls.select, measureTranscriptionModel: calls.measure,
}));
vi.mock('expo-router', () => ({ useFocusEffect: () => {} }));
vi.mock('./Pagina', () => ({ Pagina: () => null }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
vi.mock('../../ui/Toast', () => ({ toast: { ok: vi.fn(), erro: calls.toastErro } }));

const FIRST = { id: 'or', kind: 'openai', name: 'OpenRouter', base_url: 'https://openrouter.ai/api/v1', api_key: '••••7K4M', model: 'm/one' };
const SECOND = { ...FIRST, id: 'el', kind: 'elevenlabs', name: 'ElevenLabs', base_url: '', model: 'scribe_v2' };
const catalog = (selected: string, suffix = ''): Catalog => ({
  provider: { id: 'or', kind: 'openai', name: 'OpenRouter' }, selected, listed: true, stale: false,
  models: ['one', 'two', 'three'].map((name) => ({
    id: `m/${name}`, name: name + suffix, suggested: name !== 'three', price_per_hour: 0.1, measured: null,
  })),
});

let root: Root;
let container: HTMLDivElement;
let cfg: ServerConfig;
const onAnswer = vi.fn();

function Page() {
  cfg = useServerConfig();
  return cfg.load.status === 'ready' ? createElement(TranscriptionModels, { cfg, onAnswer }) : null;
}
const render = () => act(async () => root.render(createElement(Page)));
const button = (label: string) => [...container.querySelectorAll('button')].find((el) => el.getAttribute('aria-label')?.startsWith(label))!;
const click = (label: string) => act(async () => button(label).click());
const checked = (label: string) => button(label).getAttribute('aria-checked');

beforeEach(() => {
  vi.resetAllMocks();
  calls.server = A;
  calls.config.mockResolvedValue({ campos: { transcription_providers: { valor: [FIRST, SECOND], definido: true, origem: 'app' } } });
  calls.patch.mockImplementation(async (_server, sent) => ({ campos: { transcription_providers: { valor: sent.transcription_providers } } }));
  calls.list.mockResolvedValue(catalog('m/one'));
  container = document.createElement('div');
  root = createRoot(container);
});
afterEach(async () => { await act(async () => root.unmount()); });

describe('modelo da transcrição', () => {
  it('o toque grava na hora e o Salvar da página não devolve o modelo antigo', async () => {
    calls.select.mockResolvedValue(catalog('m/two'));
    await render();
    act(() => { cfg.stage('transcription_providers', [FIRST, { ...SECOND, name: 'Reserva' }]); });
    await click('two');
    expect(calls.select).toHaveBeenCalledExactlyOnceWith(A, 'm/two', 'or');
    expect([checked('one'), checked('two')]).toEqual(['false', 'true']);
    await act(async () => cfg.save());
    const [, sent] = calls.patch.mock.calls[0];
    expect(sent.transcription_providers.map((p: { name: string; model: string }) => [p.name, p.model]))
      .toEqual([['OpenRouter', 'm/two'], ['Reserva', 'scribe_v2']]);
    expect(calls.list).toHaveBeenCalledTimes(1);
  });

  it('marca antes da resposta e volta ao anterior quando falha', async () => {
    let fail!: (error: Error) => void;
    calls.select.mockReturnValue(new Promise((_, reject) => { fail = reject; }));
    await render();
    await click('two');
    expect(checked('two')).toBe('true');
    expect(cfg.externalBusy).toBe(true);
    await act(async () => fail(new Error('sem rota')));
    expect([checked('one'), checked('two')]).toEqual(['true', 'false']);
    expect(cfg.externalBusy).toBe(false);
    expect(calls.toastErro).toHaveBeenCalledWith(`${m.transcription_models_select_failed()} sem rota`);
  });

  it('mede um por vez e Parar não pede o próximo', async () => {
    let finish!: (value: unknown) => void;
    calls.measure.mockReturnValue(new Promise((resolve) => { finish = resolve; }));
    await render();
    await click(m.transcription_models_measure());
    expect(calls.measure).toHaveBeenCalledExactlyOnceWith(A, 'm/one');
    await click(m.transcription_models_stop());
    await act(async () => finish({ model: 'm/one', ms: 1100, at: 1_798_300_000 }));
    expect(calls.measure).toHaveBeenCalledTimes(1);
    expect(button('one').getAttribute('aria-label')).not.toContain(m.transcription_models_unmeasured());
    expect(button('two').getAttribute('aria-label')).toContain(m.transcription_models_unmeasured());
  });

  it('servidor sem a rota deixa o campo de texto da página', async () => {
    calls.list.mockRejectedValue(Object.assign(new Error('404'), { status: 404 }));
    await render();
    expect(onAnswer).toHaveBeenLastCalledWith({ hasRoute: false, legacyModel: true });
    expect(container.textContent).toBe('');
  });

  it('primeira falha da lista devolve o campo de texto e deixa tentar de novo', async () => {
    calls.list.mockRejectedValue(Object.assign(new Error('502'), { status: 502 }));
    await render();
    expect(onAnswer).toHaveBeenLastCalledWith({ hasRoute: true, legacyModel: true });
    expect(button(m.transcription_models_retry())).toBeDefined();
  });

  it('serviço trocado em outro aparelho: avisa e relê a configuração e a lista', async () => {
    calls.select.mockRejectedValue(Object.assign(new Error('409'), { status: 409, code: 'erro_transcription_provider_changed' }));
    await render();
    calls.config.mockResolvedValue({ campos: { transcription_providers: { valor: [SECOND, FIRST], definido: true, origem: 'app' } } });
    calls.list.mockResolvedValue({ ...catalog('m/two', '-b'), provider: { id: 'el', kind: 'elevenlabs', name: 'ElevenLabs' } });
    await click('two');
    expect(calls.toastErro).toHaveBeenCalledExactlyOnceWith(m.transcription_models_select_failed());
    expect(checked('two-b')).toBe('true');
    expect(cfg.externalBusy).toBe(false);
  });

  it('modelo que falhou vai para o fim e o motivo aparece uma vez', async () => {
    const list = catalog('m/one');
    list.models[0].measured = { ms: 900, at: 1_798_300_000 };
    calls.list.mockResolvedValue(list);
    calls.measure.mockImplementation(async (_server, model) => {
      if (model === 'm/one') throw Object.assign(new Error('vagas ocupadas'), { status: 503 });
      return { model, ms: 1200, at: 1_798_300_000 };
    });
    await render();
    await click(m.transcription_models_measure());
    const names = [...container.querySelectorAll('[role="radio"]')].map((el) => el.getAttribute('aria-label')!.split(',')[0])
      .filter((name) => ['one', 'two', 'three'].includes(name));
    expect(names).toEqual(['two', 'one']);
    expect(button('one').getAttribute('aria-label')).toContain(m.transcription_models_measure_failed());
    expect(calls.toastErro).toHaveBeenCalledExactlyOnceWith('vagas ocupadas');
  });

  it('sem resposta do Hangar a rodada para e não culpa o modelo', async () => {
    calls.measure.mockRejectedValue(new Error('sem rota'));
    await render();
    await click(m.transcription_models_measure());
    expect(calls.measure).toHaveBeenCalledTimes(1);
    expect(container.textContent).not.toContain(m.transcription_models_measure_failed());
    expect(calls.toastErro).toHaveBeenCalledExactlyOnceWith('sem rota');
  });

  it.each([
    { code: 'network', text: m.transcription_models_offline, disabled: true },
    { code: 'http_429', text: m.transcription_models_outdated, disabled: false },
  ])('lista guardada com $code: texto e Medir seguem o motivo', async ({ code, text, disabled }) => {
    calls.list.mockResolvedValue({ ...catalog('m/one'), stale: true, stale_code: code });
    await render();
    expect(container.textContent).toContain(text());
    expect(button(m.transcription_models_measure()).disabled).toBe(disabled);
  });

  it('descarta a lista do servidor que ficou para trás', async () => {
    let late!: (value: Catalog) => void;
    calls.list.mockImplementation((server) => (server === A ? new Promise((resolve) => { late = resolve; }) : Promise.resolve(catalog('m/one', '-b'))));
    await render();
    calls.server = B;
    await render();
    await act(async () => late(catalog('m/two', '-a')));
    expect(button('one-b')).toBeDefined();
    expect(button('two-a')).toBeUndefined();
  });
});
