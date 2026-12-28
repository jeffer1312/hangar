// O bloco Velocidade: as faixas de cada medida viram "normalmente" (mediana) e "9 em 10" (p90), nunca um número exato.
// Sem import de runtime: o teste roda direto no node.
export type SpeedRow = { event: string; dims: Record<string, string>; bucket: string; os: string; count: number; machines: number };
export type Verdict = "ok" | "warn" | "bad" | "few";
export type System = "all" | "windows" | "linux" | "macos";

// Pelo limite de cima. As faixas de 2, 5 e 20 s só dividem as antigas: o lote antigo põe 1–3 s inteiro em lt3s, e o
// acumulado até cada limite antigo continua certo nas duas épocas.
export const SPEED_BUCKETS = ["lt100ms", "lt300ms", "lt1s", "lt2s", "lt3s", "lt5s", "lt10s", "lt20s", "lt30s", "ge30s"];
const UPPER = ["100 ms", "300 ms", "1 s", "2 s", "3 s", "5 s", "10 s", "20 s", "30 s"];
// Menos que isto de medidas e não há padrão: a mediana de 3 vezes não diz nada.
export const FEW = 5;
// Linha sem a dimensão: veio de versão que ainda não a mandava.
export const OLD = "_old";
// Listas com ordem natural (etapas na ordem em que acontecem, áudio do mais curto ao mais longo); valor novo vai para o fim.
const STEP_ORDER = ["account", "worktree", "validate", "trust_folder", "prepare_command", "create_terminal", "clear_previous", "agent_up", "ready_wait",
  "listen", "update_steps", "harness", "prepare_sessions", "restore", "other"];
const COUNT_ORDER = ["0", "1", "2-3", "4-9", "ge10"];
const ORDER: Record<string, string[]> = { step: STEP_ORDER, audio: ["lt5s", "lt15s", "lt30s", "lt1m", "lt2m", "ge2m", "unknown"],
  effort: ["default", "none", "minimal", "low", "medium", "high", "xhigh", "max", "other"], history: ["0", "lt50", "lt200", "lt500", "ge500"],
  servers: COUNT_ORDER, chats_closed: COUNT_ORDER, uptime: ["lt1m", "lt10m", "lt1h", "lt1d", "ge1d"],
  app_mem: ["lt300m", "lt600m", "lt1g", "lt1_5g", "lt2g", "ge2g"], freeze: ["lt50ms", "lt100ms", "lt300ms", "lt700ms", "lt2s", "ge2s"], cache: ["warm", "cold"], worktree: ["false", "true"], machine: ["calm", "busy", "low_mem", "no_cpu", "not_sent"] };

// O estado da máquina que mediu, pelas faixas do retrato da falha (`load` por núcleo, `cpu` no Windows, `mem_free` em %).
// Memória quase cheia pesa mais que processador ocupado; sem leitura do processador não dá para dizer que estava folgada.
// Sem nenhuma das três: o app do celular e a PWA não mandam; dos outros, é versão que ainda não mandava.
const UNSENT_CLIENTS = ["ios", "android", "pwa"];
export const UNTOLD = [OLD, "not_sent"];
export function machineOf(d: Record<string, string>): string {
  const { load, cpu, mem_free: mem } = d;
  if (!load && !cpu && !mem) return UNSENT_CLIENTS.includes(d.client) ? "not_sent" : OLD;
  if (mem === "lt5" || mem === "lt10") return "low_mem";
  if (load === "lt2" || load === "ge2" || cpu === "ge80") return "busy";
  return load || cpu ? "calm" : "no_cpu";
}

interface Def {
  event: string; ok: string; warn: string;
  // Um cartão por agente + com/sem terminal.
  split?: boolean;
  keep?: (dims: Record<string, string>) => boolean;
  // Dimensões das listas do cartão ("os" é o sistema do pacote).
  lines: string[];
  // Medida das etapas (dimensão `step`) e a da entrega pelo Hangar, casadas pelo mesmo agente + terminal.
  steps?: string; ack?: string;
  // Dimensão cujo valor diz por que a medida ficou fora (`keep`): a contagem aparece no cartão.
  skipped?: string;
}
// Até `ok` é Rápido, até `warn` é Pode melhorar; depois, Lento. Medido pela faixa da mediana.
const DEFS: Def[] = [
  { event: "session_ready", ok: "lt1s", warn: "lt10s", split: true, keep: d => d.opened_by === "person", lines: ["prewarm", "worktree", "model", "machine"], steps: "session_open_step" },
  { event: "first_reply", ok: "lt3s", warn: "lt10s", split: true, lines: ["model", "effort", "machine"], ack: "send_ack" },
  { event: "session_first_send", ok: "lt3s", warn: "lt30s", split: true, lines: ["os", "machine"] },
  { event: "app_ready", ok: "lt1s", warn: "lt3s", lines: ["client", "route", "servers", "machine"] },
  { event: "chat_open", ok: "lt1s", warn: "lt3s", lines: ["client", "route", "cache", "history", "machine"] },
  { event: "list_return", ok: "lt300ms", warn: "lt1s", lines: ["client", "freeze", "app_mem", "uptime", "chats_closed"] },
  { event: "server_startup", ok: "lt3s", warn: "lt10s", lines: ["os", "machine"], steps: "server_startup_step" },
  // Cancelado ou com erro não é velocidade; lote antigo vem sem `status`.
  { event: "dictation", ok: "lt3s", warn: "lt10s", keep: d => !d.status || d.status === "ok", skipped: "status", lines: ["provider", "audio", "route", "machine"] },
];
// Tudo o que o bloco desenha, para as outras seções não repetirem.
export const SPEED_EVENTS = DEFS.flatMap(d => [d.event, d.steps, d.ack].filter((e): e is string => !!e));

