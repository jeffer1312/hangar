// O ambiente do último pacote de cada máquina no período (`machine_env` do /panel/data), em cartões por assunto.
import { AGENTS, CLI_LABEL, CONTEXT_LABEL, INSTALL_LABEL, MACHINE_LABEL, OS_LABEL } from "./labels.ts";

export type EnvRow = { key: string; value: string; machines: number };
export interface EnvBar { key: string; label: string; value: number }
export interface EnvCard { key: string; title: string; explain: string; bars: EnvBar[] }
export interface EnvGroup { title: string; cards: EnvCard[] }

const MUX: Record<string, string> = { tmux: "tmux", psmux: "psmux (Windows)", none: "nenhum", other: "outro" };
const INSTALL: Record<string, string> = { ...INSTALL_LABEL, unknown: "sem informação (versão antiga)" };
const COUNT = CONTEXT_LABEL.accounts[1]!;
// Faixas na ordem delas; o resto vai do mais comum ao menos.
const BANDS: Record<string, string[]> = { cpus: Object.keys(MACHINE_LABEL.cpus[1]!), ram_total: Object.keys(MACHINE_LABEL.ram_total[1]!), accounts: Object.keys(COUNT) };

type Def = { key: string; title: string; explain: string; values: Record<string, string> };
const GROUPS: [string, Def[]][] = [
  ["Sistema e hardware", [
    { key: "os_name", title: "Distribuição e versão do sistema", explain: "A distribuição do Linux ou a versão do Windows.", values: OS_LABEL },
    { key: "cpus", title: MACHINE_LABEL.cpus[0], explain: "Núcleos de processador da máquina.", values: MACHINE_LABEL.cpus[1]! },
    { key: "ram_total", title: MACHINE_LABEL.ram_total[0], explain: "Memória RAM da máquina.", values: MACHINE_LABEL.ram_total[1]! },
  ]],
  ["Instalação e rede", [
    { key: "install", title: "Instalação", explain: "Pacote instalado pelo instalador ou cópia do repositório.", values: INSTALL },
    { key: "mux", title: "Terminal", explain: "O multiplexador que segura as sessões com terminal.", values: MUX },
    { key: "connect", title: MACHINE_LABEL.connect[0], explain: "Máquina ligada ao Hangar Connect.", values: MACHINE_LABEL.connect[1]! },
    { key: "tailscale", title: MACHINE_LABEL.tailscale[0], explain: "Tailscale ligado na máquina.", values: MACHINE_LABEL.tailscale[1]! },
  ]],
];

const say = (values: Record<string, string>, v: string) => (Object.hasOwn(values, v) ? values[v] : v === "other" ? "outro" : v);
function bars(rows: EnvRow[], values: Record<string, string>, order?: string[]): EnvBar[] {
  const rank = (v: string) => (order ? (order.indexOf(v) + 1 || order.length + 1) : 0);
  return [...rows].sort((a, b) => rank(a.value) - rank(b.value) || b.machines - a.machines)
    .map(r => ({ key: r.value, label: say(values, r.value), value: r.machines }));
}

export function envGroups(rows: EnvRow[]): EnvGroup[] {
  const of = (key: string) => rows.filter(r => r.key === key);
  const card = (d: Def): EnvCard => ({ key: d.key, title: d.title, explain: d.explain, bars: bars(of(d.key), d.values, BANDS[d.key]) });
  const groups = GROUPS.map(([title, defs]) => ({ title, cards: defs.map(card) }));
  const agents: EnvCard[] = [{ key: "cli_installed", title: "Agentes instalados",
    explain: "Máquinas com a CLI de cada agente instalada. Uma máquina conta em todos os que tem.", bars: bars(of("cli_installed"), CLI_LABEL) }];
  const providers = [...new Set(rows.filter(r => r.key.startsWith("accounts.")).map(r => r.key.slice(9)))]
    .sort((a, b) => (Object.keys(AGENTS).indexOf(a) + 1 || 99) - (Object.keys(AGENTS).indexOf(b) + 1 || 99) || a.localeCompare(b));
  for (const p of providers) agents.push({ key: "accounts." + p, title: "Contas do " + (Object.hasOwn(AGENTS, p) ? AGENTS[p] : p),
    explain: "Quantas contas do agente cada máquina tem configuradas.", bars: bars(of("accounts." + p), COUNT, BANDS.accounts) });
  groups.push({ title: "Agentes", cards: agents });
  return groups.map(g => ({ ...g, cards: g.cards.filter(c => c.bars.length) })).filter(g => g.cards.length);
}
