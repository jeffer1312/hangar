// Roda com `npm test` (node --test, sem bundler): só a lógica pura do bloco Velocidade.
import { test } from "node:test";
import assert from "node:assert/strict";
import { OLD, speedFamilies, type SpeedRow } from "../src/lib/speed.ts";

const row = (event: string, bucket: string, count: number, os = "linux", dims: Record<string, string> = {}): SpeedRow =>
  ({ event, dims, bucket, os, count, machines: 1 });
const family = (rows: SpeedRow[], event: string, system: "all" | "linux" | "windows" = "all") => speedFamilies(rows, system).find(f => f.event === event)!;
const card = (rows: SpeedRow[], event: string) => family(rows, event).cards[0];
const person = (provider: string, surface: string, extra: Record<string, string> = {}) => ({ provider, surface, opened_by: "person", ...extra });

test("normalmente é a faixa da mediana e 9 em 10 a do p90", () => {
  const rows = [row("chat_open", "lt300ms", 5, "linux", { client: "native" }), row("chat_open", "lt1s", 4, "linux", { client: "native" }),
    row("chat_open", "lt3s", 1, "linux", { client: "ios" })];
  const c = card(rows, "chat_open");
  assert.equal(c.total, 10);
  assert.equal(c.usually, "menos de 300 ms");
  assert.equal(c.nine, "menos de 1 s");
  assert.deepEqual(c.buckets, [0, 5, 4, 0, 1, 0, 0, 0, 0, 0]);
  assert.equal(c.verdict, "ok");
  assert.deepEqual(c.blocks[0].lines.map(r => [r.key, r.usually]), [["native", "menos de 300 ms"], ["ios", "menos de 3 s"]]);
});

test("estado da máquina: corte próprio e o tempo só com ela folgada", () => {
  const rows = [row("chat_open", "lt300ms", 8, "linux", { client: "native", load: "lt0_5", mem_free: "ge40" }),
    row("chat_open", "lt5s", 3, "linux", { client: "native", load: "ge2", mem_free: "lt40" }),
    row("chat_open", "lt10s", 2, "windows", { client: "native", cpu: "lt50", mem_free: "lt5" }),
    row("chat_open", "lt5s", 5, "windows", { client: "native", mem_free: "ge40" }),
    row("chat_open", "lt1s", 4, "linux", { client: "ios" }), row("chat_open", "lt1s", 1, "linux", { client: "native" })];
  const c = card(rows, "chat_open");
  assert.deepEqual(c.blocks.find(b => b.by === "machine")!.lines.map(l => [l.key, l.total]),
    [["calm", 8], ["busy", 3], ["low_mem", 2], ["no_cpu", 5], ["not_sent", 4], [OLD, 1]],
    "memória quase cheia vence a carga baixa; sem processador não é folgada; o celular não manda; o resto é versão antiga");
  assert.equal(c.calm!.total, 8);
  assert.equal(c.calm!.usually, "menos de 300 ms");
  assert.equal(card([row("chat_open", "lt1s", 6, "linux", { client: "ios" })], "chat_open").calm, null, "nenhuma medida disse o estado");
});

test("faixa antiga e nova juntas pelo limite de cima", () => {
  // Lote antigo: 1–3 s inteiro em lt3s. Lote novo: 1–2 s em lt2s e 2–3 s em lt3s; 3–5 s em lt5s.
  const rows = [row("first_reply", "lt3s", 4, "linux", { provider: "claude", surface: "terminal" }),
    row("first_reply", "lt2s", 3, "linux", { provider: "claude", surface: "terminal", model: "opus" }),
    row("first_reply", "lt5s", 2, "linux", { provider: "claude", surface: "terminal", model: "opus" }),
    row("first_reply", "ge30s", 1, "linux", { provider: "claude", surface: "terminal", model: "opus" })];
  const c = card(rows, "first_reply");
  assert.deepEqual(c.buckets, [0, 0, 0, 3, 4, 2, 0, 0, 0, 1]);
  assert.equal(c.usually, "menos de 3 s", "o acumulado até 3 s cruza a metade com as duas épocas");
  assert.equal(c.nine, "menos de 5 s");
  const only = card([row("first_reply", "lt2s", 6, "linux", { provider: "claude", surface: "terminal" })], "first_reply");
  assert.equal(only.usually, "menos de 2 s", "faixa nova vira frase própria");
});

test("abrir conversa: um cartão por agente + terminal, só o que a pessoa abriu", () => {
  const rows = [row("session_ready", "lt10s", 8, "windows", person("claude", "terminal", { prewarm: "false" })),
    row("session_ready", "lt100ms", 6, "linux", person("claude", "headless", { prewarm: "true" })),
    row("session_ready", "lt5s", 7, "linux", person("claude", "headless", { prewarm: "false" })),
    row("session_ready", "lt1s", 50, "linux", { opened_by: "agent", provider: "claude", surface: "terminal" })];
  const f = family(rows, "session_ready");
  assert.deepEqual(f.cards.map(c => [c.provider, c.surface, c.total]), [["claude", "headless", 13], ["claude", "terminal", 8]]);
  const headless = f.cards[0];
  assert.deepEqual(headless.blocks[0].lines.map(l => [l.key, l.usually]), [["false", "menos de 5 s"], ["true", "menos de 100 ms"]]);
  assert.equal(f.cards[1].verdict, "warn");
});

