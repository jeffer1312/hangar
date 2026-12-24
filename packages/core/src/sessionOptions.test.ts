import { describe, expect, it } from 'vitest';
import { canChooseSurface, contextModel, CREATE_SESSION_PROVIDERS, effortLevels, engineModelChoice, hasContext, hasExecutionMode,
  KIMI_OPEN_PERMISSION_MODES, permissionModes, SESSION_PROVIDERS } from './sessionOptions';

describe('opções de abertura', () => {
  it('Kimi oferece os modos com flag de abertura, sem inventar manual na CLI', () => {
    expect(KIMI_OPEN_PERMISSION_MODES).toEqual(['yolo', 'auto']);
    expect(permissionModes('kimi', false)).toEqual([]);
  });
  it('esforço: lista fixa por provider, a do Codex vem do modelo, o Kimi não tem', () => {
    expect(effortLevels('omp', [], '')).toEqual(effortLevels('pi', [], ''));
    expect(effortLevels('kimi', [], '')).toEqual([]);
    const codex = [{ id: 'gpt-x', efforts: ['low', 'ultra'] }];
    expect(effortLevels('codex', codex, 'gpt-x')).toEqual(['low', 'ultra']);
    expect(effortLevels('codex', codex, '')).toEqual([]);
  });
  it('esforço do Claude: os do modelo, os da linha padrão sem escolha, e a lista fixa quando o servidor não os diz', () => {
    const claude = [{ id: 'default', efforts: ['low', 'max'] }, { id: 'opus', efforts: ['low', 'high'] }, { id: 'old', efforts: [] }, { id: 'silent' }];
    expect(effortLevels('claude', claude, 'opus')).toEqual(['low', 'high']);
    expect(effortLevels('claude', claude, '')).toEqual(['low', 'max']);
    expect(effortLevels('claude', claude, 'old')).toEqual([]);
    expect(effortLevels('claude', claude, 'silent')).toEqual(effortLevels('claude', [], ''));
    expect(effortLevels('claude', [], '')).toContain('xhigh');
  });

  it('permissão: Claude sempre, Codex só sem terminal, o resto nunca', () => {
    expect(permissionModes('claude', false)[0]).toBe('plan');
    expect(permissionModes('codex', false)).toEqual([]);
    expect(permissionModes('codex', true)).toContain('Full Access');
    expect(permissionModes('pi', true)).toEqual([]);
  });

  it('Antigravity: com terminal não oferece o modo que pergunta, sem terminal oferece', () => {
    expect(permissionModes('antigravity', false)).toEqual(['plan', 'acceptEdits', 'auto', 'bypassPermissions']);
    expect(permissionModes('antigravity', true)).toContain('manual');
    expect(effortLevels('antigravity', [{ id: 'gemini-4-neon-high' }], 'gemini-4-neon-high')).toEqual([]);
  });

  it('Antigravity entra na criação do Expo, com e sem terminal', () => {
    expect(CREATE_SESSION_PROVIDERS).toContain('antigravity');
    expect(SESSION_PROVIDERS).not.toContain('antigravity');
    for (const p of SESSION_PROVIDERS) expect(CREATE_SESSION_PROVIDERS).toContain(p);
    expect(canChooseSurface('antigravity')).toBe(true);
    expect(hasExecutionMode('antigravity')).toBe(false);
    expect(canChooseSurface('claude') && canChooseSurface('codex')).toBe(true);
    expect(hasExecutionMode('claude') && hasExecutionMode('codex')).toBe(true);
    expect(canChooseSurface('pi')).toBe(false);
  });

  it('OpenCode entra na criação do Expo, com os mesmos modos com e sem terminal e esforço por modelo', () => {
    expect(CREATE_SESSION_PROVIDERS).toContain('opencode');
    expect(SESSION_PROVIDERS).not.toContain('opencode');
    expect(canChooseSurface('opencode')).toBe(true);
    expect(permissionModes('opencode', true)).toEqual(['plan', 'manual', 'acceptEdits', 'bypassPermissions']);
    expect(permissionModes('opencode', false)).toEqual(permissionModes('opencode', true));
    const models = [{ id: 'openai/gpt-x', efforts: ['low', 'high'] }, { id: 'local/sem-esforco', efforts: [] }];
    expect(effortLevels('opencode', models, 'openai/gpt-x')).toEqual(['low', 'high']);
    expect(effortLevels('opencode', models, 'local/sem-esforco')).toEqual([]);
    expect(effortLevels('opencode', models, '')).toEqual([]);
  });
});

describe('contextModel', () => {
  it('põe e tira o [1m] sem duplicar', () => {
    expect(contextModel('gpt-5.5', true)).toBe('gpt-5.5[1m]');
    expect(contextModel('gpt-5.5[1m]', true)).toBe('gpt-5.5[1m]');
    expect(contextModel('gpt-5.5[1m]', false)).toBe('gpt-5.5');
    expect(hasContext('gpt-5.5[1m]')).toBe(true);
    expect(hasContext('gpt-5.5')).toBe(false);
  });
});

describe('engineModelChoice', () => {
  const res = (current: string) => ({ kind: 'engine' as const, engine: 'gpt', current: { model: current },
    models: [{ id: 'gpt-5.5', supports_fast: true }, { id: 'gpt-5.6', supports_fast: true }, { id: 'gpt-4o' }] });
  it('troca de modelo mantém o 1M quando o novo aceita', () => {
    expect(engineModelChoice(res('gpt-5.5[1m]'), 'gpt-5.6')).toBe('gpt-5.6[1m]');
    expect(engineModelChoice(res('gpt-5.5[1m]'), 'gpt-4o')).toBe('gpt-4o');
    expect(engineModelChoice(res('gpt-5.5'), 'gpt-5.6')).toBe('gpt-5.6');
  });
});
