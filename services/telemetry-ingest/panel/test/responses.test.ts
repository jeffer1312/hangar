// Roda com `npm test`: modelo, desfecho e tokens de cada resposta, a partir das dimensões fechadas.
import { test } from "node:test";
import assert from "node:assert/strict";
import { modelFamily, outcomes, tokens, turnModels } from "../src/lib/responses.ts";

const row = (event: string, dims: Record<string, string>, count: number) => ({ event, dims, count, machines: 1 });

test("modelo de cada resposta soma por agente e versão, e o esforço não medido fica à parte", () => {
  const models = turnModels([
    row("turn_finished", { provider: "claude", model: "opus-5-5", effort: "high", outcome: "completed" }, 6),
    row("turn_finished", { provider: "claude", model: "opus-5-5", effort: "unavailable", outcome: "failed" }, 2),
    row("turn_finished", { provider: "codex", model: "gpt-6.2-sol", effort: "medium" }, 3),
    row("turn_finished", { provider: "kimi", model: "unavailable" }, 9),
    row("turn_finished", { provider: "claude" }, 4),
  ]);
  assert.deepEqual(models.map(m => [m.provider, m.model, m.total]), [["claude", "opus-5-5", 8], ["codex", "gpt-6.2-sol", 3]]);
  assert.deepEqual([...models[0].efforts], [["high", 6], ["unavailable", 2]]);
});

test("desfecho conta só o que foi medido, por agente", () => {
  const rows = outcomes([
    row("turn_finished", { provider: "claude", outcome: "completed" }, 8),
    row("turn_finished", { provider: "claude", outcome: "interrupted" }, 1),
    row("turn_finished", { provider: "claude", outcome: "failed" }, 1),
    row("turn_finished", { provider: "claude", outcome: "unavailable" }, 50),
    row("turn_finished", { provider: "codex", outcome: "completed" }, 2),
  ]);
  assert.deepEqual(rows.map(r => [r.provider, r.total, r.counts.completed]), [["claude", 10, 8], ["codex", 2, 2]]);
});

test("tokens: a faixa de metade das respostas por tipo, sem contar o tipo que o agente não grava", () => {
  const [opus] = tokens([
    row("turn_tokens", { provider: "claude", model: "opus-5-5", kind: "input", band: "lt10k" }, 3),
    row("turn_tokens", { provider: "claude", model: "opus-5-5", kind: "input", band: "lt100k" }, 1),
    row("turn_tokens", { provider: "claude", model: "opus-5-5", kind: "output", band: "lt1k" }, 4),
    row("turn_tokens", { provider: "claude", model: "opus-5-5", kind: "reasoning", band: "unavailable" }, 4),
  ]);
  assert.equal(opus.responses, 4);
  assert.deepEqual(opus.typical, { input: "lt10k", output: "lt1k" });
});

test("abertura da sessão junta a versão nova com o nome antigo da família", () => {
  assert.equal(modelFamily("opus-5-5"), "opus");
  assert.equal(modelFamily("sonnet-4"), "sonnet");
  assert.equal(modelFamily("gpt-6.2-sol"), "gpt-6.2-sol");
  assert.equal(modelFamily("opusplan"), "opusplan");
});
