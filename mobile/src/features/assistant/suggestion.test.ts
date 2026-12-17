import { describe, expect, it, vi } from 'vitest';
import type { AssistantCard, AssistantLaunch, AssistantTaskSuggestion, CreateSessionBody, SessionInfo } from '@hangar/core';
import { dismissalReread, effortFor, folderChoices, launchSuggestion, machineChange, machineForServer, serverForMachine, sessionTarget, splitSessionRef } from './suggestion';
import { editLaunch, resetLaunch, setLaunchPhase, setSendTarget, useSuggestionState } from './suggestionState';

const card: AssistantTaskSuggestion = {
  id: 'c1', state: 'open', error: null, type: 'task', title: 'Medir os hooks', context: 'O doctor mostra 70 s.', cwd: '/h/pmedico',
  provider: 'claude', links: ['https://x/1'], machine: 'notebook', model: 'opus', effort: 'high', account: null,
};
const choice: AssistantLaunch = { machine: 'notebook', cwd: '/h/pmedico', provider: 'claude', model: 'opus', effort: 'high', account: null };
const idents = new Map([['srv-casa', 'casa'], ['srv-note', 'notebook']]);

describe('descarte sem resposta', () => {
  it('a releitura diz se o cartão escondido é este descarte', () => {
    const hidden = { ...card, state: 'hidden' as const, dismissed: 'later' as const };
    expect(dismissalReread({ ...hidden, dismissal: 'd1' }, 'd1')).toBe('mine');
    expect(dismissalReread({ ...hidden, dismissal: null }, 'd1')).toBe('mine');
    expect(dismissalReread({ ...hidden, dismissal: 'd2' }, 'd1')).toBe('other');
    expect(dismissalReread(card, 'd1')).toBe('open');
    expect(dismissalReread(null, 'd1')).toBe('unknown');
    expect(dismissalReread(undefined, 'd1')).toBe('unknown');
  });
});

describe('máquina do cartão e do app', () => {
  it('cartão sem máquina é a dona; com máquina, a do app com aquele identificador', () => {
    expect(serverForMachine(null, 'srv-casa', idents)).toBe('srv-casa');
    expect(serverForMachine('notebook', 'srv-casa', idents)).toBe('srv-note');
    expect(serverForMachine('vps', 'srv-casa', idents)).toBeNull();
  });
  it('escolher a dona grava sem máquina', () => {
    expect(machineForServer('srv-casa', 'srv-casa', idents)).toBeNull();
    expect(machineForServer('srv-note', 'srv-casa', idents)).toBe('notebook');
  });
});

describe('sessão noutra máquina', () => {
  it('"servidor::nome" abre na máquina daquele identificador; o nome sozinho, no servidor de reserva', () => {
    expect(splitSessionRef('notebook::pmedico')).toEqual({ machine: 'notebook', name: 'pmedico' });
    expect(splitSessionRef('pmedico')).toEqual({ machine: null, name: 'pmedico' });
    expect(sessionTarget('notebook::pmedico', 'srv-casa', 'srv-casa', idents)).toEqual({ serverId: 'srv-note', name: 'pmedico' });
    expect(sessionTarget('pmedico', 'srv-note', 'srv-casa', idents)).toEqual({ serverId: 'srv-note', name: 'pmedico' });
    expect(sessionTarget('vps::pmedico', 'srv-casa', 'srv-casa', idents)).toBeNull();
  });
});

describe('menus', () => {
  it('trocar a máquina solta a conta fixada; escolher a mesma não', () => {
    expect(machineChange({ machine: 'casa', cwd: null }, 'notebook', [])).toEqual({ machine: 'notebook', account: null });
    expect(machineChange({ machine: null, cwd: null }, 'notebook', [])).toEqual({ machine: 'notebook', account: null });
    expect(machineChange({ machine: 'notebook', cwd: '/h/x' }, 'notebook', [])).toEqual({ machine: 'notebook' });
  });
  it('trocar a máquina solta a pasta, menos quando ela está entre as recentes da máquina nova', () => {
    expect(machineChange({ machine: null, cwd: '/h/pmedico' }, 'notebook', ['/h/outra'])).toEqual({ machine: 'notebook', account: null, cwd: null });
    expect(machineChange({ machine: null, cwd: '/h/pmedico' }, 'notebook', ['/h/outra', '/h/pmedico/'])).toEqual({ machine: 'notebook', account: null });
  });
  it('trocar o modelo mantém o esforço só quando o modelo novo o aceita', () => {
    expect(effortFor('xhigh', ['low', 'medium', 'high'])).toBeNull();
    expect(effortFor('high', ['low', 'medium', 'high'])).toBe('high');
    expect(effortFor('high', [])).toBeNull();
    expect(effortFor(null, ['low'])).toBeNull();
  });
  it('pastas: a sugerida e a escolhida em cima, as recentes sem repetir', () => {
    expect(folderChoices('/a', '/b', ['/b', '/c', '/a'])).toEqual({ suggested: ['/a', '/b'], recent: ['/c'] });
    expect(folderChoices(null, null, ['/c'])).toEqual({ suggested: [], recent: ['/c'] });
  });
});

