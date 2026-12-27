// Roda com `npm test`: qual página cada endereço abre, inclusive os antigos.
import { test } from "node:test";
import assert from "node:assert/strict";
import { SECTIONS, TABS, firstPage, pageOfHash } from "../src/lib/sections.ts";

test("endereço de uma seção abre a página dela", () => {
  assert.equal(pageOfHash("#s-log"), "log");
  assert.equal(pageOfHash("#s-connect"), "connect");
});

test("a âncora dos detalhes de falha abre Falhas", () => {
  assert.equal(pageOfHash("#failure-details"), "problems");
});

test("nome de aba, como no ?tab= antigo, abre a primeira página dela", () => {
  assert.equal(pageOfHash("usage"), "agents");
  assert.equal(pageOfHash("speed"), "speed");
});

test("endereço vazio ou desconhecido não abre página nenhuma", () => {
  assert.equal(pageOfHash(""), null);
  assert.equal(pageOfHash("#s-nao-existe"), null);
});

test("nenhuma aba do menu fica sem página", () => {
  for (const tab of TABS) assert.equal(SECTIONS.find(s => s.id === firstPage(tab.id))?.tab, tab.id);
});
