import { describe, expect, it } from 'vitest';
import type { AssistantCard, AssistantTaskCard } from './assistant';
import {
  assistantSessionName, assistantTaskPrompt, buildQuickCreateBody, countOpenSuggestions, editedFields, folderLabel, launchFromCard,
  openCountKind, openedFromLaunch, sessionAccount, startSessionRef,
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
  });
  it('esforço não vai ao agente sem nível, e agente desconhecido fica de fora', () => {
    const c = card();
    expect(buildQuickCreateBody(c, { ...launchFromCard(c), provider: 'kimi' }, { name: 'x' }).effort).toBeUndefined();
    const unknown = buildQuickCreateBody(c, { ...launchFromCard(c), provider: 'gemini' }, { name: 'x' });
    expect(unknown.provider).toBeUndefined();
    expect(unknown.effort).toBe('high');
  });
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
