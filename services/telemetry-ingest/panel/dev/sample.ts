// Dados de exemplo para o modo dev e para os prints: mesma forma de /panel/data e /panel/trail.
import type { ConnectEvent, ConnectOverview, Dims, FailureRecord, LogLine, Summary, Trail, TrailDay } from "../src/lib/types";

let seed = 7;
const rnd = () => ((seed = (seed * 16807) % 2147483647) - 1) / 2147483646;
const pick = <T,>(xs: T[]) => xs[Math.floor(rnd() * xs.length)];
const int = (a: number, b: number) => a + Math.floor(rnd() * (b - a + 1));
const hex = (n: number) => Array.from({ length: n }, () => "0123456789abcdef"[int(0, 15)]).join("");

const DAYS = 90;
const today = () => { const d = new Date(); d.setUTCHours(0, 0, 0, 0); return d; };
const dayOf = (i: number) => new Date(today().getTime() - i * 86400000).toISOString().slice(0, 10);

// Mesma forma dos releases package-latest e package-beta: versões guardadas, da mais velha para a mais nova.
const PUBLISHED: Record<string, Record<string, string[]>> = {
  latest: { linux: ["12251", "12256", "12266", "12296", "12300"], windows: ["11980", "11989", "12029", "12238", "12251"] },
  beta: { linux: ["11826", "11827", "11828", "11914", "12244"], windows: ["11342", "11826", "11827", "11828", "12244"] },
};
const v = (n: string) => "0.1.0." + n;
const MACHINES = Array.from({ length: 48 }, (_, i) => {
  const os = i % 5 === 0 ? "windows" : i % 7 === 0 ? "macos" : "linux";
  const install = i === 43 ? "checkout" : "package";
  const channel = i === 42 ? "other" : i % 6 === 0 ? "beta" : "latest";
  const list = PUBLISHED[channel]?.[os] ?? PUBLISHED.latest.linux;
  const version = install === "checkout" || channel === "other" ? v("12301") : channel === "latest" && os === "linux" && i % 9 === 4 ? v("12238") : v(list[[4, 4, 2, 3, 4, 1][i % 6]]);
  return { id: hex(32), os, version, channel, install, last: new Date(Date.now() - ((i * 37) % 40) * 3600000 - ((i * 13) % 60) * 60000).toISOString().slice(0, 19) + "Z" };
});
const published = (): Summary["published"] => ({ error: null, channels: Object.fromEntries(Object.entries(PUBLISHED).map(([channel, byOs]) =>
  [channel, Object.entries(byOs).flatMap(([os, list]) => list.map((n, k) => ({ version: v(n), os,
    at: new Date(Date.now() - ((list.length - 1 - k) * 5 + (os === "windows" ? 4 : 0) + (channel === "beta" ? 30 : 0)) * 3600000).toISOString().slice(0, 19) + "Z" })))])) });

type Row = { day: string; event: string; dims: Dims; bucket: string | null; count: number; machines: number };
const rows: Row[] = [];
const BUCKETS = ["lt100ms", "lt300ms", "lt1s", "lt3s", "lt10s", "lt30s", "ge30s"];
const PROVIDERS: [string, number][] = [["claude", 0.52], ["codex", 0.21], ["pi", 0.11], ["kimi", 0.09], ["omp", 0.05], ["antigravity", 0.02]];
const MODELS: Record<string, string[]> = { claude: ["claude-opus-5-5", "claude-sonnet-5-5", "claude-fable-5-2"], codex: ["gpt-6.1-sol", "gpt-6-astra"],
  pi: ["k3-256k", "engine"], kimi: ["kimi-k3"], omp: ["engine"], antigravity: ["other"] };
const active = (i: number) => Math.round(26 + 10 * Math.sin(i / 9) + (i % 7 === 0 || i % 7 === 6 ? -6 : 0) + (i < 20 ? 6 : 0));

const add = (day: string, event: string, dims: Dims, count: number, machines: number, bucket: string | null = null) => {
  if (count > 0) rows.push({ day, event, dims, bucket, count, machines: Math.max(1, Math.min(machines, count)) });
};
const spread = (day: string, event: string, dims: Dims, total: number, m: number, peak: number) => {
  BUCKETS.forEach((b, j) => add(day, event, dims, Math.round(total * Math.exp(-((j - peak) ** 2) / 2.2) / 2.4), m, b));
};

