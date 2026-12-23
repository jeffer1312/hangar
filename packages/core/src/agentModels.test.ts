import { describe, expect, it } from 'vitest';
import { modelMentionGroups, modelRefFrom, type AgentAccount } from './agentModels';

const account = (provider: string, id: string | null, label: string, models: [string, string][], used: number | null = null): AgentAccount =>
  ({ provider, account: id, label, default: false, used_pct: used, models: models.map(([m, name]) => ({ id: m, name })) });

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
});
