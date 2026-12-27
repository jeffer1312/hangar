import { expect, it } from 'vitest';
import { familiaTool, type FamiliaTool } from './format';
import fixtures from './workSummary.fixtures.json';

const NAMES: Record<FamiliaTool, string> = { leu: 'read', buscou: 'searched', editou: 'edited', criou: 'created', rodou: 'ran', outra: 'other' };

it('a família de cada ferramenta é a mesma que o servidor conta no resumo', () => {
  for (const { name, family } of fixtures.cases) expect(NAMES[familiaTool(name)], name).toBe(family);
});
