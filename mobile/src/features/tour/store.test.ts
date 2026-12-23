import { beforeEach, describe, expect, it, vi } from 'vitest';

const { memory, servers, tourProgressFor } = vi.hoisted(() => ({
  memory: new Map<string, string>(),
  servers: { list: [] as { id: string; label: string; baseUrl: string; token: string; invite?: boolean; disabled?: boolean }[], vaultRead: false },
  tourProgressFor: vi.fn(),
}));
vi.mock('react-native-mmkv', () => ({
  createMMKV: () => ({
    getString: (key: string) => memory.get(key),
    set: (key: string, value: string) => { memory.set(key, value); },
  }),
}));
vi.mock('../../stores/servers', () => ({
  useServers: { getState: () => ({ servers: servers.list, ready: servers.vaultRead, vaultReadable: servers.vaultRead }) },
  ownServers: (list: { invite?: boolean }[]) => list.filter((s) => !s.invite),
}));
vi.mock('../../net/demo', () => ({ DEMO_BASE_URL: 'http://127.0.0.1:1' }));
vi.mock('../../ui/haptics', () => ({ haptic: { selection: vi.fn(), success: vi.fn() } }));
vi.mock('@hangar/core', async (original) => ({ ...(await original<typeof import('@hangar/core')>()), tourProgressFor, registrarDiag: vi.fn() }));

import { MOBILE_OVERVIEW_VERSION, MOBILE_TIPS, MOBILE_TOUR_DONE, MOBILE_TOUR_SKIPPED, mobileTourVersionMark } from '@hangar/core';
import { addTips, dropStalledStep, dropTip, leaveTips, nextInTips, planTour, replayTour, skipTips, startAreaTour, startTips, syncTour, tipSeen, tipShown, tourAction, tourChoice, useTour } from './store';
import { tipsOfPage } from './tipRun';
import { useAnchors } from './anchors';

const casa = { id: 'casa', label: 'Casa', baseUrl: 'https://casa.test', token: 't' };

beforeEach(() => {
  memory.clear();
  tourProgressFor.mockReset();
  servers.list = [casa];
  servers.vaultRead = false;
  useTour.setState({ progress: {}, synced: false, planned: false, replay: false, run: null, tips: [], tipsHeld: false, tipRun: null });
  useAnchors.setState({ onScreen: [] });
});

describe('sincronização do visto', () => {
  it('junta o que o servidor tem e devolve a ele o que faltava', async () => {
    useTour.setState({ progress: { tips: ['mobile-tip:media'] } });
    tourProgressFor.mockImplementation(async (_s: unknown, patch?: unknown) => patch ? {} : { tour: 'done', tips: [MOBILE_TOUR_SKIPPED] });
    await syncTour();
    const { progress, synced } = useTour.getState();
    expect(synced).toBe(true);
    expect(progress.tour).toBe('done');
    expect(progress.tips).toEqual(['mobile-tip:media', MOBILE_TOUR_SKIPPED]);
    const puts = tourProgressFor.mock.calls.filter((call) => call[1]);
    expect(puts).toHaveLength(1);
    expect(puts[0][1].tips).toContain('mobile-tip:media');
    expect(JSON.parse(memory.get('tour.progress.v1')!).tips).toContain(MOBILE_TOUR_SKIPPED);
  });

  it('servidor que já tem tudo não recebe PUT', async () => {
    tourProgressFor.mockResolvedValue({ tips: ['mobile-tip:media'] });
    useTour.setState({ progress: { tips: ['mobile-tip:media'] } });
    await syncTour();
    expect(tourProgressFor.mock.calls.filter((call) => call[1])).toHaveLength(0);
  });

  it('não fala com a demonstração, com convite nem com servidor desligado', async () => {
    servers.list = [{ ...casa, id: 'demo', baseUrl: 'http://127.0.0.1:1' }, { ...casa, id: 'par', invite: true }, { ...casa, id: 'off', disabled: true }, casa];
    tourProgressFor.mockResolvedValue({});
    await syncTour();
    expect(tourProgressFor.mock.calls.map((call) => call[0].id)).toEqual(['casa']);
  });

  it('sem nenhuma resposta o visto segue desconhecido e a próxima chamada tenta de novo', async () => {
    tourProgressFor.mockRejectedValueOnce(new Error('fora do ar'));
    await syncTour();
    expect(useTour.getState().synced).toBe(false);
    servers.list = [];
    await syncTour();
    expect(useTour.getState().synced).toBe(false);
    servers.list = [casa];
    tourProgressFor.mockResolvedValue({ tips: [MOBILE_TOUR_DONE] });
    await syncTour();
    expect(useTour.getState().synced).toBe(true);
    expect(useTour.getState().progress.tips).toContain(MOBILE_TOUR_DONE);
  });

  it('cofre lido sem máquina própria (só demonstração ou convite): o visto é só o deste aparelho', async () => {
    servers.list = [{ ...casa, id: 'demo', baseUrl: 'http://127.0.0.1:1' }, { ...casa, id: 'par', invite: true }];
    servers.vaultRead = true;
    await syncTour();
    expect(tourProgressFor).not.toHaveBeenCalled();
    expect(useTour.getState().synced).toBe(true);
  });

  it('servidor que só não tem a rota conta como resposta', async () => {
    tourProgressFor.mockResolvedValue(null);
    await syncTour();
    expect(useTour.getState().synced).toBe(true);
  });

  it('pedido com outra rodada em voo roda mais uma, e ela lê o servidor que chegou', async () => {
    let release!: () => void;
    tourProgressFor.mockImplementationOnce(() => new Promise((resolve) => { release = () => resolve({}); }));
    tourProgressFor.mockResolvedValue({});
    const first = syncTour();
    const nova = { ...casa, id: 'nova', baseUrl: 'https://nova.test' };
    servers.list = [casa, nova];
    const second = syncTour();
    expect(syncTour()).toBe(second);
    release();
    await Promise.all([first, second]);
    const read = tourProgressFor.mock.calls.filter((call) => !call[1]).map((call) => call[0].id);
    expect(read).toEqual(['casa', 'casa', 'nova']);
  });
});