const daily: { day: string; machines: number }[] = [];
const senders = ["person", "hangar", "person", "agent", "person", "unknown", "person", "hangar", "agent"];
for (let i = DAYS - 1; i >= 0; i--) {
  const day = dayOf(i), m = active(i);
  daily.push({ day, machines: m });
  const grow = 1 + (DAYS - i) / 140;
  for (const [index, [p, share]] of PROVIDERS.entries()) {
    const msgs = Math.round(m * 9 * share * grow * (0.8 + rnd() * 0.4));
    const sender = (offset: number) => senders[(i + index + offset) % senders.length];
    add(day, "message_sent", { provider: p, surface: "terminal", sent_by: sender(0) }, Math.round(msgs * 0.62), Math.ceil(m * share * 1.6));
    add(day, "message_sent", { provider: p, surface: "headless", sent_by: sender(3) }, Math.round(msgs * 0.38), Math.ceil(m * share));
    const turns = Math.round(msgs * 0.94);
    // Só os dias recentes têm o modelo, o desfecho e os tokens de cada resposta: como as máquinas que já atualizaram.
    if (i >= 3) add(day, "turn_finished", { provider: p }, turns, Math.ceil(m * share * 1.6));
    else for (const [j, model] of MODELS[p].entries()) {
      const versioned = model.replace(/^claude-/, "");
      // O primeiro modelo leva 65% e os outros dividem o resto, somando exatamente as respostas do dia.
      const n = MODELS[p].length, first = n === 1 ? turns : Math.round(turns * 0.65), rest = turns - first;
      const part = j === 0 ? first : Math.floor(rest / (n - 1)) + (j - 1 < rest % (n - 1) ? 1 : 0);
      for (const [outcome, f] of [["completed", 0.86], ["interrupted", 0.09], ["failed", 0.05]] as [string, number][])
        add(day, "turn_finished", { provider: p, model: versioned, effort: p === "claude" ? "high" : "medium", outcome, surface: "terminal" }, Math.round(part * f), Math.ceil(m * share));
      for (const [kind, band] of [["input", "lt10k"], ["cache_read", j ? "lt100k" : "lt1m"], ["output", "lt1k"], ["reasoning", p === "antigravity" ? "unavailable" : "lt1k"]] as [string, string][])
        add(day, "turn_tokens", { provider: p, model: versioned, kind, band }, part, Math.ceil(m * share));
    }
    for (const model of MODELS[p]) {
      const opened = Math.round(m * share * 1.1 * (0.6 + rnd()));
      const e = p === "claude" ? pick(["high", "xhigh", "max", "medium"]) : p === "codex" ? pick(["medium", "high", "xhigh"]) : pick(["", "low", "medium"]);
      spread(day, "session_opened", { provider: p, model, effort: e, surface: rnd() > 0.4 ? "terminal" : "headless", origin: rnd() > 0.2 ? "person" : "session" },
        opened, Math.ceil(m * share), 2);
    }
  }
  for (const [c, f] of [["native", 0.48], ["ios", 0.28], ["android", 0.07], ["pwa", 0.17]] as [string, number][])
    add(day, "app_visible_minutes", { client: c }, Math.round(m * 95 * f * (0.8 + rnd() * 0.4)), Math.ceil(m * f * 1.4));
  for (const [feat, w] of [["search", 9], ["session.answer", 14], ["session.interrupt", 6], ["session.rename", 3], ["session.pair", 4], ["ask_history", 5],
    ["session.queue", 7], ["session.browser", 5], ["session.account", 2], ["session.model", 3], ["broadcast", 1], ["vault.use", 2], ["diag_report", 0.4],
    ["session.reopen", 2], ["session.close", 8], ["archive.resume", 1.2]] as [string, number][])
    add(day, "feature_used", { feature: feat }, Math.round(m * w * 0.3 * (0.6 + rnd() * 0.8)), Math.ceil(m * 0.5));
  for (const [tool, w, err] of [["browser", 22, 0.04], ["send", 14, 0.01], ["html_render", 9, 0.02], ["sessions", 8, 0], ["new_session", 4, 0.06],
    ["browser_goal", 3, 0.12], ["contract", 2, 0], ["browser_open", 6, 0.03], ["vault_fill", 1, 0.05], ["mission", 1.5, 0]] as [string, number, number][]) {
    const n = Math.round(m * w * 0.4 * (0.6 + rnd() * 0.8));
    add(day, "mcp_tool", { tool }, Math.round(n * (1 - err)), Math.ceil(m * 0.4));
    add(day, "mcp_tool", { tool, error: "true" }, Math.round(n * err), Math.ceil(m * 0.1));
  }
  spread(day, "chat_open", { client: "native" }, m * 30, m, 1);
  spread(day, "chat_open", { client: "ios" }, m * 14, m, 2);
  spread(day, "dictation", { route: "sessao" }, m * 3, m, 3);
  spread(day, "voice_call", {}, Math.round(m * 0.4), m, 5);
  spread(day, "client_route", { kind: "tailscale", client: "ios" }, m * 2, m, 2);
  spread(day, "client_route", { kind: "lan", client: "native" }, m * 3, m, 0);
  spread(day, "server_startup", { kind: "update" }, Math.round(m * 0.3), m, 3);
  add(day, "peers", { kind: "tailscale" }, m, m);
  add(day, "peers", { kind: "lan" }, Math.round(m * 0.6), m);
  add(day, "problem_shown", { code: pick(["limit_switch_login_lost", "terminal_died", "session_kill_unconfirmed"]) }, int(0, 4), 3);
  add(day, "session_open_failed", { provider: pick(["claude", "codex", "kimi"]), code: pick(["erro_pasta", "motor_invalido", "conta_sem_login"]) }, int(0, 5), 3);
  add(day, "send_failed", { code: pick(["runtime_unhealthy", "codex_composer_busy"]) }, int(0, 3), 2);
  add(day, "session_fallen", { cause: pick(["terminal_out_of_memory", "terminal_died"]) }, i % 5 === 0 ? int(1, 3) : 0, 2);
  add(day, "client_fatal", { client: pick(["ios", "native", "android"]) }, i % 9 === 0 ? 1 : 0, 1);
  add(day, "limit_switch", { ok: rnd() > 0.15 ? "true" : "false" }, int(0, 3), 2);
  add(day, "update_finished", { from: "0.44.1", to: "0.45.0", result: rnd() > 0.1 ? "updated" : "failed" }, i < 12 ? int(1, 5) : 0, 5);
  add(day, "update_step", { step: pick(["download", "swap", "restart"]), ok: "true" }, i < 12 ? int(2, 8) : 0, 5);
  add(day, "update_failed_code", { code: "update_health_timeout" }, i === 4 || i === 9 ? 1 : 0, 1);
  if (i === 3) add(day, "diary_dropped", { part: "trail" }, 120, 1);
}
const SETTINGS: [string, [string, number][]][] = [
  ["theme", [["dark", 30], ["auto", 11], ["desktop", 6], ["light", 3]]], ["palette", [["classic", 33], ["neutral", 12]]],
  ["text_size", [["normal", 36], ["large", 8], ["small", 4]]], ["tool_look", [["chips", 24], ["tree", 14], ["terminal", 8]]],
  ["delivery", [["queue", 22], ["direct", 16], ["jev", 6]]], ["navigation", [["sidebar", 21], ["tabs", 12], ["bottom_tabs", 5]]],
  ["language", [["pt", 38], ["en", 9]]], ["default_provider", [["claude", 29], ["codex", 10], ["pi", 4], ["kimi", 3]]],
  ["default_effort", [["high", 18], ["xhigh", 14], ["max", 7], ["medium", 6]]], ["connect", [["on", 14], ["off", 32]]],
  ["computer_use", [["on", 9], ["off", 37]]], ["whatsapp", [["installed", 5], ["no", 41]]], ["conversation_beta", [["on", 12], ["off", 34]]],
  ["dictation_provider", [["groq", 13], ["openai", 9], ["whisper_cpp", 4], ["none", 20]]],
];

