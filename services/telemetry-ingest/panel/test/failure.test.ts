// Roda com `npm test`: as frases das falhas (o que aconteceu, estado da máquina, passos) a partir dos valores fechados.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { afterText, happened, headline, lowerFirst, originOf, skewText, splitActive, stateRows, stepText } from "../src/lib/failure.ts";
import { CAUSES, CLIENT_CODE_LABEL, FEATURE_ICON, SCREEN_LABEL, TOOLS, VALUES } from "../src/lib/labels.ts";
import type { FailureRecord } from "../src/lib/types.ts";

const rec = (over: Partial<FailureRecord>): FailureRecord => ({ level: "warn", event: "health.state", codigo: null, etapa: null, erro_tipo: null,
  action: null, count: 1, machines: 1, versions: [], os: [], first: "", last: "", sample_at: null, fields: {}, trail: [], daily: [], ...over });

test("falha de saúde: a descrição da máquina e a causa em frase", () => {
  const h = happened(rec({ fields: { codigo: "terminal_observacao_falhou", causa: "capture_timeout", detalhe: "A tela do terminal da sessão não pôde ser lida." } }));
  assert.equal(h.summary, "A tela do terminal da sessão não pôde ser lida.");
  assert.equal(h.cause, "a captura da tela do terminal demorou demais");
  assert.match(h.technical, /health\.state · terminal_observacao_falhou · capture_timeout/);
});

test("causa desconhecida não vira frase, fica só o nome técnico", () => {
  const h = happened(rec({ fields: { codigo: "terminal_observacao_falhou", causa: "causa_nova" } }));
  assert.equal(h.cause, null);
  assert.match(h.technical, /causa_nova/);
  assert.equal(h.summary, "A tela do terminal da sessão não pôde ser lida.", "sem detalhe, a descrição vem do código");
});

test("ferramenta do agente e código do app", () => {
  const mcp = happened(rec({ event: "mcp.tool", action: "browser", fields: { codigo: "tool_failed", causa: "desktop_app_closed", action: "browser" } }));
  assert.equal(mcp.tool, "Navegador");
  assert.equal(mcp.cause, "o app do PC estava fechado");
  const app = happened(rec({ event: "api.sem_rede", fields: { codigo: "http_5xx" } }));
  assert.equal(app.cause, CLIENT_CODE_LABEL.http_5xx);
});

test("passos legíveis", () => {
  assert.deepEqual(stepText("tela.ver:chat"), { text: "Abriu a tela: conversa", known: true });
  assert.deepEqual(stepText("chat.opened"), { text: "Abriu o chat", known: true });
  assert.deepEqual(stepText("browser"), { text: "Chamou a ferramenta Navegador", known: true });
  assert.deepEqual(stepText("session.rename"), { text: "Pediu: renomear sessão", known: true });
  assert.deepEqual(stepText("sse.caiu:lista"), { text: "O canal ao vivo caiu (tela: lista de sessões)", known: true });
  assert.deepEqual(stepText("algo.novo"), { text: "algo.novo", known: false });
  assert.match(afterText("recovered")!, /^Recuperou sozinho/);
  assert.equal(afterText(null), null);
});

test("estado da máquina: faixas em frase e a mudança da primeira para a última vez", () => {
  const rows = stateRows(rec({ ctx_first: { mem_free: "ge40", provider: "claude", resumed: "lt5s" }, ctx_last: { mem_free: "lt5", provider: "claude" },
    batch: { version: "0.45.0", commit: "abc1234", install: "checkout", os: "linux", clock_skew_s: 130,
      machine: { os: "linux", os_name: "cachyos", os_version: "24.04", "cli.claude": "absent", ram_total: "16-32g", mux: "tmux", mux_version: "3.5a" } } }));
  const find = (label: string) => [...rows.build, ...rows.machine, ...rows.moment].find(r => r.label === label);
  assert.deepEqual([find("Memória livre")?.value, find("Memória livre")?.first], ["menos de 5% livre", "40% ou mais livre"]);
  assert.equal(find("Agente")?.first, undefined, "igual nas duas vezes não repete");
  assert.equal(find("Voltando da suspensão")?.value, "não informado", "só na primeira vez");
  assert.equal(find("Sistema")?.value, "CachyOS 24.04");
  assert.equal(find("Claude Code")?.value, "não instalado");
  assert.equal(find("Memória total")?.value, "16–32 GB");
  assert.equal(find("Terminal")?.value, "tmux 3.5a");
  assert.equal(find("Versão")?.value, "0.45.0 · commit abc1234");
  assert.equal(find("Instalação")?.value, "checkout de desenvolvimento");
  assert.equal(find("Relógio da máquina")?.value, "2 min atrasado");
  assert.equal(stateRows(rec({})).machine.length, 0, "pacote antigo sem retrato: nada inventado");
});

