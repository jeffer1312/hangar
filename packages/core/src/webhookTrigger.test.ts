import { expect, it } from 'vitest';
import { ciFailedTrigger, filterFrom, filterText, githubEvents, isCiFailed, otherTrigger, promptWithFieldNames, validateWebhook } from './webhookTrigger';

it('reconhece o modelo pronto e deixa de reconhecer quando uma condição muda', () => {
  const preset = ciFailedTrigger();
  expect(isCiFailed(preset)).toBe(true);
  expect(validateWebhook(preset)).toBeNull();
  expect(isCiFailed({ ...preset, filters: preset.filters.slice(1) })).toBe(false);
  expect(isCiFailed({ ...preset, filters: preset.filters.map((f) => (f.op === 'in' ? { ...f, value: ['failure'] } : f)) })).toBe(false);
  expect(isCiFailed(otherTrigger())).toBe(false);
});

it('escreve e lê a lista de valores separada por vírgula', () => {
  const filter = filterFrom('body.status', 'in', ' failure, timed_out ,');
  expect(filter).toEqual({ path: 'body.status', op: 'in', value: ['failure', 'timed_out'] });
  expect(filterText(filter)).toBe('failure, timed_out');
  expect(filterFrom('body.branch', 'eq', 'main ')).toEqual({ path: 'body.branch', op: 'eq', value: 'main' });
  expect(filterFrom('body.status', 'exists', 'sobra')).toEqual({ path: 'body.status', op: 'exists' });
});

it('recusa condição sem campo ou sem valor, assinatura sem cabeçalho e junção sem campo', () => {
  const other = otherTrigger();
  expect(validateWebhook({ ...other, filters: [filterFrom('status', 'eq', 'x')] })).toBe('conditions');
  expect(validateWebhook({ ...other, filters: [filterFrom('body.status', 'eq', '')] })).toBe('conditions');
  expect(validateWebhook({ ...other, filters: [filterFrom('body.status', 'in', ' , ')] })).toBe('conditions');
  expect(validateWebhook({ ...other, filters: [filterFrom('body.status', 'exists', '')] })).toBeNull();
  expect(validateWebhook({ ...other, signature: { header: '', prefix: '', encoding: 'hex' } })).toBe('signature');
  expect(validateWebhook({ ...other, coalesce: { key: '', minutes: 2 } })).toBe('coalesce');
  expect(validateWebhook({ ...other, coalesce: { key: 'body.id', minutes: 61 } })).toBe('coalesce');
});

it('mostra o nome do campo no lugar da marca e os eventos que o GitHub precisa mandar', () => {
  expect(promptWithFieldNames('Veja {{ body.a }} e {{body.b}}', (path) => (path === 'body.a' ? 'A' : path))).toBe('Veja A e body.b');
  expect(githubEvents(ciFailedTrigger())).toEqual(['workflow_run']);
  expect(githubEvents({ ...ciFailedTrigger(), filters: [] })).toBeNull();
});
