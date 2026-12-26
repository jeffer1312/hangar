import { describe, expect, it } from 'vitest';
import { modelMentionGroups, modelRefFrom, type AgentAccount } from './agentModels';
import type { ModelRef } from './contextRefs';

const account = (provider: string, id: string | null, label: string, models: [string, string][], used: number | null = null): AgentAccount =>
  ({ provider, account: id, label, used_pct: used, models: models.map(([m, name]) => ({ id: m, name })) });

const agents = [
  account('claude', '/h/.claude', 'Casa', [['opus', 'Opus 5.6'], ['haiku', 'Haiku 5.5']], 11),
  account('claude', '/h/.claude-b', 'Trabalho', [['opus', 'Opus 5.6']], 35),
  account('antigravity', 'default', 'Google', [['claude-opus', 'Opus 5.6']]),
  account('pi', null, 'rota', [['rota/opus-5', 'opus-5']]),
];

describe('modelMentionGroups', () => {
  it('junta pelo modelo, com a automática só onde há mais de uma conta', () => {
    const [opus, pi] = modelMentionGroups(agents, 'opus');
    expect(opus.name).toBe('Opus 5.6');
    expect(opus.rows.map((r) => [r.provider, r.auto ? 'auto' : r.accountLabel, r.usedPct])).toEqual([
      ['claude', 'auto', null], ['claude', 'Casa', 11], ['claude', 'Trabalho', 35], ['antigravity', '', null],
    ]);
    expect(pi.rows[0]).toMatchObject({ provider: 'pi', model: 'rota/opus-5', account: null, accountLabel: 'rota' });
  });

  it('o modelo que só uma das contas do agente tem mostra a conta e a leva no bloco', () => {
    const [{ rows }] = modelMentionGroups(agents, 'haiku');
    expect(rows).toHaveLength(1);
    expect(rows[0]).toMatchObject({ account: '/h/.claude', accountLabel: 'Casa', auto: false });
    expect(modelRefFrom(rows[0], [])).toMatchObject({ account: '/h/.claude', accountLabel: 'Casa', token: 'Haiku 5.5' });
  });

  it('a conta que ainda não foi lida conta: a outra continua com o nome dela', () => {
    const shown = (unread: { provider: string; label: string }[]) => modelMentionGroups(agents.slice(0, 1), 'haiku', unread)[0].rows[0].accountLabel;
    expect(shown([{ provider: 'claude', label: 'Trabalho' }])).toBe('Casa');
    // A que falhou mas tem a lista de antes é a mesma conta, e a de outro agente não conta.
    expect(shown([{ provider: 'claude', label: 'Casa' }, { provider: 'codex', label: 'Trabalho' }])).toBe('');
  });

  it('traz todos os modelos de uma busca com muitos resultados', () => {
    const names = Array.from({ length: 12 }, (_, n) => `Modelo ${n} Livre`);
    const venice = account('opencode', null, 'Venice AI', names.map((name) => [name, name]));
    expect(modelMentionGroups([venice], 'livre').map((g) => g.name)).toEqual(names);
  });

  it('acha o modelo do OpenCode pelo nome do provedor', () => {
    const offer = { provider: 'opencode', provider_name: 'OpenCode Zen', same: 'kimi' };
    const zen: AgentAccount = { provider: 'opencode', account: null, label: 'OpenCode Zen', models: [{ id: 'opencode/kimi', name: 'Kimi', offer }] };
    expect(modelMentionGroups([zen], 'kimi zen').map((g) => g.rows[0].accountLabel)).toEqual(['OpenCode Zen']);
  });

  it('não abre com menos de duas letras e casa por pedaços', () => {
    expect(modelMentionGroups(agents, 'o')).toEqual([]);
    expect(modelMentionGroups(agents, 'opus 5.6').map((g) => g.name)).toEqual(['Opus 5.6']);
    expect(modelMentionGroups(agents, 'nada')).toEqual([]);
  });
});

describe('modelRefFrom', () => {
  it('a segunda escolha do mesmo nome leva a conta no texto', () => {
    const [opus] = modelMentionGroups(agents, 'opus');
    const first = modelRefFrom(opus.rows[1], []);
    const second = modelRefFrom(opus.rows[2], [first]);
    expect([first.token, first.account]).toEqual(['Opus 5.6', '/h/.claude']);
    expect(second.token).toBe('Opus 5.6 (Trabalho)');
    expect(modelRefFrom(opus.rows[1], [first]).token).toBe('Opus 5.6');
    expect(modelRefFrom(opus.rows[0], []).account).toBe('');
  });

  it('nomes iguais em agentes e contas iguais nunca repetem no texto, e a mesma escolha reusa o dela', () => {
    const same = (provider: string, id: string, label = 'openrouter') => account(provider, null, label, [[id, 'opus-5']]);
    const [{ rows }] = modelMentionGroups([same('claude', 'opus-5', ''), same('pi', 'or/opus-5'), same('omp', 'or/opus-5'), same('omp', 'or/opus-5:free')], 'opus-5');
    const held: ModelRef[] = [];
    for (const row of rows) held.push(modelRefFrom(row, held));
    expect(held.map((ref) => ref.token)).toEqual(['opus-5', 'opus-5 (openrouter)', 'opus-5 (OMP, openrouter)', 'opus-5 (OMP, openrouter) 2']);
    expect(rows.map((row) => modelRefFrom(row, held).token)).toEqual(held.map((ref) => ref.token));
  });
});