test("diferença do relógio", () => {
  assert.equal(skewText(20), "certo");
  assert.equal(skewText(-7200), "2 h adiantado");
  assert.match(skewText(null), /sem/);
});

// Toda causa e código fechado do servidor tem frase: a lista do painel acompanha events.rs.
test("toda causa de events.rs tem frase", () => {
  const src = readFileSync(new URL("../../../../crates/hangar-telemetry/src/events.rs", import.meta.url), "utf8");
  const quoted = (block: string) => [...block.matchAll(/"([a-z0-9_]+)"/g)].map(m => m[1]);
  const causes = [...src.matchAll(/causes: &\[([^\]]*)\]/g)].flatMap(m => quoted(m[1]));
  const list = (name: string) => quoted(src.match(new RegExp("pub const " + name + ": &\\[&str\\] = &\\[([^\\]]*)\\]"))![1]);
  const mcp = list("MCP_CAUSES"), client = list("CLIENT_CODES");
  assert.ok(causes.length > 100 && mcp.length > 50 && client.length > 10);
  assert.deepEqual([...causes, ...mcp].filter(c => !Object.hasOwn(CAUSES, c)), []);
  assert.deepEqual(client.filter(c => !Object.hasOwn(CLIENT_CODE_LABEL, c)), []);
});

test("título da falha na lista: frase em português, nunca o nome técnico", () => {
  const tool = rec({ level: "error", event: "mcp.tool", action: "browser", codigo: "tool_failed", fields: { codigo: "tool_failed", causa: "desktop_app_closed" } });
  assert.equal(headline(tool), "Navegador falhou: o app do PC estava fechado");
  const health = rec({ fields: { codigo: "terminal_observacao_falhou", causa: "capture_timeout" } });
  assert.equal(headline(health), "A tela do terminal da sessão não pôde ser lida");
  const unknown = rec({ event: "algo.novo", fields: {} });
  assert.equal(headline(unknown), "Falha sem frase neste painel");
});

test("título começa em maiúscula mesmo quando a descrição do servidor não", () => {
  assert.equal(headline(rec({ event: "sse.caiu", fields: { detalhe: "fluxo interrompido" } })), "A atualização ao vivo caiu no app");
});

test("pedido e leitura do app: título em português com o recurso e o porquê", () => {
  const read = rec({ event: "leitura", action: "session.history", codigo: "http_5xx", fields: { codigo: "http_5xx", action: "session.history" } });
  assert.equal(headline(read), "Uma leitura do app no servidor falhou (ler a conversa): " + CLIENT_CODE_LABEL.http_5xx);
  assert.equal(happened(read).tool, "ler a conversa");
  const act = rec({ event: "acao", action: "rota.nova", fields: { codigo: "http_4xx", causa: "erro_sessao_inexistente" } });
  assert.equal(headline(act), "Um pedido do app ao servidor falhou: " + lowerFirst(CAUSES.erro_sessao_inexistente).replace(/\.$/, ""));
  assert.equal(headline(rec({ event: "sse.quadro_novo", fields: {} })), "A atualização ao vivo teve um problema", "nome sem título usa a família");
});

test("sigla no começo da causa não vira minúscula", () => {
  assert.equal(lowerFirst("PC desligado"), "PC desligado");
  assert.equal(lowerFirst("O app do PC estava fechado"), "o app do PC estava fechado");
});