const TIPS = MOBILE_TIPS.map((t) => t.id);

describe('dicas de uma página em sequência', () => {
  const tip = (id: string) => MOBILE_TIPS.find((t) => t.id === id)!;
  const three = [tip('memory-team'), tip('memory-semantic'), tip('memory-sync')];
  const current = () => { const run = useTour.getState().tipRun; return run ? run.tips[run.index].id : null; };
  const seen = () => useTour.getState().progress.tips ?? [];
  beforeEach(() => { tourProgressFor.mockResolvedValue({}); });

  it('Próxima marca uma por uma; o Entendi da última encerra e começa a espera entre páginas', () => {
    startTips(three, null);
    expect(current()).toBe('memory-team');
    nextInTips();
    expect(current()).toBe('memory-semantic');
    expect(seen()).toEqual(['mobile-tip:memory-team']);
    expect(useTour.getState().tipsHeld).toBe(false);
    nextInTips();
    nextInTips();
    expect(useTour.getState().tipRun).toBeNull();
    expect(seen()).toHaveLength(3);
    expect(useTour.getState().tipsHeld).toBe(true);
  });

  it('Pular dicas deixa todas vistas de uma vez, no aparelho e num pedido só ao servidor', () => {
    startTips(three, null);
    skipTips();
    expect(useTour.getState().tipRun).toBeNull();
    const keys = three.map((t) => `mobile-tip:${t.id}`);
    expect([...seen()].sort()).toEqual([...keys].sort());
    expect(tourProgressFor.mock.calls.filter((call) => call[1])).toEqual([[casa, { tips: keys }]]);
    expect(tipsOfPage(MOBILE_TIPS, three.map((t) => t.id), new Set(), useTour.getState().progress)).toEqual([]);
  });

  it('sair da página conta só a que apareceu; a peça que não veio sai da fila sem ser dada como vista', () => {
    startTips(three, null);
    dropTip(true);
    expect(current()).toBe('memory-semantic');
    expect(seen()).toEqual([]);
    tipShown();
    leaveTips();
    expect(useTour.getState().tipRun).toBeNull();
    expect(seen()).toEqual(['mobile-tip:memory-semantic']);
  });

  it('peça que carrega depois entra no fim, sem repetir as que já estão', () => {
    startTips(three.slice(0, 1), null);
    addTips(three.slice(0, 2));
    expect(useTour.getState().tipRun?.tips.map((t) => t.id)).toEqual(['memory-team', 'memory-semantic']);
  });

  it('a página que publica a ordem manda nela; sem ordem, valem as peças na tela', () => {
    const order = ['memory-sync', 'memory-team'];
    expect(tipsOfPage(MOBILE_TIPS, order, new Set(), {}).map((t) => t.id)).toEqual(order);
    expect(tipsOfPage(MOBILE_TIPS, null, new Set(['settings-memory-sync']), {}).map((t) => t.id)).toEqual(['memory-sync']);
    expect(tipsOfPage(MOBILE_TIPS, order, new Set(), { tips: ['mobile-tip:memory-sync'] }).map((t) => t.id)).toEqual(['memory-team']);
    expect(tipsOfPage(MOBILE_TIPS, order, new Set(), { tips_off: { on: true, at: '2026-12-01T00:00:00Z' } })).toEqual([]);
  });
});