test("dado antigo sem as dimensões novas fica à parte, nunca como pré-aquecida ou não", () => {
  const rows = [row("session_ready", "lt3s", 9, "linux", { provider: "codex", surface: "terminal", opened_by: "person" }),
    row("session_ready", "lt10s", 6, "linux", person("codex", "terminal", { prewarm: "false" })),
    row("first_reply", "lt3s", 7, "linux", { provider: "codex" })];
  const lines = card(rows, "session_ready").blocks.find(b => b.by === "prewarm")!.lines;
  assert.deepEqual(lines.map(l => [l.key, l.total]), [["false", 6], [OLD, 9]], "a linha antiga vem por último");
  const reply = card(rows, "first_reply");
  assert.deepEqual([reply.provider, reply.surface], ["codex", OLD], "sem terminal informado é dado antigo");
  assert.equal(reply.ack, null);
});

test("menos de 5 medidas: poucos dados, na linha e no cartão", () => {
  const rows = [row("first_reply", "lt3s", 20, "linux", { provider: "codex", surface: "terminal", model: "gpt-6.1-sol" }),
    row("first_reply", "lt30s", 3, "linux", { provider: "codex", surface: "terminal", model: "other" }),
    row("first_reply", "lt10s", 1, "windows", { provider: "antigravity", surface: "terminal", model: "other" })];
  const f = family(rows, "first_reply");
  const codex = f.cards.find(c => c.provider === "codex")!;
  assert.equal(codex.few, false);
  assert.deepEqual(codex.blocks[0].lines.map(l => [l.key, l.few]), [["gpt-6.1-sol", false], ["other", true]]);
  const antigravity = f.cards.find(c => c.provider === "antigravity")!;
  assert.equal(antigravity.few, true);
  assert.equal(antigravity.verdict, "few");
});

test("etapas da abertura e entrega do Hangar no cartão do mesmo agente + terminal", () => {
  const dims = person("claude", "terminal", { prewarm: "false" });
  const rows = [row("session_ready", "lt3s", 10, "linux", dims),
    row("session_open_step", "lt2s", 10, "linux", { provider: "claude", surface: "terminal", opened_by: "person", step: "ready_wait" }),
    row("session_open_step", "lt100ms", 10, "linux", { provider: "claude", surface: "terminal", opened_by: "person", step: "account" }),
    row("session_open_step", "lt20s", 10, "linux", { provider: "claude", surface: "terminal", opened_by: "agent", step: "worktree" }),
    row("session_open_step", "lt10s", 10, "linux", { provider: "codex", surface: "terminal", opened_by: "person", step: "agent_up" }),
    row("first_reply", "lt5s", 10, "linux", { provider: "claude", surface: "terminal", model: "opus" }),
    row("send_ack", "lt300ms", 8, "linux", { provider: "claude", surface: "terminal" }),
    row("send_ack", "lt3s", 8, "linux", { provider: "claude", surface: "headless" })];
  const steps = card(rows, "session_ready").blocks.find(b => b.by === "step")!.lines;
  assert.deepEqual(steps.map(s => s.key), ["account", "ready_wait"], "na ordem da abertura, só do mesmo agente + terminal e da pessoa");
  const reply = card(rows, "first_reply");
  assert.equal(reply.ack?.usually, "menos de 300 ms");
  assert.equal(reply.ack?.total, 8);
});

test("subida do servidor com as etapas, app e ditado por dimensão", () => {
  const rows = [row("server_startup", "lt5s", 6), row("server_startup_step", "lt1s", 6, "linux", { step: "listen" }),
    row("server_startup_step", "lt5s", 6, "linux", { step: "restore", restored: "2-3" }),
    row("app_ready", "lt1s", 6, "linux", { client: "ios", route: "tailscale", servers: "2-3" }), row("app_ready", "lt3s", 6, "linux", { client: "ios" }),
    row("dictation", "lt3s", 6, "linux", { route: "sessao", status: "ok", provider: "groq", audio: "lt15s" }),
    row("dictation", "lt5s", 2, "linux", { route: "ditado", status: "ok", provider: "openai", audio: "lt30s" })];
  const start = card(rows, "server_startup");
  assert.deepEqual(start.blocks.map(b => b.by), ["step"], "um sistema só repete o cartão; as etapas ficam");
  assert.deepEqual(start.blocks[0].lines.map(l => l.key), ["listen", "restore"]);
  const app = card(rows, "app_ready");
  assert.deepEqual(app.blocks.find(b => b.by === "route")!.lines.map(l => l.key), ["tailscale", OLD]);
  assert.deepEqual(card(rows, "dictation").blocks.map(b => [b.by, b.lines[0].key]), [["provider", "groq"], ["audio", "lt15s"], ["route", "sessao"]]);
  const audio = card([row("dictation", "lt3s", 9, "linux", { provider: "groq", audio: "lt1m" }), row("dictation", "lt1s", 2, "linux", { provider: "groq", audio: "lt5s" }),
    row("dictation", "lt1s", 7, "linux", { provider: "groq" })], "dictation").blocks.find(b => b.by === "audio")!;
  assert.deepEqual(audio.lines.map(l => l.key), ["lt5s", "lt1m", OLD], "duração do áudio na ordem natural, antiga por último");
});

