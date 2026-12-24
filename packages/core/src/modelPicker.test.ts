import { describe, expect, it } from 'vitest';
import type { AgentAccount } from './agentModels';
import { OPENCODE_CREDENTIAL } from './api';
import { agentPickerRows, handoffAccount, modelFavoriteKey, PICKER_FAVORITES, pickerEntries, type PickerEntry, type PickerRow } from './modelPicker';

const rows: PickerRow[] = [
  { agent: 'opencode', id: '', label: 'Padrão' },
  { agent: 'opencode', id: 'go/k3', label: 'Kimi K3', group: 'OpenCode Go' },
  { agent: 'opencode', id: 'kimi/k3', label: 'Kimi K3', group: 'Kimi' },
  { agent: 'opencode', id: 'go/step', label: 'Step 5', group: 'OpenCode Go' },
  { agent: 'claude', id: 'opus', label: 'Opus 5.6' },
];
const text = (entries: PickerEntry[]) => entries.map((entry) => entry.kind === 'title' ? `# ${entry.title}`
  : [entry.row.label, entry.place].filter(Boolean).join(' @ '));

describe('lista do seletor de modelos', () => {
  it('a aba do agente separa os provedores em cartões, com o Padrão antes', () => {
    const entries = pickerEntries(rows, new Set(), 'opencode', '');
    expect(text(entries)).toEqual(['Padrão', '# OpenCode Go', 'Kimi K3', 'Step 5', '# Kimi', 'Kimi K3']);
    expect(entries.map((entry) => entry.kind === 'model' ? [entry.first, entry.last] : null))
      .toEqual([[true, true], null, [true, false], [false, true], null, [true, true]]);
  });

  it('os favoritos juntam os agentes na ordem em que foram marcados', () => {
    const favorites = new Set([modelFavoriteKey('claude', 'opus'), modelFavoriteKey('opencode', 'kimi/k3'), 'saiu/da-lista']);
    expect(text(pickerEntries(rows, favorites, PICKER_FAVORITES, ''))).toEqual(['Opus 5.6 @ Claude', 'Kimi K3 @ OpenCode · Kimi']);
  });

  it('a busca olha todos os agentes, por modelo, provedor ou agente', () => {
    const search = (query: string) => text(pickerEntries(rows, new Set(), 'opencode', query));
    expect(search('claude')).toEqual(['Opus 5.6 @ Claude']);
    expect(search('GO kimi')).toEqual(['Kimi K3 @ OpenCode · OpenCode Go']);
    expect(search('nada disso')).toEqual([]);
  });
});

it('id repetido no catálogo vira uma linha só', () => {
  const twice: PickerRow[] = [{ agent: 'claude', id: 'opus', label: 'Opus novo' }, { agent: 'claude', id: 'opus', label: 'Opus antigo' }];
  expect(pickerEntries(twice, new Set(), 'claude', '').map((entry) => entry.kind === 'model' && entry.row.label)).toEqual(['Opus novo']);
});

describe('modelos dos outros agentes', () => {
  const account = (patch: Partial<AgentAccount>): AgentAccount => ({ provider: 'codex', account: 'a', label: 'A', credential: 'codex:a', models: [{ id: 'sol', name: 'Sol' }], ...patch });

  it('o modelo que duas contas têm aparece uma vez, e o provedor só vira grupo em quem tem vários', () => {
    const accounts = [account({}), account({ credential: 'codex:b' }), account({ provider: 'pi', label: 'openai', credential: null, models: [{ id: 'openai/x', name: 'X' }] })];
    expect(agentPickerRows(accounts, ['codex', 'pi'])).toEqual([
      { agent: 'codex', id: 'sol', label: 'Sol', group: undefined }, { agent: 'pi', id: 'openai/x', label: 'X', group: 'openai' },
    ]);
    expect(agentPickerRows(accounts, ['claude'])).toEqual([]);
  });

  it('a conversa vai para a conta de menos uso que tem o modelo', () => {
    const accounts = [account({ credential: 'codex:cheia', used_pct: 90 }), account({ credential: 'codex:folga', used_pct: 10 }),
      account({ credential: 'codex:sem-modelo', used_pct: 0, models: [] }), account({ credential: null, used_pct: 0 })];
    expect(handoffAccount(accounts, 'codex', 'sol')?.credential).toBe('codex:folga');
    expect(handoffAccount([account({ credential: 'codex:sem-leitura', used_pct: null }), ...accounts], 'codex', 'sol')?.credential).toBe('codex:folga');
    expect(handoffAccount([account({ used_pct: 100 })], 'codex', 'sol')).toBeNull();
    expect(handoffAccount([account({ label: 'A' })], 'codex', 'sol', [{ provider: 'codex', label: 'A' }])).toBeNull();
    const agy = [account({ provider: 'antigravity', account: 'extra', credential: 'agy:extra', used_pct: 5 }), account({ provider: 'antigravity', account: 'default', credential: 'agy:default', used_pct: 40 })];
    expect(handoffAccount(agy, 'antigravity', 'sol')?.credential).toBe('agy:default');
    const openCode = account({ provider: 'opencode', account: null, label: 'openai', credential: null });
    expect(handoffAccount([openCode], 'opencode', 'sol')?.credential).toBe(OPENCODE_CREDENTIAL);
    expect(handoffAccount(accounts, 'claude', 'sol')).toBeNull();
  });
});
