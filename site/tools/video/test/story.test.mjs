import test from 'node:test';
import assert from 'node:assert/strict';
import { prepare } from '../scripts/story.mjs';

const catalog = {
  demo: { file: 'demo.mp4', safe: [0, 80, 1280, 600], duration: 10 },
};
const scene = {
  clip: 'demo', start: 1, duration: 3, title: ['Meu', 'projeto'],
  captions: ['Primeira tarefa.'], horizontal: [0, 80, 1280, 600], vertical: [300, 80, 500, 600],
};
const probe = () => ({ width: 1280, height: 720, duration: 10 });
const run = (change = {}, inspect = probe) => prepare([{ ...scene, ...change }], catalog, inspect);

test('protege o recorte e os limites do vídeo antes da montagem', () => {
  assert.throws(() => run({ vertical: [300, 79, 500, 600] }), /vertical/);
  assert.throws(() => run({ horizontal: [0, 80, 1281, 600] }), /horizontal/);
  assert.throws(() => run({ duration: 0 }), /duração/);
  assert.throws(() => run({ start: 8 }), /intervalo/);
  assert.throws(() => run({ clip: 'inexistente' }), /inexistente/);
  assert.throws(() => run({}, () => ({ ...probe(), height: 640 })), /segura/);
  assert.throws(() => run({}, () => ({ ...probe(), duration: 2 })), /duração/);
  assert.equal(run()[0].frames, 90);
});