// Retrato e ambiente da amostra, nas faixas fechadas que a máquina manda.
const CTX: Record<string, string>[] = [
  { up: "ge1d", mem_free: "lt5", disk_free: "ge20g", load: "lt2", sessions: "4-9", working: "2-3", "sessions.claude.terminal": "2-3",
    "sessions.codex.headless": "1", provider: "claude", surface: "terminal", model: "opus", state: "working", cli: "2.1.195" },
  { up: "lt1d", mem_free: "ge40", disk_free: "ge20g", load: "lt0_5", sessions: "2-3", working: "1", provider: "claude", surface: "headless",
    model: "sonnet", state: "working", cli: "2.1.195" },
  { client: "ios", client_version: "1.4.2", resumed: "lt5s" },
  { up: "ge1d", mem_free: "lt5", disk_free: "lt5g", load: "ge2", sessions: "ge10", working: "4-9", exit: "sigkill" },
];
const MACHINE_ENV: Record<string, string>[] = [
  { os: "linux", os_name: "cachyos", os_version: "absent", cpus: "9-16", ram_total: "16-32g", mux: "tmux", mux_version: "3.5a",
    "cli.claude": "2.1.195", "cli.codex": "0.120.0", "cli.pi": "absent", "accounts.claude": "2-3", "accounts.codex": "1", connect: "on", tailscale: "on" },
  { os: "windows", os_name: "windows_11", os_version: "26100", cpus: "5-8", ram_total: "8-16g", mux: "psmux", mux_version: "0.4.1",
    "cli.claude": "2.1.190", "cli.codex": "absent", "accounts.claude": "1", connect: "off", tailscale: "on" },
];
const RECORDS = ((): Omit<FailureRecord, "daily" | "count" | "first" | "last">[] => [
  ["warn", "health.state", "terminal_observacao_falhou", "health", null, null, "A tela do terminal da sessão não pôde ser lida.", "capture_timeout"],
  ["error", "mcp.tool", "tool_failed", "dispatch", null, "browser", "A ferramenta informou que não concluiu a operação.", "desktop_app_closed"],
  ["error", "api.sem_rede", "http_5xx", "connect", null, null, "O aplicativo não conseguiu conectar ao servidor.", null],
  ["error", "health.server_exit", "server_exit", "health", null, null, "O servidor do Hangar parou.", "out_of_memory"],
  ["warn", "health.state", "state_facts_unavailable", "health", null, null, "O estado da sessão não pôde ser lido; ficou o último valor.", "binding_missing"],
  ["warn", "sse.caiu", "silencio", "stream", null, null, "O fluxo de eventos do servidor foi interrompido.", null],
  ["error", "http.action", "http_409", "request", null, "session.rename", "O estado atual do recurso impediu a operação.", null],
  ["error", "mcp.tool", "tool_failed", "dispatch", null, "new_session", "A ferramenta informou que não concluiu a operação.", "erro_nome_em_uso"],
  ["warn", "health.limit_switch", "limit_switch_no_room", "health", null, null, "A sessão bateu o limite e nenhuma outra conta tinha folga.", "all_full"],
  ["error", "health.headless", "headless_processo_caiu", "health", null, null, "O processo da sessão sem terminal terminou sozinho.", "sigkill"],
  ["error", "health.session_open", "erro_criacao_sessao", "health", null, null, "A sessão pedida não pôde ser criada.", "root_not_allowed"],
  ["warn", "servidor.parado", "other", "other", null, null, null, null],
  ["error", "lista.falhou", "json_invalido", "request", null, null, "O aplicativo não conseguiu carregar a lista de sessões.", null],
  ["warn", "health.plugin", "plugin_identity_missing", "health", null, null, "O plugin da sessão Claude não foi reconhecido pelo servidor.", "key_mismatch"],
  ["warn", "health.work_review", "work_review_refresh_failed", "health", null, null, "A revisão do trabalho não pôde ser relida no conector.", "timeout"],
  ["warn", "other", "other", "other", null, null, null, null],
].map(([level, event, codigo, etapa, erro_tipo, action, detalhe, causa], k) => ({
  level: level as "error" | "warn", event: event as string, codigo, etapa, erro_tipo, action,
  machines: [16, 12, 10, 3, 9, 6, 14, 3, 11, 4, 5, 2, 8, 1, 7, 2][k], versions: k % 3 ? ["0.45.0"] : ["0.44.1", "0.45.0"], os: k % 4 ? ["linux"] : ["linux", "windows"],
  sample_at: null,
  fields: { codigo, etapa, erro_tipo, action, detalhe, causa: causa ?? undefined, tela: k % 2 ? "chat" : "lista", ms: k % 3 === 0 ? String(int(80, 9000)) : undefined, provider: k % 2 ? "claude" : "codex" },
  trail: k < 4 ? [["app.visivel", "tela.ver:lista", "chat.opened:chat", "session.answer"], ["tela.ver:chat", "session.browser", "browser_open", "browser"],
    ["app.oculto", "app.visivel", "sse.abrir:lista"], []][k]
    : k % 5 === 4 ? [] : ["app.visivel", "tela.ver:lista", pick(["chat.opened", "search", "login.concluido"]), pick(["send", "session.answer"]), "session.queue"].slice(0, int(2, 5)),
  // As quatro primeiras são do contrato novo; as outras vêm como de pacote antigo, sem retrato.
  ...(k < 4 ? {
    trail_last: [["tela.ver:chat", "session.interrupt", "app.oculto", "app.visivel"], ["tela.ver:chat", "browser", "send", "browser"], ["app.oculto", "app.visivel"], []][k],
    ctx_first: k === 0 ? { ...CTX[0], mem_free: "lt20", load: "lt1" } : CTX[k], ctx_last: CTX[k],
    after: [null, "other_action", "recovered", null][k], capped: false,
    batch: { version: "0.45.0", commit: k === 2 ? "dev" : "a1b2c3d", install: k === 2 ? "checkout" : "package", os: k === 2 ? "windows" : "linux",
      clock_skew_s: [3, -15, 185, null][k], machine: MACHINE_ENV[k === 2 ? 1 : 0] },
  } : { trail_last: [], ctx_first: {}, ctx_last: {}, after: null, capped: false,
    batch: { version: "0.44.1", commit: "dev", install: null, os: "linux", clock_skew_s: null, machine: {} } }),
})))();