test("o filtro de sistema deixa só os pacotes dele; sem medida, família vazia", () => {
  const rows = [row("first_reply", "lt3s", 4, "linux", { provider: "codex", surface: "terminal" }),
    row("first_reply", "ge30s", 6, "windows", { provider: "codex", surface: "terminal" })];
  const windows = card(rows, "first_reply");
  assert.equal(windows.total, 10);
  const only = family(rows, "first_reply", "windows").cards[0];
  assert.equal(only.total, 6);
  assert.equal(only.usually, "30 s ou mais");
  assert.equal(only.verdict, "bad");
  assert.equal(family(rows, "server_startup").cards.length, 0);
  assert.ok(speedFamilies([], "all").some(f => f.event === "list_return" && f.cards.length === 0), "medida sem dado aparece vazia");
});

test("ditado: só o que deu certo entra na mediana; cancelado e erro viram contagem à parte", () => {
  const rows = [row("dictation", "lt1s", 6, "linux", { status: "ok", provider: "groq" }),
    row("dictation", "ge30s", 20, "linux", { status: "cancelled", provider: "groq" }),
    row("dictation", "ge30s", 3, "linux", { status: "error", provider: "groq" }),
    row("dictation", "lt3s", 4, "linux", { provider: "groq" })];
  const c = card(rows, "dictation");
  assert.equal(c.total, 10, "lote antigo sem status continua contando");
  assert.equal(c.usually, "menos de 1 s");
  assert.equal(c.nine, "menos de 3 s");
  assert.deepEqual(c.skipped, [{ key: "cancelled", count: 20 }, { key: "error", count: 3 }]);
  assert.deepEqual(card([row("first_reply", "lt3s", 9, "linux", { provider: "codex", surface: "terminal" })], "first_reply").skipped, []);
  const onlySkipped = card([row("dictation", "ge30s", 4, "linux", { status: "cancelled", provider: "groq" }),
    row("dictation", "ge30s", 2, "linux", { status: "error", provider: "groq" })], "dictation");
  assert.equal(onlySkipped.total, 0);
  assert.deepEqual(onlySkipped.skipped, [{ key: "cancelled", count: 4 }, { key: "error", count: 2 }]);
});

test("dimensões novas: worktree e modelo na abertura, esforço na resposta, cache e tamanho na conversa, servidores no app", () => {
  const p = (extra: Record<string, string>) => person("claude", "headless", { prewarm: "false", ...extra });
  const ready = card([row("session_ready", "lt3s", 6, "linux", p({ worktree: "true", model: "opus" })),
    row("session_ready", "lt1s", 6, "linux", p({ worktree: "false", model: "sonnet" }))], "session_ready");
  assert.deepEqual(ready.blocks.map(b => [b.by, b.lines.map(l => l.key)]), [["worktree", ["false", "true"]], ["model", ["opus", "sonnet"]]],
    "pré-aquecida com uma linha só sai; worktree na ordem sem → com");
  const reply = card([row("first_reply", "lt3s", 6, "linux", { provider: "codex", surface: "terminal", model: "gpt-6.1-sol", effort: "high" }),
    row("first_reply", "lt3s", 6, "linux", { provider: "codex", surface: "terminal", model: "gpt-6.1-sol", effort: "low" })], "first_reply");
  assert.deepEqual(reply.blocks.map(b => [b.by, b.lines.map(l => l.key)]), [["effort", ["low", "high"]]], "esforço do mais leve ao maior");
  const chat = card([row("chat_open", "lt1s", 6, "linux", { client: "ios", cache: "cold", history: "ge500" }),
    row("chat_open", "lt300ms", 6, "linux", { client: "ios", cache: "warm", history: "lt50" })], "chat_open");
  assert.deepEqual(chat.blocks.map(b => [b.by, b.lines.map(l => l.key)]), [["cache", ["warm", "cold"]], ["history", ["lt50", "ge500"]]]);
  const app = card([row("app_ready", "lt1s", 6, "linux", { client: "native", servers: "ge10" }),
    row("app_ready", "lt1s", 6, "linux", { client: "native", servers: "1" })], "app_ready");
  assert.deepEqual(app.blocks.find(b => b.by === "servers")!.lines.map(l => l.key), ["1", "ge10"]);
});