const index = (bucket: string) => SPEED_BUCKETS.indexOf(bucket);
export const bucketPhrase = (i: number) => (i >= UPPER.length ? "30 s ou mais" : "menos de " + UPPER[i]);

function quantile(buckets: number[], q: number) {
  const total = buckets.reduce((s, n) => s + n, 0);
  let seen = 0;
  for (let i = 0; i < buckets.length; i++) { seen += buckets[i]; if (seen >= q * total) return i; }
  return buckets.length - 1;
}

export interface Dist { total: number; buckets: number[]; level: number; usually: string; nine: string; few: boolean }
function dist(rows: SpeedRow[]): Dist {
  const buckets = SPEED_BUCKETS.map(() => 0);
  for (const r of rows) buckets[index(r.bucket)] += r.count;
  const total = buckets.reduce((s, n) => s + n, 0), level = quantile(buckets, 0.5);
  return { total, buckets, level, usually: bucketPhrase(level), nine: bucketPhrase(quantile(buckets, 0.9)), few: total < FEW };
}

export interface SpeedLine extends Dist { key: string }
export interface LineBlock { by: string; lines: SpeedLine[] }
export interface SpeedCard extends Dist {
  id: string; event: string; provider: string | null; surface: string | null; machines: number; verdict: Verdict;
  blocks: LineBlock[]; ack: Dist | null;
  // Só as medidas com a máquina folgada; `null` quando nenhuma medida do cartão disse o estado da máquina.
  calm: Dist | null;
  // Medidas fora da mediana, pelo valor da dimensão `skipped` (ditado cancelado ou com erro).
  skipped: { key: string; count: number }[];
}
export interface SpeedFamily { event: string; split: boolean; hasAck: boolean; cards: SpeedCard[] }

const dimOf = (r: SpeedRow, by: string) => (by === "os" ? r.os : by === "machine" ? machineOf(r.dims ?? {}) : r.dims?.[by] ?? OLD);

function lines(rows: SpeedRow[], by: string): SpeedLine[] {
  const groups = new Map<string, SpeedRow[]>();
  for (const r of rows) { const k = dimOf(r, by); (groups.get(k) ?? groups.set(k, []).get(k)!).push(r); }
  const order = ORDER[by];
  const rank = (k: string) => (k === OLD ? 1000 : order ? (order.indexOf(k) + 1 || order.length + 1) : 0);
  return [...groups].map(([key, g]) => ({ key, ...dist(g) })).sort((a, b) => rank(a.key) - rank(b.key) || b.total - a.total);
}

export function speedFamilies(rows: SpeedRow[], system: System): SpeedFamily[] {
  const valid = rows.filter(r => index(r.bucket) >= 0 && (system === "all" || r.os === system));
  return DEFS.map(def => {
    const part = (r: SpeedRow) => (def.split ? dimOf(r, "provider") + "|" + dimOf(r, "surface") : "");
    const of = (event: string) => valid.filter(r => r.event === event);
    const parts = new Map<string, SpeedRow[]>(), out = new Map<string, Map<string, number>>();
    for (const r of of(def.event)) {
      if (def.keep && !def.keep(r.dims ?? {})) {
        if (!def.skipped) continue;
        const m = out.get(part(r)) ?? out.set(part(r), new Map()).get(part(r))!, k = dimOf(r, def.skipped);
        m.set(k, (m.get(k) ?? 0) + r.count);
        continue;
      }
      (parts.get(part(r)) ?? parts.set(part(r), []).get(part(r))!).push(r);
    }
    // ponytail: etapa ou entrega sem a medida principal do mesmo agente + terminal não ganha cartão.
    const cards = [...new Set([...parts.keys(), ...out.keys()])].map((id): SpeedCard => {
      const mine = parts.get(id) ?? [];
      const same = (event?: string) => (event ? of(event).filter(r => part(r) === id) : []);
      const d = dist(mine);
      const blocks = def.lines.map(by => ({ by, lines: lines(mine, by) }));
      // As etapas levam `opened_by` como a medida principal: abertura de agente não entra no cartão da pessoa.
      if (def.steps) blocks.push({ by: "step", lines: lines(same(def.steps).filter(r => !def.keep || def.keep(r.dims ?? {})), "step") });
      const ack = same(def.ack);
      const told = mine.filter(r => !UNTOLD.includes(dimOf(r, "machine")));
      const [provider, surface] = def.split ? id.split("|") : [null, null];
      const verdict: Verdict = d.few ? "few" : d.level <= index(def.ok) ? "ok" : d.level <= index(def.warn) ? "warn" : "bad";
      // Máquinas por (combinação, faixa, sistema) não somam sem contar a mesma de novo: fica a maior.
      const machines = mine.reduce((m, r) => Math.max(m, r.machines), 0);
      return { id: def.event + ":" + id, event: def.event, provider, surface, ...d, machines, verdict,
        // Uma linha só repete o cartão; as etapas valem mesmo sozinhas.
        blocks: blocks.filter(b => (b.by === "step" ? b.lines.length > 0 : b.lines.length > 1)), ack: ack.length ? dist(ack) : null,
        calm: told.length ? dist(told.filter(r => dimOf(r, "machine") === "calm")) : null,
        skipped: [...(out.get(id) ?? [])].map(([key, count]) => ({ key, count })).sort((a, b) => b.count - a.count) };
    }).sort((a, b) => b.total - a.total);
    return { event: def.event, split: !!def.split, hasAck: !!def.ack, cards };
  });
}