const STOPPED: Record<number, number> = { 0: 4, 6: 3, 13: 6 };

const LOGS: [string, string, string][] = [
  ["error", "hangar_server::runtime::claude", "cano fechou antes do fim do turno (exit 137)"],
  ["warn", "hangar_server::list::bridge", "lista sem fatos do plugin por 3 s; mantida a última rodada boa"],
  ["error", "hangar_server::update::http", "download da versão 0.45.0 falhou: connection reset by peer"],
  ["warn", "hangar_server::groups::outbox", "máquina dona do grupo fora do ar; recado na fila"],
  ["warn", "hangar_server::cota", "fonte de cota levou 429; espera 10 min"],
  ["error", "hangar_server::share", "funnel não confirmou o endereço público em 30 s"],
  ["warn", "hangar_transcript::codex", "linha desconhecida no rollout ignorada (type=turn_context_v3)"],
  ["warn", "hangar_server::keyring", "chaveiro login trancado depois do boot"],
  ["error", "hangar_server::mcp", "identidade do chamador ambígua: dois panes com a mesma chave"],
  ["warn", "hangar_dream", "consolidação adiada: trava .consolidate-lock de outra máquina"],
];

export function summary(days: number, sources: "normal" | "mixed" | "legacy" = "normal"): Summary {
  const from = dayOf(days - 1);
  const inP = rows.filter(r => r.day >= from).map(r => {
    if (r.event !== "message_sent" || sources === "normal" || (sources === "mixed" && r.dims.provider !== "pi")) return r;
    const { sent_by, ...dims } = r.dims;
    return { ...r, dims: { ...dims, origin: sent_by === "person" ? "person" : "session" } };
  });
  const key = (...p: unknown[]) => JSON.stringify(p);
  const group = <T,>(xs: Row[], k: (r: Row) => string, make: (r: Row) => T, fold: (acc: T, r: Row) => void) => {
    const m = new Map<string, T>();
    for (const r of xs) { const kk = k(r); if (!m.has(kk)) m.set(kk, make(r)); fold(m.get(kk)!, r); }
    return [...m.values()];
  };
  const by_dims = group(inP, r => key(r.event, r.dims), r => ({ event: r.event, dims: r.dims, count: 0, machines: 0 }),
    (a, r) => { a.count += r.count; a.machines = Math.min(48, Math.max(a.machines, r.machines) + 1); });
  const settingsDays = Math.min(days, 7);
  for (const [setting, vals] of SETTINGS) for (const [value, m] of vals) {
    by_dims.push({ event: "settings", dims: { setting, value, client: "server" }, count: m * settingsDays, machines: m });
  }
  by_dims.push({ event: "settings", dims: { setting: "theme", value: "dark", client: "ios" }, count: 60, machines: 17 },
    { event: "settings", dims: { setting: "theme", value: "auto", client: "ios" }, count: 30, machines: 9 });
  const by_bucket = group(inP.filter(r => r.bucket), r => key(r.event, r.bucket), r => ({ event: r.event, bucket: r.bucket!, count: 0, machines: 0 }),
    (a, r) => { a.count += r.count; a.machines = Math.min(48, Math.max(a.machines, r.machines) + 1); });
  const trend = group(inP, r => key(r.day, r.event, r.dims), r => ({ day: r.day, event: r.event, dims: r.dims, count: 0 }), (a, r) => { a.count += r.count; });
  const counters = group(inP, r => key(r.event, r.dims, r.bucket), r => ({ event: r.event, dims: r.dims, bucket: r.bucket, count: 0, machines: 0 }),
    (a, r) => { a.count += r.count; a.machines = Math.min(48, Math.max(a.machines, r.machines) + 1); });
  const records: FailureRecord[] = RECORDS.map((r, k) => {
    const d: { day: string; count: number }[] = [];
    for (let i = days - 1; i >= 0; i--) {
      const n = (i + k) % (k % 3 + 2) === 0 ? int(1, 3 + (k % 4) * 2) : 0;
      // As de STOPPED pararam de aparecer há alguns dias: vão para o grupo de baixo do "Ativos agora".
      if (n && !(k === 3 && i > 14) && !(i < (STOPPED[k] ?? 0))) d.push({ day: dayOf(i), count: n });
    }
    const count = d.reduce((s, x) => s + x.count, 0) || 1;
    const first = (d[0]?.day ?? dayOf(0)) + " 08:" + String(10 + k).padStart(2, "0") + ":03";
    const last = (d.at(-1)?.day ?? dayOf(0)) + " " + String(9 + (k % 12)).padStart(2, "0") + ":4" + (k % 10) + ":17";
    return { ...r, count, daily: d, first, last, sample_at: last, last_version: STOPPED[k] ? r.versions[0] : r.versions.at(-1), fields: Object.fromEntries(Object.entries(r.fields ?? {}).filter(([, v]) => typeof v === "string")) };
  }).sort((a, b) => b.machines - a.machines || b.count - a.count);
  const logs: LogLine[] = LOGS.map(([level, target, message], k) => ({ level: level as "error" | "warn", target, message,
    count: [412, 96, 33, 210, 58, 7, 1204, 19, 4, 61][k], machines: [12, 9, 4, 6, 10, 2, 21, 5, 1, 3][k],
    first_day: dayOf(Math.min(days - 1, 3 + k * 2)), last_day: dayOf(k % 3), versions: k % 2 ? ["0.45.0"] : ["0.44.1", "0.45.0"] }));
  const steps = ["app.visivel", "tela.ver", "chat.opened", "send", "session.answer", "search", "login.concluido", "session.queue", "app.oculto", "browser_open"];
  const transitions = steps.flatMap((a, i) => steps.filter((b, j) => b !== a && (j === i + 1 || (i * 3 + j) % 7 === 0)).map(b => ({ from: a, to: b,
    count: Math.round((900 - i * 70 - steps.indexOf(b) * 20) * days / 30), machines: Math.max(2, 30 - i * 2) })))
    .sort((x, y) => y.count - x.count).slice(0, 50);
  const trail_days: TrailDay[] = [];
  for (let i = 0; i < Math.min(days, 10); i++) for (const m of MACHINES.slice(0, 8 - (i % 3))) trail_days.push({ machine: m.id, label: m.id.slice(0, 8),
    day: dayOf(i), os: m.os, version: m.version, steps: 80 + ((i * 37 + m.id.charCodeAt(0)) % 300), problems: (i + m.id.charCodeAt(1)) % 4 });
  const active = { machines_7d: 37, machines_30d: 44, owners_7d: 26, owners_30d: 31 };
  const periodMachines = MACHINES.slice(0, days <= 7 ? active.machines_7d - 2 * (7 - days) : Math.min(active.machines_30d, active.machines_7d + days - 7));
  const owners = days <= 7 ? active.owners_7d - (7 - days) : Math.min(active.owners_30d, active.owners_7d + days - 7);
  const env = (["version", "os", "channel"] as const).flatMap(k => {
    const c = new Map<string, number>();
    for (const m of periodMachines) c.set(m[k], (c.get(m[k]) ?? 0) + 1);
    return [...c].sort((a, b) => b[1] - a[1]).map(([value, machines]) => ({ key: k, value, machines }));
  });
  // Velocidade: faixas por sistema, com a forma de cada medida (abrir conversa mais lento no Windows). As medidas novas usam as dez
  // faixas; `old` é lote de versão antiga, nas sete faixas e sem as dimensões novas. `few` grava a contagem exata, sem escalar pelo período.
  const speed: Summary["speed"] = [];
  const NEW = ["lt100ms", "lt300ms", "lt1s", "lt2s", "lt3s", "lt5s", "lt10s", "lt20s", "lt30s", "ge30s"];
  const curve = (event: string, dims: Dims, os: string, total: number, peak: number, old: boolean) => (old ? BUCKETS : NEW).forEach((bucket, j) => {
    const count = Math.round(total * Math.exp(-((j - peak) ** 2) / 1.4) / 2) * Math.ceil(days / 7);
    if (count) speed.push({ event, dims, bucket, os, count, machines: Math.min(44, 3 + count) });
  });
  // As medidas novas levam o estado da máquina: a maior parte com ela folgada, e as ocupadas e sem memória mais lentas.
  // O app do celular não manda estado.
  const speedRow = (event: string, dims: Dims, os: string, total: number, peak: number, old = false) => {
    if (old || dims.client === "ios" || dims.client === "android") return curve(event, dims, os, total, peak, old);
    const cpu = (calm: boolean): Dims => (os === "windows" ? { cpu: calm ? "lt50" : "ge80" } : { load: calm ? "lt0_5" : "ge2" });
    curve(event, { ...dims, ...cpu(true), mem_free: "ge40" }, os, Math.round(total * 0.7), peak, false);
    curve(event, { ...dims, ...cpu(false), mem_free: "lt40" }, os, Math.round(total * 0.2), peak + 2, false);
    curve(event, { ...dims, ...cpu(true), mem_free: "lt10" }, os, Math.round(total * 0.1), peak + 3, false);
  };
  const few = (event: string, dims: Dims, os: string, bucket: string, count: number) => speed.push({ event, dims, bucket, os, count, machines: count });
  const OPEN_STEPS: Record<string, [string, number][]> = {
    "claude|terminal": [["account", 0], ["worktree", 4], ["validate", 0], ["trust_folder", 1], ["prepare_command", 1], ["create_terminal", 2], ["clear_previous", 0], ["ready_wait", 3.6]],
    "claude|headless": [["account", 0], ["validate", 0], ["prepare_command", 1], ["ready_wait", 3]],
    "codex|terminal": [["account", 0], ["validate", 0], ["trust_folder", 1], ["prepare_command", 1.4], ["create_terminal", 2], ["agent_up", 5.2], ["ready_wait", 4]],
  };
  for (const [os, slow] of [["linux", 0], ["windows", 1], ["macos", 0]] as [string, number][]) {
    const big = os === "linux" ? 1 : 0.35;
    const open = (provider: string, surface: string, extra: Dims, total: number, peak: number) =>
      speedRow("session_ready", { provider, surface, opened_by: "person", worktree: "false", model: "other", ...extra }, os, Math.round(total * big), peak + slow);
    open("claude", "terminal", { prewarm: "false", model: "opus" }, 40, 4);
    open("claude", "terminal", { prewarm: "false", worktree: "true", model: "sonnet" }, 10, 5);
    open("claude", "headless", { prewarm: "true", model: "opus" }, 30, 0.4);
    open("claude", "headless", { prewarm: "false", model: "opus" }, 12, 4.4);
    open("codex", "terminal", { prewarm: "false", model: "gpt-6.1-sol" }, 20, 6);
    open("codex", "headless", { prewarm: "false", model: "gpt-6.1-sol" }, 8, 4);
    // Versão antiga: sem prewarm, worktree e model, e nas faixas antigas.
    speedRow("session_ready", { provider: "claude", surface: "terminal", opened_by: "person" }, os, Math.round(24 * big), 3, true);
    speedRow("session_ready", { provider: "claude", surface: "terminal", opened_by: "agent" }, os, 10, 4);
    for (const [key, steps] of Object.entries(OPEN_STEPS)) for (const [step, peak] of steps) {
      const [provider, surface] = key.split("|");
      speedRow("session_open_step", { provider, surface, opened_by: "person", step }, os, Math.round(30 * big), peak + slow * 0.5);
    }
    speedRow("server_startup", {}, os, os === "macos" ? 0 : 6, 2 + slow, true);
    speedRow("server_startup", {}, os, os === "macos" ? 0 : 8, 4 + slow);
    if (os !== "macos") for (const [step, peak, extra] of [["listen", 1], ["update_steps", 2.4], ["harness", 3.6], ["prepare_sessions", 4.4], ["restore", 5.2, { restored: "4-9" }]] as [string, number, Dims?][])
      speedRow("server_startup_step", { step, ...extra }, os, 8, peak + slow);
    for (const [p, peak] of [["claude", 4.6], ["codex", 4.2], ["kimi", 5.6]] as [string, number][])
      speedRow("session_first_send", { provider: p, surface: "headless" }, os, os === "linux" ? 9 : 3, peak + slow * 0.4);
    for (const [p, surface, model, effort, peak, ack] of [["claude", "terminal", "opus", "high", 4.4, 1], ["claude", "terminal", "sonnet", "medium", 3.6, 1],
      ["claude", "headless", "opus", "xhigh", 4.8, 0.4], ["codex", "terminal", "gpt-6.1-sol", "high", 5, 2], ["codex", "headless", "gpt-6.1-sol", "medium", 4.6, 1.4],
      ["pi", "terminal", "engine", "low", 3.8, -1]] as [string, string, string, string, number, number][]) {
      speedRow("first_reply", { provider: p, surface, model, effort }, os, Math.round(120 * big), peak);
      if (ack >= 0 && model !== "sonnet") speedRow("send_ack", { provider: p, surface }, os, Math.round(110 * big), ack + slow * 0.5);
    }
    // Versão antiga do first_reply: sem model e effort.
    speedRow("first_reply", { provider: "claude", surface: "terminal" }, os, Math.round(60 * big), 3, true);
    for (const [c, peak] of [["native", 2.2], ["ios", 3], ["android", 4]] as [string, number][]) {
      speedRow("app_ready", { client: c, route: c === "native" ? "principal" : "tailscale", servers: "2-3" }, os, c === "native" ? 30 : 0, peak + slow * 0.5);
      speedRow("chat_open", { client: c, route: "principal", provider: "claude", surface: "terminal", history: "lt200", cache: "warm" }, os, c === "native" ? 60 : 0, peak - 1.2);
    }
  }
  for (const [c, peak] of [["ios", 3], ["android", 4]] as [string, number][]) {
    speedRow("app_ready", { client: c, route: "rede_local", servers: "1" }, "linux", 14, peak - 1);
    speedRow("app_ready", { client: c, route: "connect", servers: "4-9" }, "linux", 8, peak + 1.4);
    speedRow("chat_open", { client: c, route: "tailscale", provider: "codex", surface: "headless", history: "lt500", cache: "cold" }, "linux", 40, peak - 0.6);
  }
  // Versão antiga de app_ready e chat_open: só o app.
  speedRow("app_ready", { client: "ios" }, "linux", 20, 3, true);
  speedRow("chat_open", { client: "native" }, "linux", 30, 1, true);
  for (const [provider, audio, route, peak] of [["groq", "lt15s", "sessao", 2.4], ["groq", "lt30s", "ditado", 3.2], ["openai", "lt15s", "sessao", 4],
    ["openai", "lt1m", "ditado", 5], ["whisper_cpp", "lt30s", "relimpar", 5.6], ["whisper_cpp", "unknown", "sessao", 6]] as [string, string, string, number][])
    speedRow("dictation", { route, status: "ok", provider, audio }, "linux", 10, peak);
  speedRow("dictation", { route: "sessao", status: "cancelled", provider: "groq", audio: "lt15s" }, "linux", 8, 5);
  speedRow("dictation", { route: "ditado", status: "error", provider: "openai", audio: "lt30s" }, "linux", 3, 6);
  speedRow("dictation", { route: "sessao", status: "ok" }, "linux", 12, 3, true);
  // Poucos dados (< 5): uma abertura do Antigravity, três do Kimi e um ditado pelo ElevenLabs.
  few("session_ready", { provider: "antigravity", surface: "terminal", opened_by: "person", prewarm: "false", worktree: "false", model: "other" }, "linux", "ge30s", 1);
  few("session_ready", { provider: "kimi", surface: "terminal", opened_by: "person", prewarm: "false", worktree: "false", model: "other" }, "linux", "lt10s", 3);
  few("first_reply", { provider: "kimi", surface: "terminal", model: "other", effort: "default" }, "linux", "lt20s", 2);
  few("send_ack", { provider: "kimi", surface: "terminal" }, "linux", "lt1s", 2);
  few("dictation", { route: "sessao", status: "ok", provider: "elevenlabs", audio: "lt5s" }, "linux", "lt2s", 2);
  const p = daily.filter(d => d.day >= from);
  const machineEnv = new Map<string, NonNullable<Summary["machine_env"]>[number]>();
  const addEnv = (key: string, value: string) => {
    const group = `${key}:${value}`;
    const row = machineEnv.get(group) ?? { key, value, machines: 0 };
    row.machines++;
    machineEnv.set(group, row);
  };
  for (const [i, machine] of periodMachines.entries()) {
    addEnv("install", i % 13 === 0 ? "unknown" : machine.install);
    if (i % 13 === 0) continue;
    const facts = MACHINE_ENV[machine.os === "windows" ? 1 : 0];
    addEnv("os_name", machine.os === "macos" ? "macos" : machine.os === "linux" && i % 3 === 0 ? "ubuntu" : facts.os_name);
    for (const key of ["cpus", "ram_total", "connect", "tailscale"]) addEnv(key, facts[key]);
    addEnv("mux", machine.os === "macos" ? "none" : facts.mux);
    for (const [key, value] of Object.entries(facts)) {
      if (key.startsWith("accounts.")) addEnv(key, value);
      if (key.startsWith("cli.") && value !== "absent") addEnv("cli_installed", key.slice(4));
    }
  }
  return {
    speed,
    records, records_total: records.length, transitions, transitions_total: transitions.length + 18, trail_days, trail_days_total: trail_days.length,
    refusals: { declined: days >= 30 ? 9 : 3, revoked: days >= 30 ? 2 : 1 }, days,
    active,
    period: { batches: p.reduce((s, d) => s + d.machines, 0), machines: periodMachines.length, owners, partial_batches: 6 },
    machines: periodMachines.map((m, i) => ({ label: m.id.slice(0, 8), os: m.os, version: m.version, channel: m.channel, install: i % 13 === 0 ? null : m.install, last: m.last })), published: published(),
    machine_env: [...machineEnv.values()].sort((a, b) => a.key.localeCompare(b.key) || b.machines - a.machines || a.value.localeCompare(b.value)),
    daily: p, env, per_owner: [{ machines: 1, owners: 22 }, { machines: 2, owners: 6 }, { machines: 3, owners: 2 }, { machines: 4, owners: 1 }],
    by_dims, by_bucket, logs, trend, counters,
  };
}