describe('volta do tour', () => {
  beforeEach(() => { useTour.setState({ synced: true }); });
  const step = () => { const run = useTour.getState().run!; return run.index === null ? null : run.steps[run.index].id; };

  it('sem o visto dos servidores nem tour nem dica, e os dois são planejados quando ele chega', () => {
    useTour.setState({ synced: false });
    planTour(2);
    expect(useTour.getState().planned).toBe(false);
    expect(useTour.getState().run).toBeNull();
    expect(useTour.getState().tips).toEqual([]);
    useTour.setState({ synced: true });
    planTour(2);
    expect(useTour.getState().run?.steps.map((s) => s.id)).toEqual(['new', 'sessions', 'search', 'tours']);
    expect(useTour.getState().tips.map((t) => t.id)).toEqual(TIPS);
  });

  it('no modo nova conversa as peças da lista viram dica', () => {
    planTour(2, 'newConversation');
    expect(useTour.getState().run?.steps.map((s) => s.id)).toEqual(['tours']);
    expect(useTour.getState().tips.map((t) => t.id)).toEqual(['tour-new', 'tour-sessions', 'tour-search', ...TIPS]);
  });

  it('passo sem peça na tela dele vira dica e o tour segue; o último que sai encerra com skipped', () => {
    tourProgressFor.mockResolvedValue({});
    planTour(2);
    useAnchors.setState({ onScreen: ['list-search'] });
    dropStalledStep();
    expect(step()).toBe('sessions');
    expect(useTour.getState().tips.map((t) => t.id)).toEqual(['tour-new', ...TIPS]);
    for (const others of [['list-search'], ['home-more'], ['list-search']]) { useAnchors.setState({ onScreen: others }); dropStalledStep(); }
    expect(useTour.getState().run?.index).toBeNull();
    expect(useTour.getState().progress.tips).toContain(MOBILE_TOUR_SKIPPED);
    expect(useTour.getState().tips.filter((t) => t.id === 'tour-new')).toHaveLength(1);
  });

  it('tour visto antes das versões mostra só o passo novo; visto na versão atual, nada', () => {
    useTour.setState({ progress: { tips: [MOBILE_TOUR_DONE] } });
    planTour(2);
    expect(useTour.getState().run?.steps.map((s) => s.id)).toEqual(['tours']);
    expect(useTour.getState().run?.fresh).toBe(true);
    useTour.setState({ planned: false, progress: { tips: [MOBILE_TOUR_DONE, mobileTourVersionMark(MOBILE_OVERVIEW_VERSION)] } });
    planTour(2);
    expect(useTour.getState().run).toBeNull();
    expect(useTour.getState().tips.map((t) => t.id)).toEqual(TIPS);
  });

  it('tour visto só no PC não esconde o do celular', () => {
    useTour.setState({ progress: { tour: 'done' } });
    planTour(2);
    expect(step()).toBe('new');
  });

  it('a última ação grava done e a versão no aparelho e manda só isso aos servidores', () => {
    tourProgressFor.mockResolvedValue({});
    planTour(2);
    for (const id of ['new', 'menu', 'search']) tourAction(id);
    expect(useTour.getState().progress.tips ?? []).not.toContain(MOBILE_TOUR_DONE);
    tourAction('tours');
    expect(useTour.getState().progress.tips).toContain(MOBILE_TOUR_DONE);
    expect(tourProgressFor).toHaveBeenCalledWith(casa, { tips: [MOBILE_TOUR_DONE, mobileTourVersionMark(MOBILE_OVERVIEW_VERSION)] });
  });

  it('voltar recua um passo; ver o tour de novo planeja outra volta mesmo já visto', () => {
    tourProgressFor.mockResolvedValue({});
    planTour(2);
    tourChoice('next');
    tourChoice('back');
    expect(step()).toBe('new');
    tourChoice('skipTour');
    expect(useTour.getState().progress.tips).toContain(MOBILE_TOUR_SKIPPED);
    replayTour();
    expect(useTour.getState().planned).toBe(false);
    planTour(2);
    expect(useTour.getState().run?.index).toBe(0);
    expect(useTour.getState().replay).toBe(false);
  });

  it('o tour de área não grava nada e o plano da visão geral não o tira da tela', () => {
    tourProgressFor.mockResolvedValue({});
    startAreaTour('conversation', 2, 'sessions');
    planTour(2);
    expect(useTour.getState().run?.which).toBe('conversation');
    for (let i = 0; i < 5; i++) tourChoice('next');
    expect(useTour.getState().run?.index).toBeNull();
    // Só o visto das dicas que o tour mostrou; o tour de área em si não grava nada.
    expect(useTour.getState().progress.tips).toEqual(['mobile-tip:media', 'mobile-tip:session-description']);
    expect(useTour.getState().progress.tips?.some((t) => t.startsWith('mobile-tour'))).toBe(false);
  });

  it('passo de área que também é dica conta como visto ao passar', () => {
    tourProgressFor.mockResolvedValue({});
    planTour(2);
    startAreaTour('conversation', 2, 'sessions');
    for (let i = 0; i < 4; i++) tourChoice('next');
    expect(useTour.getState().progress.tips).toEqual(['mobile-tip:media']);
    tourChoice('next');
    expect(useTour.getState().progress.tips).toEqual(['mobile-tip:media', 'mobile-tip:session-description']);
  });

  it('o Entendi de uma dica marca a hora para a próxima esperar', () => {
    tourProgressFor.mockResolvedValue({});
    tipSeen('media');
    expect(useTour.getState().tipsHeld).toBe(true);
    expect(useTour.getState().progress.tips).toContain('mobile-tip:media');
  });
});