test("toda falha que o servidor projeta tem título próprio, nunca o texto do diário", () => {
  const diary = readFileSync(new URL("../../../../crates/hangar-telemetry/src/diary.rs", import.meta.url), "utf8");
  const screen = [...diary.slice(diary.indexOf("SCREEN_EVENTS"), diary.indexOf("];", diary.indexOf("SCREEN_EVENTS"))).matchAll(/"([a-z_.]+)"/g)].map(m => m[1]);
  assert.ok(screen.length > 20);
  for (const event of [...screen, "other"]) {
    const title = headline(rec({ event, level: "error", fields: { detalhe: "texto cru do diário" } }));
    assert.ok(!title.includes("texto cru") && !title.startsWith("Falha sem frase"), event + ": " + title);
  }
  const events = readFileSync(new URL("../../../../crates/hangar-telemetry/src/events.rs", import.meta.url), "utf8");
  for (const [, code] of events.matchAll(/Health \{ code: "([a-z_]+)"/g)) {
    assert.ok(!headline(rec({ event: "health.x", fields: { codigo: code } })).includes("sem frase"), code);
  }
  for (const [, feature] of events.matchAll(/\("(?:GET|POST|PUT|PATCH|DELETE)", "[^"]+", "([a-z_.]+)"\)/g)) {
    assert.ok(!headline(rec({ event: "http.action", action: feature, fields: { codigo: "http_409" } })).startsWith("Uma ação"), feature);
  }
});

test("telas, recursos e ferramentas novos em português", () => {
  assert.deepEqual(stepText("tela.ver:work_review"), { text: "Abriu a tela: revisão do trabalho", known: true });
  assert.deepEqual(stepText("tela.ver:integrations"), { text: "Abriu a tela: integrações", known: true });
  assert.deepEqual(stepText("session.upload"), { text: "Pediu: mandar anexo", known: true });
  assert.deepEqual(stepText("child_answer"), { text: "Chamou a ferramenta Responder a filha", known: true });
  const call = rec({ level: "error", event: "mcp.tool", action: "integration_call", fields: { codigo: "tool_failed" } });
  assert.equal(headline(call), "Chamar integração falhou");
  for (const tool of ["child_status", "child_answer", "integrations_list", "integration_tools", "integration_call"]) assert.ok(TOOLS[tool], tool);
});

test("toda tela e todo recurso têm rótulo, e os recursos novos têm ícone", () => {
  const diary = readFileSync(new URL("../../../../crates/hangar-telemetry/src/diary.rs", import.meta.url), "utf8");
  const block = diary.slice(diary.indexOf("const SCREENS"), diary.indexOf("];", diary.indexOf("const SCREENS")));
  const screens = [...block.matchAll(/"([a-z_]+)"/g)].map(m => m[1]);
  assert.ok(screens.includes("work_review"));
  for (const s of screens) assert.ok(Object.hasOwn(SCREEN_LABEL, s), s);
  const events = readFileSync(new URL("../../../../crates/hangar-telemetry/src/events.rs", import.meta.url), "utf8");
  const routes = events.slice(events.indexOf("pub const FEATURE_ROUTES"), events.indexOf("];", events.indexOf("pub const FEATURE_ROUTES")));
  const features = [...routes.matchAll(/\("[A-Z]+", "[^"]+", "([a-z_.]+)"\)/g)].map(m => m[1]);
  features.push(events.match(/SESSION_UPLOAD_FEATURE: &str = "([a-z_.]+)"/)![1]);
  assert.ok(features.length > 40);
  for (const f of features) assert.ok(Object.hasOwn(VALUES.feature, f), "rótulo de " + f);
  for (const f of ["session.upload", "session.auto_continue", "session.baton", "session.rename_suggestion", "session.codex_permissions", "session.mod_press",
    "placement.clone", "plugins.update", "plugins.enable", "plugins.disable", "plugins.uninstall", "plugins.marketplace_add", "integrations.add", "resource_catalog"]) {
    assert.ok(Object.hasOwn(FEATURE_ICON, f), "ícone de " + f);
  }
});

test("origem da falha: ferramenta do agente, servidor ou app", () => {
  assert.equal(originOf(rec({ event: "mcp.tool" })), "mcp");
  assert.equal(originOf(rec({ event: "health.state" })), "server");
  assert.equal(originOf(rec({ event: "http.action" })), "server");
  assert.equal(originOf(rec({ event: "sse.caiu" })), "app");
});

test("Ativos agora: o visto nas últimas 48 h vem antes, por máquinas e vezes; o resto fica no grupo de baixo", () => {
  const now = Date.parse("2026-12-03T12:00:00Z");
  const old = rec({ event: "health.plugin", machines: 11, count: 4737, last: "2026-11-30 09:00:00", last_version: "0.1.0.12584" });
  const fewMachines = rec({ event: "a", machines: 2, count: 50, last: "2026-12-03 11:00:00" });
  const moreCount = rec({ event: "b", machines: 3, count: 9, last: "2026-12-01 12:30:00" });
  const lessCount = rec({ event: "c", machines: 3, count: 4, last: "2026-12-02 08:00:00" });
  const edge = rec({ event: "d", machines: 1, count: 1, last: "2026-12-01 11:59:59" });
  const { active, stopped } = splitActive([old, lessCount, edge, fewMachines, moreCount], now);
  assert.deepEqual(active.map(r => r.event), ["b", "c", "a"]);
  assert.deepEqual(stopped.map(r => r.event), ["health.plugin", "d"]);
});
