import { expect, it } from 'vitest';
import { isAgentSpeech, recordsPreview } from './agentSpeech';
import { isHiddenCoordinationEvent } from './coordination';
import type { ChatEvent } from './types';

const said = (text: string, progress_update?: boolean): ChatEvent => ({ kind: 'thinking', id: 't', text, progress_update });

it('só o andamento conta como fala; raciocínio não', () => {
  expect([said('Publicado.', true), said('hm'), said('  ', true)].map(isAgentSpeech)).toEqual([true, false, false]);
});

it('andamento gravado tira a própria prévia e deixa a de outra resposta', () => {
  const update = said('**Publicado.** Agora vou rodar os testes.', true);
  expect(recordsPreview(update, 'Publicado. Agora vou')).toBe(true);
  expect(recordsPreview(update, 'O resultado final é este aqui')).toBe(false);
  expect(recordsPreview(update, 'Publi')).toBe(false);
  expect(recordsPreview(said('😀'.repeat(9), true), '😀'.repeat(8))).toBe(false);
  expect(recordsPreview(said('- Publicado.', true), 'Publicado.')).toBe(true);
  expect(recordsPreview(update, '')).toBe(false);
  expect(recordsPreview(said('Publicado.'), 'Publicado.')).toBe(false);
});

it('recado interno da coordenação segue oculto quando vem como andamento', () => {
  expect(isHiddenCoordinationEvent(said('[coord-interno] aguardando a filha', true))).toBe(true);
  expect(isHiddenCoordinationEvent(said('Publicado.', true))).toBe(false);
});