describe('Iniciar', () => {
  const session = { name: 'pmedico', cwd: '/h/pmedico', provider: 'claude', conta: 'claude:/h/.claude-felizardo', state: 'working' } as unknown as SessionInfo;
  const started = { ...card, state: 'started', session: 'pmedico' } as AssistantCard;
  const deps = (create: (b: CreateSessionBody) => Promise<SessionInfo>) => ({
    ownMachine: 'casa', taken: new Set<string>(), create, start: vi.fn(async (_s: string, _o: unknown) => started),
    startFailed: (e: string, s: string) => `marcação de ${s}: ${e}`,
  });

  it('cria no servidor dono com a máquina escolhida e marca com a conta que abriu de fato', async () => {
    const create = vi.fn(async (_b: CreateSessionBody) => session);
    const d = deps(create);
    expect(await launchSuggestion(card, choice, d)).toEqual({ ok: true, card: started });
    expect(create.mock.calls[0][0]).toMatchObject({ name: 'pmedico', machine: 'notebook', cwd: '/h/pmedico', provider: 'claude', model: 'opus',
      effort: 'high', initial_prompt: 'Medir os hooks\n\nO doctor mostra 70 s.\n\nhttps://x/1' });
    expect(create.mock.calls[0][0]).not.toHaveProperty('config_dir');
    expect(d.start).toHaveBeenCalledWith('notebook::pmedico', expect.objectContaining({ machine: 'notebook', account: '/h/.claude-felizardo' }));
  });

  it('na própria máquina o cartão guarda só o nome', async () => {
    const d = deps(async () => session);
    await launchSuggestion(card, { ...choice, machine: 'casa' }, d);
    expect(d.start).toHaveBeenCalledWith('pmedico', expect.anything());
    await launchSuggestion(card, { ...choice, machine: null }, d);
    expect(d.start).toHaveBeenLastCalledWith('pmedico', expect.anything());
  });

  it('nome em uso tenta o próximo uma vez', async () => {
    const create = vi.fn(async (b: CreateSessionBody) => {
      if (b.name === 'pmedico') throw Object.assign(new Error('em uso'), { code: 'erro_nome_em_uso' });
      return { ...session, name: b.name };
    });
    const d = deps(create);
    const out = await launchSuggestion(card, choice, d);
    expect(out.ok).toBe(true);
    expect(create.mock.calls.map((c) => c[0].name)).toEqual(['pmedico', 'pmedico-2']);
  });

  it('falha na criação não marca o cartão', async () => {
    const d = deps(async () => { throw new Error('máquina fora do ar'); });
    const out = await launchSuggestion(card, choice, d);
    expect(out).toEqual({ ok: false, error: expect.stringContaining('máquina fora do ar') });
    expect(d.start).not.toHaveBeenCalled();
  });

  it('falha só na marcação diz qual sessão abriu e a devolve; com ela, o próximo Iniciar só marca', async () => {
    const create = vi.fn(async (_b: CreateSessionBody) => session);
    const d = { ...deps(create), start: vi.fn(async (_s: string, _o: unknown): Promise<AssistantCard> => { throw new Error('409'); }) };
    const out = await launchSuggestion(card, choice, d);
    expect(out).toEqual({ ok: false, error: expect.stringMatching(/^marcação de pmedico: /),
      created: { ref: 'notebook::pmedico', name: 'pmedico', opened: expect.objectContaining({ machine: 'notebook' }) } });
    const again = { ...deps(create), created: out.ok ? null : out.created };
    expect(await launchSuggestion(card, choice, again)).toEqual({ ok: true, card: started });
    expect(create).toHaveBeenCalledTimes(1);
    expect(again.start).toHaveBeenCalledWith('notebook::pmedico', expect.objectContaining({ machine: 'notebook' }));
  });
});

describe('erro do Iniciar', () => {
  it('trocar a frase, mudar o destino ou voltar à sugestão apaga o erro; o Iniciar em curso fica', () => {
    useSuggestionState.setState({ edits: {}, targets: {}, newSession: {}, launch: {}, created: {}, sheet: null });
    setLaunchPhase('c1', { phase: 'error', error: 'falhou' });
    editLaunch(card, { cwd: '/h/outra' });
    expect(useSuggestionState.getState().launch.c1).toBeUndefined();
    setLaunchPhase('c1', { phase: 'error', error: 'falhou' });
    resetLaunch('c1');
    expect(useSuggestionState.getState().launch.c1).toBeUndefined();
    setLaunchPhase('c1', { phase: 'error', error: 'falhou' });
    setSendTarget('c1', 'outra');
    expect(useSuggestionState.getState().launch.c1).toBeUndefined();
    setLaunchPhase('c1', { phase: 'busy' });
    editLaunch(card, { cwd: '/h/x' });
    expect(useSuggestionState.getState().launch.c1).toEqual({ phase: 'busy' });
  });
});