export function trail(machine: string, day: string): Trail {
  const steps = [];
  let h = 8 * 3600 + (machine.charCodeAt(2) % 40) * 60;
  // O receptor manda a tela num campo à parte do evento.
  const flow = ["app.visivel", "tela.ver:lista", "chat.opened:chat", "send", "session.queue", "session.answer", "send", "search",
    "login.concluido", "tela.ver:sessions", "browser_open", "browser", "chat.opened:chat", "send", "app.oculto"];
  for (let r = 0; r < 4; r++) for (const step of flow) {
    const [event, screen = null] = step.split(":");
    h += int(4, 600);
    const t = new Date(h * 1000).toISOString().slice(11, 19);
    const level = event === "browser" && r === 1 ? "error" : screen === "sessions" && r === 2 ? "warn" : "ok";
    steps.push({ t, event, level, screen,
      count: event === "session.queue" ? int(2, 9) : 1 });
  }
  return { machine, day, partial: day === dayOf(0), steps };
}

export function bump() {
  const day = dayOf(0);
  add(day, "message_sent", { provider: pick(["claude", "codex", "pi"]), surface: "terminal", sent_by: pick(senders) }, int(1, 3), 2);
  daily[daily.length - 1].machines += rnd() > 0.7 ? 1 : 0;
}

