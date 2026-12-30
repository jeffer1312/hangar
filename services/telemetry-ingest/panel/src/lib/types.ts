// Formato de /panel/data (store::summary) e /panel/trail (store::trail) do receptor.
export type Dims = Record<string, string>;
export type Level = "error" | "warn";

export interface FailureRecord {
  level: Level;
  event: string;
  codigo: string | null;
  etapa: string | null;
  erro_tipo: string | null;
  action: string | null;
  count: number;
  machines: number;
  versions: string[];
  os: string[];
  first: string;
  last: string;
  sample_at: string | null;
  fields: Record<string, unknown> | null;
  trail: string[] | null;
  daily: { day: string; count: number }[];
  // Da amostra; receptor antigo não manda, pacote antigo vem vazio.
  trail_last?: string[] | null;
  ctx_first?: Record<string, string> | null;
  ctx_last?: Record<string, string> | null;
  after?: string | null;
  capped?: boolean;
  batch?: SampleBatch | null;
  // Versão da máquina na última ocorrência; receptor antigo não manda.
  last_version?: string | null;
}

// O lote de onde veio a amostra: binário, instalação, relógio e ambiente da máquina.
export interface SampleBatch {
  version: string;
  commit: string;
  install: string | null;
  os: string;
  clock_skew_s: number | null;
  machine: Record<string, string> | null;
}

export interface LogLine {
  level: Level;
  target: string;
  message: string;
  count: number;
  machines: number;
  first_day: string;
  last_day: string;
  versions: string[];
}

export interface TrailDay {
  machine: string;
  label: string;
  day: string;
  os: string;
  version: string;
  steps: number;
  problems: number;
}

// Versões publicadas por canal (`latest`, `beta`), lidas pelo receptor nos releases do GitHub.
export interface Release { version: string; os: string; at: string }
export interface Published { channels: Record<string, Release[]>; error: string | null }
// O último pacote de cada máquina no período.
// `install` "checkout" é cópia do repositório; pacote antigo manda null.
export interface MachineLast { label: string; os: string; version: string; channel: string; install: string | null; last: string }

export interface Summary {
  records: FailureRecord[];
  records_total: number;
  // Vezes de todas as falhas, antes do corte da lista; receptor antigo não manda.
  records_count_total?: number;
  transitions: { from: string; to: string; count: number; machines: number }[];
  transitions_total: number;
  trail_days: TrailDay[];
  trail_days_total: number;
  refusals?: { declined: number; revoked: number };
  days: number;
  active: { machines_7d: number; machines_30d: number; owners_7d: number; owners_30d: number };
  period: { batches: number; machines: number; owners?: number; partial_batches: number };
  daily: { day: string; machines: number }[];
  env: { key: string; value: string; machines: number }[];
  machine_env?: { key: string; value: string; machines: number }[];
  per_owner: { machines: number; owners: number }[];
  // Receptor antigo não manda.
  machines?: MachineLast[];
  published?: Published;
  by_dims: { event: string; dims: Dims; count: number; machines: number }[];
  by_bucket: { event: string; bucket: string; count: number; machines: number }[];
  // Faixas das medidas do bloco Velocidade com o sistema do pacote; receptor antigo não manda.
  speed?: { event: string; dims: Dims; bucket: string; os: string; count: number; machines: number }[];
  logs: LogLine[];
  trend: { day: string; event: string; dims: Dims; count: number }[];
  counters: { event: string; dims: Dims; bucket: string | null; count: number; machines: number }[];
}

// Formato de /panel/connect: o retrato do Hangar Connect, lido do serviço dele, nunca da telemetria. Horários em ISO UTC.
// Os campos opcionais: Connect antigo não manda.
export interface ConnectMachine { name: string; created_at: string; last_seen: string | null; online: boolean; status: "approved" | "pending" | null; city?: string | null }
export interface ConnectDevice { name: string; status: "approved" | "pending"; created_at: string; approved_at: string | null; last_used?: string | null; city?: string | null; test?: boolean }
export interface ConnectAccount { name: string; active: boolean; created_at: string; last_session: string | null; machines: ConnectMachine[]; devices: ConnectDevice[];
  /** Nulo: sem limite. */ machine_limit?: number | null; has_password?: boolean; email_confirmed?: boolean; google_linked_at?: string | null; apple_linked_at?: string | null; last_email_login?: string | null }
// `name` é o nome digitado; `<guest>` e `<invalid>` quando não tinha forma de nome de conta, `<email>` quando o Connect só viu um e-mail e não o guarda.
export interface ConnectEvent { at: string; kind: string; name: string; ip: string; outcome: string; city?: string | null }
export interface ConnectOverview { accounts: ConnectAccount[]; events: ConnectEvent[]; events_total: number }

export interface TrailStep {
  t: string;
  event: string;
  level: "ok" | "warn" | "error" | string;
  screen: string | null;
  count: number;
}

export interface Trail {
  machine: string;
  day: string;
  partial: boolean;
  steps: TrailStep[];
}
