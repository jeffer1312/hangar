import { describe, expect, it } from 'vitest';
import { openCodeModelEntries, openCodeModelRow, type OpenCodeModelEntry, type OpenCodeModelRow } from './openCodeModels';

const rows: OpenCodeModelRow[] = [
  { id: '', label: 'Padrão' },
  { id: 'opencode-go/qwen4-max', label: 'Qwen4 Max', provider: 'OpenCode Go' },
  { id: 'kimi/k3', label: 'Kimi K3', provider: 'Kimi' },
  { id: 'opencode-go/step-5', label: 'Step 5', provider: 'OpenCode Go' },
];
const text = (entries: OpenCodeModelEntry[]) =>
  entries.map((entry) => entry.kind === 'title' ? `# ${entry.title}` : `${entry.favorite ? '*' : ''}${entry.row.label}`);

describe('lista de modelos do OpenCode', () => {
  it('junta cada provedor num grupo e repete os favoritos no topo', () => {
    const entries = openCodeModelEntries(rows, new Set(['kimi/k3', 'saiu/da-lista']), '', 'Favoritos');
    expect(text(entries)).toEqual(['Padrão', '# Favoritos', '*Kimi K3', '# OpenCode Go', 'Qwen4 Max', 'Step 5', '# Kimi', '*Kimi K3']);
    expect(new Set(entries.map((entry) => entry.key)).size).toBe(entries.length);
  });

  it('a busca acha pelo provedor e pelo modelo, só com os grupos dos provedores', () => {
    const search = (query: string) => text(openCodeModelEntries(rows, new Set(['kimi/k3']), query, 'Favoritos'));
    expect(search('kimi')).toEqual(['# Kimi', '*Kimi K3']);
    expect(search('GO step')).toEqual(['# OpenCode Go', 'Step 5']);
    expect(search('padrao')).toEqual(['Padrão']);
    expect(search('nada disso')).toEqual([]);
  });

  it('sem o nome do provedor vale o id dele', () => {
    expect(openCodeModelRow({ id: 'venice/deepseek', name: 'DeepSeek', provider_name: 'Venice AI' }, true))
      .toMatchObject({ label: 'DeepSeek', provider: 'Venice AI', selected: true });
    expect(openCodeModelRow({ id: 'venice/org/deepseek' }, false)).toMatchObject({ label: 'venice/org/deepseek', provider: 'venice' });
  });
});
