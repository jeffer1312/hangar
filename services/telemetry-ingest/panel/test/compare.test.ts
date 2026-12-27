// Roda com `npm test`: as contas que o Início e Recursos transformam em frase.
import { test } from "node:test";
import assert from "node:assert/strict";
import { failNote, failRate, periodChange } from "../src/lib/compare.ts";

const day = (i: number) => new Date(Date.UTC(2026, 11, 1 + i)).toISOString().slice(0, 10);
const rows = (values: number[]) => values.map((value, i) => ({ day: day(i), value }));

test("hoje, ainda pela metade, fica fora da comparação", () => {
  assert.equal(periodChange(rows([10, 10, 10, 10, 1]), 2, day(0), day(4)), 0);
});

test("mede a variação entre dois trechos do mesmo tamanho", () => {
  assert.equal(periodChange(rows([10, 10, 15, 15, 0]), 2, day(0), day(4)), 0.5);
});

test("trecho anterior sem dado desde o começo não vira alta", () => {
  assert.equal(periodChange(rows([0, 1, 50, 50, 0]), 2, day(1), day(4)), null);
  assert.equal(periodChange(rows([5, 5, 0]), 2, day(0), day(2)), null, "sem dias suficientes");
  assert.equal(periodChange(rows([0, 0, 5, 5, 0]), 2, day(0), day(4)), null, "anterior zerado");
});

test("uma falha em um uso não vira 100%", () => {
  assert.equal(failRate({ value: 1, failed: 1 }), null);
  assert.equal(failNote({ value: 1, failed: 1 }), "1 falhou");
  assert.equal(failNote({ value: 3, failed: 2 }), "2 falharam");
});

test("poucas falhas em muitos usos não viram 0%", () => {
  assert.equal(failNote({ value: 1000, failed: 2 }), "menos de 1% falhou");
  assert.equal(failNote({ value: 100, failed: 12 }), "12% falhou");
  assert.equal(failNote({ value: 100, failed: 0 }), null);
});