// Retrato do Connect: contas com máquinas e aparelhos, e as tentativas de entrada dos últimos 30 dias.
const isoAgo = (min: number) => new Date(Date.now() - min * 60000).toISOString().slice(0, 19) + "Z";
export function connect(limits: ReadonlyMap<string, number | null>): ConnectOverview {
  const dev = (name: string, status: "approved" | "pending", createdMin: number, city: string | null = "Uberlândia, MG", usedMin = 5) =>
    ({ name, status, created_at: isoAgo(createdMin), approved_at: status === "approved" ? isoAgo(createdMin - 30) : null,
      last_used: isoAgo(usedMin), city, test: name.startsWith("sdk_") });
  const pc = (name: string, seenMin: number | null, status: "approved" | "pending" | null = "approved", createdMin = 60 * 24 * 40, city: string | null = "Uberlândia, MG") =>
    ({ name, created_at: isoAgo(createdMin), last_seen: seenMin === null ? null : isoAgo(seenMin), online: seenMin !== null && seenMin < 1.5, status, city });
  const accounts = [
    { name: "jeffersonfelizardo", active: true, created_at: isoAgo(60 * 24 * 52), last_session: isoAgo(14), has_password: true, email_confirmed: true, google_linked_at: isoAgo(60 * 5),
      machines: [pc("notebook", 0.2), pc("desktop", 0.5), pc("vps", 60 * 26)], devices: [dev("iPhone de Jefferson", "approved", 60 * 24 * 30), dev("Pixel 9", "approved", 60 * 24 * 12, "São Paulo, SP", 60 * 50),
        dev("sdk_gphone64_x86_64", "approved", 60 * 3, "Uberlândia, MG", 53), dev("iPad", "pending", 40, null, 40)] },
    { name: "marina", active: true, created_at: isoAgo(60 * 24 * 21), last_session: isoAgo(60 * 3), has_password: true,
      machines: [pc("mac-mini", 0.8)], devices: [dev("iPhone 17", "approved", 60 * 24 * 20)] },
    { name: "rafaeldev", active: true, created_at: isoAgo(60 * 24 * 9), last_session: isoAgo(60 * 24 * 2), has_password: true, email_confirmed: true, last_email_login: isoAgo(60 * 24 * 2),
      machines: [pc("workstation", 60 * 5), pc("notebook-trabalho", null, "pending", 60 * 2)], devices: [dev("Galaxy S26", "approved", 60 * 24 * 8)] },
    { name: "clinica-sul", active: true, created_at: isoAgo(60 * 24 * 4), last_session: isoAgo(60 * 20), email_confirmed: true, google_linked_at: isoAgo(60 * 24 * 4),
      machines: [pc("recepcao", 0.3)], devices: [] },
    { name: "teste123", active: false, created_at: isoAgo(60 * 24 * 28), last_session: null, has_password: true, machines: [], devices: [] },
    { name: "beatriz", active: true, created_at: isoAgo(60 * 3), last_session: isoAgo(60 * 3), email_confirmed: true, google_linked_at: isoAgo(60 * 3), machines: [], devices: [] },
  ].map(a => ({ ...a, machine_limit: limits.has(a.name) ? limits.get(a.name)! : 3 }));
  const events: ConnectEvent[] = [];
  const e = (min: number, kind: string, name: string, outcome: string, ip: string) => events.push({ at: isoAgo(min), kind, name, ip, outcome, city: ip.startsWith("100.") ? null : "Uberlândia, MG" });
  // Uma rajada de senha errada contra uma conta, que termina bloqueada.
  for (let i = 0; i < 9; i++) e(22 + i * 2, "login", "marina", "wrong_password", "177.84.12.9");
  e(20, "login", "marina", "rate_limited", "177.84.12.9");
  e(60 * 3, "login", "marina", "ok", "189.40.71.3");
  e(14, "login", "jeffersonfelizardo", "ok", "100.64.12.4");
  e(15, "lookup", "jeffersonfelizardo", "account", "100.64.12.4");
  e(60 * 3, "login_google", "beatriz", "created", "201.17.98.40");
  e(60 * 5, "link_google", "jeffersonfelizardo", "ok", "100.64.12.4");
  e(60 * 6, "login_code", "<email>", "sent", "187.9.140.2");
  e(60 * 6 - 1, "login_email", "<email>", "denied", "187.9.140.2");
  e(60 * 7, "login_google", "<email>", "cancelled", "45.229.3.18");
  e(60 * 3 + 4, "signup", "marina", "taken", "201.17.98.40");
  e(60 * 3 + 6, "lookup", "beatrz", "none", "201.17.98.40");
  e(60 * 5, "lookup", "<guest>", "guest", "45.229.3.18");
  e(60 * 9, "login", "teste123", "inactive", "131.0.22.7");
  e(60 * 11, "login", "rafael", "no_account", "187.9.140.2");
  e(60 * 11 - 1, "login", "rafaeldev", "ok", "187.9.140.2");
  e(60 * 30, "login", "clinica-sul", "error", "152.250.3.61");
  e(60 * 30 - 2, "login", "clinica-sul", "ok", "152.250.3.61");
  e(60 * 40, "lookup", "<invalid>", "invalid", "8.8.4.4");
  for (let i = 0; i < 60; i++) {
    const [kind, name, outcome] = pick([["login", "jeffersonfelizardo", "ok"], ["lookup", "marina", "account"], ["login", "rafaeldev", "ok"], ["login", "clinica-sul", "ok"],
      ["lookup", "<guest>", "guest"], ["login", "rafaeldev", "wrong_password"], ["lookup", "jefferson", "none"]]);
    e(60 * 24 + i * 600 + int(0, 300), kind, name, outcome, "1" + int(10, 99) + "." + int(0, 255) + "." + int(0, 255) + "." + int(1, 254));
  }
  events.sort((a, b) => b.at.localeCompare(a.at));
  return { accounts, events, events_total: events.length };
}
