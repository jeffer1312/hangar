import { describe, expect, it } from 'vitest';
import type { AssistantCard, AssistantTaskCard } from './assistant';
import {
  assistantSessionName, assistantTaskPrompt, buildQuickCreateBody, countOpenSuggestions, editedFields, folderLabel, launchFromCard,
  launchEffortLevels, openCountKind, openedFromLaunch, sessionAccount, startSessionRef,
} from './assistantSuggestion';

const card = (over: Partial<AssistantTaskCard> = {}): AssistantTaskCard => ({
  type: 'task', title: 'Medir os hooks', context: 'O doctor mostra 70 s.', cwd: '/home/j/promedico/pmedico', provider: 'claude', links: [],
  machine: 'notebook', model: 'opus', effort: 'high', account: null, ...over,
});

describe('folderLabel', () => {
  it('mostra só o último segmento, em caminho Unix ou Windows', () => {
    expect(folderLabel('/home/j/promedico/pmedico')).toBe('pmedico');
    expect(folderLabel('/home/j/promedico/pmedico/')).toBe('pmedico');
    expect(folderLabel('C:\\src\\hangar')).toBe('hangar');
    expect(folderLabel('/')).toBe('/');
    expect(folderLabel(null)).toBe('');
  });
});

it('conta os cartões abertos e escolhe o texto da contagem', () => {
  const open = { id: 'a', state: 'open' } as AssistantCard;
  expect(countOpenSuggestions([open, { ...open, state: 'hidden' } as AssistantCard, null, open])).toBe(2);
  expect([0, 1, 2].map(openCountKind)).toEqual(['none', 'one', 'many']);
});

it('a frase começa no que o Assistente sugeriu, com vazio virando automático', () => {
  expect(launchFromCard(card({ account: '  ', effort: undefined }))).toEqual({
    machine: 'notebook', cwd: '/home/j/promedico/pmedico', provider: 'claude', model: 'opus', effort: null, account: null,
  });
});

it('marca como trocada só a parte que mudou; agente, modelo e esforço são uma parte só', () => {
  const initial = launchFromCard(card());
  expect(editedFields(initial, { ...initial })).toEqual([]);
  expect(editedFields(initial, { ...initial, effort: 'max' })).toEqual(['agent']);
  expect(editedFields(initial, { ...initial, machine: 'casa', account: '/home/j/.claude-b' })).toEqual(['machine', 'account']);
  expect(editedFields(initial, { ...initial, cwd: '/home/j/promedico/pmedico ' })).toEqual([]);
});

it('o pedido junta título, contexto e links como o diálogo de Nova sessão', () => {
  expect(assistantTaskPrompt(card())).toBe('Medir os hooks\n\nO doctor mostra 70 s.');
  expect(assistantTaskPrompt(card({ links: ['https://a', 'https://b'] }))).toBe('Medir os hooks\n\nO doctor mostra 70 s.\n\nhttps://a\nhttps://b');
});

describe('buildQuickCreateBody', () => {
  it('abre na outra máquina com o que a frase mostra; conta automática não vai', () => {
    const c = card();
    expect(buildQuickCreateBody(c, launchFromCard(c), { name: 'pmedico', ownMachine: 'casa' })).toEqual({
      name: 'pmedico', initial_prompt: 'Medir os hooks\n\nO doctor mostra 70 s.', cwd: '/home/j/promedico/pmedico', provider: 'claude',
      model: 'opus', effort: 'high', machine: 'notebook',
    });
  });
  it('a própria máquina não manda machine; a conta vira config_dir no Claude e codex_account no Codex', () => {
    const c = card();
    const own = buildQuickCreateBody(c, { ...launchFromCard(c), account: '/home/j/.claude-b' }, { name: 'x', ownMachine: 'notebook' });
    expect(own.machine).toBeUndefined();
    expect(own.config_dir).toBe('/home/j/.claude-b');
    expect(own.codex_account).toBeUndefined();
    const codex = buildQuickCreateBody(c, { ...launchFromCard(c), provider: 'codex', account: 'jeffer', machine: null }, { name: 'x' });
    expect(codex).toMatchObject({ provider: 'codex', codex_account: 'jeffer' });
    expect(codex.config_dir).toBeUndefined();
    expect(codex.machine).toBeUndefined();
    const agyExtra = buildQuickCreateBody(c, { ...launchFromCard(c), provider: 'antigravity', account: '/home/j/.antigravity-sec', machine: null }, { name: 'x' });
    expect(agyExtra).toMatchObject({ provider: 'antigravity', config_dir: '/home/j/.antigravity-sec' });
    expect(agyExtra.headless).toBeUndefined();
    const agyDefault = buildQuickCreateBody(c, { ...launchFromCard(c), provider: 'antigravity', account: 'default', machine: null }, { name: 'x' });
    expect(agyDefault.config_dir).toBeUndefined();
    const agyThere = buildQuickCreateBody(c, { ...launchFromCard(c), provider: 'antigravity', account: 'default', machine: 'casa' }, { name: 'x', ownMachine: 'notebook' });
    expect(agyThere).toMatchObject({ machine: 'casa', config_dir: 'default' });
  });
  it('esforço não vai ao agente sem nível, e agente desconhecido fica de fora', () => {
    const c = card();
    expect(buildQuickCreateBody(c, { ...launchFromCard(c), provider: 'kimi' }, { name: 'x' }).effort).toBeUndefined();
    // O Antigravity aceita os níveis do Claude.
    expect(buildQuickCreateBody(c, { ...launchFromCard(c), provider: 'antigravity' }, { name: 'x' })).toMatchObject({ provider: 'antigravity', effort: 'high' });
    const unknown = buildQuickCreateBody(c, { ...launchFromCard(c), provider: 'gemini' }, { name: 'x' });
    expect(unknown.provider).toBeUndefined();
    expect(unknown.effort).toBe('high');
  });
});

