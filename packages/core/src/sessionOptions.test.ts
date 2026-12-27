import { describe, expect, it } from 'vitest';
import { canChooseSurface, CREATE_SESSION_PROVIDERS, effortLevels, hasExecutionMode,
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
  it('esforço do Claude: os do modelo; sem escolha ou sem o servidor dizer, a lista fixa', () => {
    const claude = [{ id: 'default', efforts: ['low', 'max'] }, { id: 'opus', efforts: ['low', 'high'] }, { id: 'old', efforts: [] }, { id: 'silent' }];
    expect(effortLevels('claude', claude, 'opus')).toEqual(['low', 'high']);
    expect(effortLevels('claude', claude, '')).toEqual(effortLevels('claude', [], ''));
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