it('o menu de esforço da frase dá ao Antigravity os níveis do Claude e segue a Nova sessão nos outros', () => {
  expect(launchEffortLevels('antigravity', [], '')).toEqual(['low', 'medium', 'high', 'xhigh', 'max']);
  expect(launchEffortLevels('kimi', [], '')).toEqual([]);
  expect(launchEffortLevels('codex', [{ id: 'gpt', efforts: ['low', 'high'] } as never], 'gpt')).toEqual(['low', 'high']);
});

it('o nome vem da pasta sem repetir os que existem', () => {
  expect(assistantSessionName({ cwd: '/home/j/promedico/pmedico' }, new Set(['pmedico']))).toBe('pmedico-2');
  expect(assistantSessionName({ cwd: null }, new Set())).toBe('sessao');
});

it('o que abriu de fato usa a conta real da sessão criada', () => {
  const choice = launchFromCard(card());
  expect(sessionAccount({ provider: 'claude', conta: 'claude:/home/j/.claude' })).toBe('/home/j/.claude');
  expect(sessionAccount({ provider: 'codex', codex_account: 'jeffer', conta: 'claude:/x' })).toBe('jeffer');
  expect(sessionAccount({ provider: 'pi', conta: 'chave:deepseek' })).toBeNull();
  expect(openedFromLaunch(choice, { provider: 'claude', cwd: '/home/j/promedico/pmedico', conta: 'claude:/home/j/.claude' })).toEqual({
    machine: 'notebook', cwd: '/home/j/promedico/pmedico', provider: 'claude', model: 'opus', effort: 'high', account: '/home/j/.claude',
    account_auto: true,
  });
  // A resposta da criação (`POST /api/sessions`): conta, modelo e esforço com que abriu, também os do padrão salvo.
  const created = { name: 'pmedico', cwd: '/home/j/promedico/pmedico', provider: 'claude', model: 'claude-opus-5', effort: 'max', codex_account: null,
    config_dir: '/home/j/.claude-b', conta: null, state: 'working' } as const;
  expect(sessionAccount(created)).toBe('/home/j/.claude-b');
  expect(openedFromLaunch({ ...choice, model: null, effort: null }, created)).toMatchObject({
    model: 'claude-opus-5', effort: 'max', account: '/home/j/.claude-b', account_auto: true,
  });
  expect(openedFromLaunch(choice, created)).toMatchObject({ model: 'claude-opus-5', effort: 'max' });
  const codex = openedFromLaunch({ ...choice, provider: 'codex', model: null, effort: null },
    { cwd: '/p', provider: 'codex', model: 'gpt-5.5', effort: 'high', codex_account: 'work', config_dir: null });
  expect(codex).toMatchObject({ provider: 'codex', model: 'gpt-5.5', effort: 'high', account: 'work' });
  const fixed = openedFromLaunch({ ...choice, account: '/home/j/.claude-b' });
  expect(fixed.account).toBe('/home/j/.claude-b');
  expect(fixed.account_auto).toBe(false);
});

it('a sessão aberta noutra máquina vai ao start como máquina::nome; na própria, só o nome', () => {
  expect(startSessionRef('casa', 'notebook', 'pmedico')).toBe('notebook::pmedico');
  expect(startSessionRef('casa', 'casa', 'pmedico')).toBe('pmedico');
  expect(startSessionRef('casa', null, 'pmedico')).toBe('pmedico');
  expect(startSessionRef(null, '  ', 'pmedico')).toBe('pmedico');
  expect(startSessionRef(null, 'notebook', 'pmedico')).toBe('notebook::pmedico');
});
