import { useState, type ReactNode } from "react";
import { AnimatePresence, motion } from "motion/react";
import { Bot, Check, ChevronRight, DoorOpen, MessageSquare, Mic, Plus, Server, Smartphone, TriangleAlert, X, type LucideIcon } from "lucide-react";
import { Block, Empty, Group, QueryScope, Section, useQ, matches, type Mood } from "@/components/kit";
import { Columns } from "@/components/charts";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { AgentLogo } from "@/lib/agents";
import { quantileBucket, type Derived } from "@/lib/derive";
import { has, lowerFirst } from "@/lib/failure";
import { fmt, pct0, quantity } from "@/lib/format";
import { BUCKET_LABEL, MODEL_LABEL, VALUES } from "@/lib/labels";
import { section, sectionText } from "@/lib/sections";
import { OLD, SPEED_BUCKETS, SPEED_EVENTS, speedFamilies, type Dist, type SpeedCard, type SpeedFamily, type SpeedLine, type System, type Verdict } from "@/lib/speed";
import type { Summary } from "@/lib/types";
import { cn } from "@/lib/utils";

const said = (id: string) => ({ title: section(id).name, explain: section(id).explain });
const TEXT: Record<string, { title: string; explain: string; icon: LucideIcon; unit: [string, string]; tech: string }> = {
  session_ready: { ...said("speed-new"),
    icon: Plus, unit: ["abertura", "aberturas"], tech: "opened_by=person" },
  first_reply: { ...said("speed-reply"),
    icon: MessageSquare, unit: ["mensagem", "mensagens"], tech: "send_ack" },
  session_first_send: { ...said("speed-agent"),
    icon: Bot, unit: ["abertura", "aberturas"], tech: "provider · surface" },
  app_ready: { title: "Abrir o app", explain: "Do app começar a abrir até a lista de sessões aparecer.",
    icon: Smartphone, unit: ["abertura", "aberturas"], tech: "client · route · servers" },
  chat_open: { title: "Entrar numa conversa que já existe", explain: "Do toque na conversa até ela aparecer desenhada.",
    icon: DoorOpen, unit: ["vez", "vezes"], tech: "client · route · cache · history" },
  list_return: { title: "Voltar para a lista", explain: "No celular, do toque em voltar até a lista de sessões aparecer.",
    icon: Smartphone, unit: ["volta", "voltas"], tech: "client · freeze · app_mem · uptime · chats_closed" },
  server_startup: { title: "Ligar o Hangar", explain: "Do servidor começar a subir até responder.",
    icon: Server, unit: ["subida", "subidas"], tech: "server_startup_step" },
  dictation: { title: "Ditado", explain: "Do fim da fala até o texto ficar pronto. Só os ditados que deram certo.",
    icon: Mic, unit: ["ditado", "ditados"], tech: "status=ok · provider · audio · route" },
};
const BLOCK: Record<string, string> = { os: "Por sistema", prewarm: "Reserva pré-aquecida", model: "Por modelo", client: "Por app",
  route: "Por caminho até o servidor", provider: "Por serviço de transcrição", audio: "Por duração do áudio", worktree: "Em worktree",
  effort: "Por esforço", cache: "Conversa já no aparelho", history: "Por tamanho da conversa", servers: "Por servidores no app",
  "dictation:route": "Por onde ditou", freeze: "Por congelamento da tela", app_mem: "Por memória do app", uptime: "Por tempo de app aberto",
  chats_closed: "Por conversas fechadas", machine: "Pelo estado da máquina que mediu" };
// Rótulo curto do seletor quando o cartão tem mais de uma divisão.
const PICK: Record<string, string> = { os: "Sistema", prewarm: "Pré-aquecida", worktree: "Worktree", model: "Modelo", effort: "Esforço", client: "App",
  route: "Caminho", "dictation:route": "Origem", cache: "Cache", history: "Tamanho", servers: "Servidores", provider: "Serviço", audio: "Áudio",
  machine: "Máquina", freeze: "Congelou", app_mem: "Memória", uptime: "Aberto há", chats_closed: "Fechadas" };
const SKIPPED: Record<string, [string, string]> = { cancelled: ["cancelado", "cancelados"], error: ["com erro", "com erro"], warning: ["com aviso", "com aviso"] };
const STEP_BLOCK: Record<string, string> = { session_ready: "Etapas da abertura · quanto cada uma leva", server_startup: "Etapas da subida · desde o servidor começar" };
const VERDICT: Record<Exclude<Verdict, "few">, { label: string; icon: LucideIcon; className: string }> = {
  ok: { label: "Rápido", icon: Check, className: "bg-ok/14 text-ok" },
  warn: { label: "Dá para melhorar", icon: TriangleAlert, className: "bg-warn/14 text-warn" },
  bad: { label: "Lento", icon: X, className: "bg-destructive/14 text-destructive" },
};
// Da faixa mais rápida (verde) à mais lenta (vermelho), uma cor por faixa de SPEED_BUCKETS.
const SHADES = ["#2f9e5c", "#4cc777", "#8fd9a6", "#cfe08a", "#e8c35a", "#ffab2e", "#ff9a45", "#ff8a5c", "#ff7a5f", "#ff6b61"];
const SYSTEMS: [System, string][] = [["all", "Todos"], ["windows", "Windows"], ["linux", "Linux"], ["macos", "macOS"]];
const OS: Record<string, string> = { windows: "Windows", linux: "Linux", macos: "macOS", other: "Outro" };
const CLIENT: Record<string, string> = { native: "Desktop", ios: "iPhone", android: "Android", pwa: "Navegador", other: "Outro" };
const LINE_VALUES: Record<string, Record<string, string>> = {
  os: OS, client: CLIENT, route: VALUES.route, model: MODEL_LABEL,
  freeze: VALUES.freeze, app_mem: VALUES.app_mem, uptime: VALUES.uptime, chats_closed: VALUES.chats_closed,
  prewarm: { true: "pré-aquecida", false: "sem pré-aquecimento" },
  worktree: { true: "em worktree", false: "sem worktree" },
  effort: { default: "padrão", none: "sem esforço", minimal: "mínimo", low: "baixo", medium: "médio", high: "alto", xhigh: "muito alto", max: "máximo", other: "outro" },
  cache: { warm: "já estava no aparelho", cold: "veio do servidor", other: "outro" },
  machine: { calm: "máquina folgada", busy: "processador ocupado", low_mem: "memória quase cheia", no_cpu: "processador não medido", not_sent: "o app não manda" },
  history: { "0": "vazia", lt50: "menos de 50 itens", lt200: "50 a 200 itens", lt500: "200 a 500 itens", ge500: "500 itens ou mais" },
  servers: { "0": "nenhum", "1": "1 servidor", "2-3": "2 a 3 servidores", "4-9": "4 a 9 servidores", ge10: "10 ou mais servidores" },
  provider: { openai: "OpenAI", groq: "Groq", elevenlabs: "ElevenLabs", whisper_cpp: "whisper.cpp (local)", other: "outro serviço" },
  audio: { lt5s: "menos de 5 s", lt15s: "5 a 15 s", lt30s: "15 a 30 s", lt1m: "30 s a 1 min", lt2m: "1 a 2 min", ge2m: "2 min ou mais", unknown: "duração desconhecida" },
  step: { account: "Escolher a conta", worktree: "Criar a worktree", validate: "Conferir o pedido", trust_folder: "Confiar na pasta",
    prepare_command: "Montar o comando", create_terminal: "Criar o terminal", clear_previous: "Limpar estado anterior", agent_up: "Ligar no agente",
    ready_wait: "Esperar ficar pronto", listen: "Abrir a porta", update_steps: "Passos da atualização", harness: "Preparar os agentes",
    prepare_sessions: "Preparar as sessões", restore: "Restaurar as sessões", other: "Outra etapa" },
};
const OLD_LABEL = "sem detalhe (versão antiga)";
const OLD_SHORT = "versão antiga";
const lineName = (by: string, key: string) => (key === OLD ? OLD_SHORT : has(LINE_VALUES[by] ?? {}, key) ? LINE_VALUES[by][key] : key);
const fewText = (n: number) => "poucos dados (" + fmt.format(n) + ")";

function Bar({ dist, unit }: { dist: Dist; unit: [string, string] }) {
  return (
    <div>
      <div role="img" aria-label={"Distribuição: " + SPEED_BUCKETS.map((b, j) => b + " " + dist.buckets[j]).join(", ")}
        className={cn("speed-bar flex h-2.5 gap-0.5 overflow-hidden rounded-[5px]", dist.few && "opacity-45")}>
        {dist.buckets.map((n, j) => n ? <i key={j} className="block h-full" style={{ flex: n / dist.total, background: SHADES[j] }}
          title={BUCKET_LABEL[SPEED_BUCKETS[j]] + ": " + quantity(n, unit[0], unit[1]) + " · " + pct0.format(n / dist.total)} /> : null)}
      </div>
    </div>
  );
}

function Lines({ title, by, lines, unit, head }: { title: string; by: string; lines: SpeedLine[]; unit: [string, string]; head?: ReactNode }) {
  return (
    <div className="flex flex-col gap-2">
      {head}
      <p className="text-[13px] text-muted-foreground">{title} · normalmente</p>
      {lines.slice(0, 10).map(line => {
        const name = lineName(by, line.key);
        return (
          <div key={line.key} title={(line.key === OLD ? OLD_LABEL : name) + " · " + quantity(line.total, unit[0], unit[1]) + (line.few ? "" : " · 9 em 10: " + line.nine)}
            className={cn("grid grid-cols-[minmax(0,1.7fr)_minmax(28px,0.8fr)_auto] items-center gap-2.5 text-[14px]", line.few && "opacity-55")}>
            <span className={cn("truncate", line.key === OLD ? "text-faint" : "text-muted-foreground")}>{name}</span>
            <span className="h-1.5 overflow-hidden rounded-[3px] bg-white/5">
              <i className="block h-full rounded-[3px]" style={{ width: ((line.level + 1) / SPEED_BUCKETS.length) * 100 + "%", background: line.few ? "var(--faint)" : SHADES[line.level] }} />
            </span>
            <span className={cn("whitespace-nowrap tabular", line.few && "text-[13px] text-faint")}>{line.few ? fewText(line.total) : line.usually}</span>
          </div>
        );
      })}
    </div>
  );
}


const nameOf = (card: SpeedCard) => [card.provider === OLD ? "Agente não informado" : VALUES.provider[card.provider ?? ""] ?? card.provider ?? "",
  card.surface === OLD ? "terminal não informado" : VALUES.surface[card.surface ?? ""] ?? card.surface ?? ""];

// Uma linha por agente, todas na mesma escala; a linha aberta traz as divisões e as etapas.
function Row({ family, card, open, onToggle, searching }: { family: SpeedFamily; card: SpeedCard; open: boolean; onToggle: () => void; searching: boolean }) {
  const t = TEXT[card.event];
  const [pick, setPick] = useState<string | null>(null);
  const dims = card.blocks.filter(b => b.by !== "step"), steps = card.blocks.filter(b => b.by === "step");
  const chosen = dims.find(b => b.by === pick) ?? dims[0];
  const blockTitle = (by: string) => (by === "step" ? STEP_BLOCK[card.event] : BLOCK[card.event + ":" + by] ?? BLOCK[by] ?? by);
  const [agent, surface] = nameOf(card);
  const v = card.verdict === "few" ? null : VERDICT[card.verdict];
  const panel = "sp-" + card.id.replace(/[^\w-]/g, "_");
  const picker = dims.length > 1 ? (
    <ToggleGroup type="single" variant="outline" size="sm" className="flex-wrap justify-start" value={chosen.by} onValueChange={x => x && setPick(x)} aria-label="Dividir por">
      {dims.map(b => <ToggleGroupItem key={b.by} value={b.by} className="h-9 px-2.5 text-[13.5px] sm:h-7">{PICK[card.event + ":" + b.by] ?? PICK[b.by] ?? b.by}</ToggleGroupItem>)}
    </ToggleGroup>
  ) : null;
  return (
    <li data-block data-hits={searching ? 1 : undefined} className="border-b last:border-b-0">
      <button type="button" onClick={onToggle} aria-expanded={open} aria-controls={panel}
        className="grid w-full grid-cols-[20px_minmax(0,1fr)_auto_16px] items-center gap-x-3 gap-y-2.5 px-4 py-3.5 text-left transition-colors hover:bg-accent/40 sm:px-5 md:grid-cols-[20px_190px_minmax(0,1fr)_270px_16px]">
        {family.split ? <AgentLogo provider={card.provider ?? ""} size={18} /> : <t.icon className="size-[18px] text-(--hue)" strokeWidth={1.75} />}
        <span className="min-w-0 text-[14.5px] font-medium leading-snug">{family.split ? agent : t.title}{family.split ? <span className="block text-[13.5px] font-normal text-muted-foreground">{surface}</span> : null}</span>
        <span className="flex items-center justify-end gap-2.5 md:order-1">
          {v ? <span className={cn("inline-flex items-center gap-1 rounded-full px-2 py-0.5 text-[13px] font-medium max-sm:px-1", v.className)}><v.icon className="size-3.5" strokeWidth={2} /><span className="max-sm:sr-only">{v.label}</span></span> : null}
          <span className={cn("whitespace-nowrap text-right tabular", v ? "text-[16px] font-semibold" : "text-[13.5px] text-faint")}>{!card.total ? "sem medidas" : card.few ? fewText(card.total) : card.usually}</span>
        </span>
        <ChevronRight className={cn("size-4 text-faint transition-transform duration-200 md:order-2", open && "rotate-90")} />
        <span className="col-span-3 col-start-2 md:col-span-1 md:col-start-auto">{card.total && !card.few ? <Bar dist={card} unit={t.unit} /> : null}</span>
      </button>
      <AnimatePresence initial={false}>
        {open ? (
          <motion.div id={panel} key="d" initial={{ height: 0, opacity: 0 }} animate={{ height: "auto", opacity: 1 }} exit={{ height: 0, opacity: 0 }}
            transition={{ duration: 0.22, ease: [0.23, 1, 0.32, 1] }} className="overflow-hidden">
            <div className="space-y-4 px-4 pb-5 sm:px-5 md:pl-[52px]">
              {family.split ? null : <p className="text-[14px] text-muted-foreground">{t.explain}</p>}
              <dl className="flex flex-wrap gap-x-10 gap-y-3 text-[14px]">
                {card.total && !card.few ? <Fact name="Em 9 de cada 10 vezes">{card.nine}</Fact> : null}
                {family.hasAck ? <Fact name="Só a entrega do Hangar">{!card.ack ? OLD_LABEL : card.ack.few ? fewText(card.ack.total) : card.ack.usually + ", 9 em 10: " + card.ack.nine}</Fact> : null}
                {card.calm && card.calm.total > 0 && card.calm.total < card.total ? <Fact name="Com a máquina folgada">{card.calm.few ? fewText(card.calm.total) : card.calm.usually + ", 9 em 10: " + card.calm.nine}</Fact> : null}
                <Fact name="Medidas">{quantity(card.total, t.unit[0], t.unit[1])}{card.skipped.length ? ", fora da conta: " + card.skipped.map(x => fmt.format(x.count) + " " + (SKIPPED[x.key]?.[x.count === 1 ? 0 : 1] ?? x.key)).join(", ") : ""}</Fact>
              </dl>
              <div className="grid gap-x-10 gap-y-5 md:grid-cols-2">
                {chosen ? <Lines title={blockTitle(chosen.by)} by={chosen.by} lines={chosen.lines} unit={t.unit} head={picker} /> : null}
                {steps.map(b => <Lines key={b.by} title={blockTitle(b.by)} by={b.by} lines={b.lines} unit={t.unit} />)}
              </div>
              <p className="font-mono text-[12px] text-faint">{card.event}, {t.tech}</p>
            </div>
          </motion.div>
        ) : null}
      </AnimatePresence>
    </li>
  );
}
const Fact = ({ name, children }: { name: string; children: ReactNode }) => <div><dt className="text-[13.5px] text-muted-foreground">{name}</dt><dd className="font-medium">{children}</dd></div>;

export const momentText = (c: SpeedCard) => lowerFirst(TEXT[c.event].title) + (c.provider ? " no " + nameOf(c).join(" ") : "");
const RANK: Record<Verdict, number> = { bad: 0, warn: 1, ok: 2, few: 3 };
export const slowFirst = (a: SpeedCard, b: SpeedCard) => RANK[a.verdict] - RANK[b.verdict] || b.level - a.level;
const byTime = (a: SpeedCard, b: SpeedCard) => Number(a.few) - Number(b.few) || b.level - a.level || RANK[a.verdict] - RANK[b.verdict];
function Rows({ families, searching }: { families: SpeedFamily[]; searching: boolean }) {
  const all = families.flatMap(f => (f.split ? f.cards : f.cards.slice(0, 1)).map(card => ({ family: f, card }))).sort((a, b) => byTime(a.card, b.card));
  const worst = all[0]?.card.id;
  // A mais lenta já vem aberta: é a que se veio procurar.
  const [toggled, setToggled] = useState<Record<string, boolean>>({});
  const isOpen = (id: string) => toggled[id] ?? id === worst;
  return (
    <div className="overflow-hidden rounded-xl border bg-card">
      <p className="flex flex-wrap items-center gap-x-4 gap-y-1 border-b px-4 py-3 text-[13.5px] text-muted-foreground sm:px-5">
        <span className="mr-auto font-medium text-foreground">Tempo normal, da mais lenta para a mais rápida</span><Legend />
      </p>
      <ul>{all.map(x => <Row key={x.card.id} {...x} searching={searching} open={isOpen(x.card.id)} onToggle={() => setToggled(s => ({ ...s, [x.card.id]: !isOpen(x.card.id) }))} />)}</ul>
    </div>
  );
}
const Legend = () => <>{([["até 1 s", "#4cc777"], ["1 a 10 s", "#ffab2e"], ["mais de 10 s", "#ff6b61"]] as const).map(([name, color]) => <span key={name} className="inline-flex items-center gap-1.5"><i className="size-2 rounded-[2px]" style={{ background: color }} />{name}</span>)}</>;

function Title({ event }: { event: string }) {
  const t = TEXT[event];
  return (
    <div className="flex items-start gap-2.5">
      <span className="grid size-8 shrink-0 place-items-center rounded-[9px] bg-[color-mix(in_srgb,var(--hue)_16%,transparent)] text-(--hue)">
        <t.icon className="size-[18px]" strokeWidth={1.9} />
      </span>
      <div className="min-w-0">
        <h3 className="text-[16px] font-semibold leading-snug text-balance">{t.title}</h3>
        <p className="text-[14px] text-muted-foreground text-pretty">{t.explain}</p>
      </div>
    </div>
  );
}

const SHORT: Record<string, string> = { lt100ms: "<0,1s", lt300ms: "<0,3s", lt1s: "<1s", lt2s: "<2s", lt3s: "<3s", lt5s: "<5s", lt10s: "<10s", lt20s: "<20s", lt30s: "<30s", ge30s: "30s+" };

const PAGE_EVENTS: Record<string, string[]> = { "speed-new": ["session_ready"], "speed-reply": ["first_reply"], "speed-agent": ["session_first_send"],
  "speed-app": ["app_ready", "chat_open", "list_return", "server_startup", "dictation"], "speed-other": [] };
const pageOf = (event: string) => Object.keys(PAGE_EVENTS).find(p => PAGE_EVENTS[p].includes(event)) ?? "speed";
const CELL: Record<Verdict, string> = { ok: "bg-ok/16 text-ok", warn: "bg-warn/16 text-warn", bad: "bg-destructive/20 text-destructive", few: "bg-muted/60 text-faint" };
const HEAD: Record<string, string> = { session_ready: "Conversa nova", first_reply: "1ª resposta", session_first_send: "Outro agente", chat_open: "Entrar numa conversa" };
const brief = (c: SpeedCard) => (c.few ? "poucos" : { lt100ms: "até 0,1 s", ge30s: "30 s ou +", lt300ms: "até 0,3 s" }[SPEED_BUCKETS[c.level]] ?? "até " + SPEED_BUCKETS[c.level].replace("lt", "").replace("s", " s"));

// Agente na linha, momento na coluna: o lento salta pela cor e pelo ícone.
function Grid({ families }: { families: SpeedFamily[] }) {
  const id = (c: SpeedCard) => c.provider + "|" + c.surface;
  const rows = [...new Map(families.flatMap(f => f.cards).map(c => [id(c), c])).values()];
  const count = (c: SpeedCard) => families.reduce((n, f) => n + (f.cards.find(x => id(x) === id(c))?.total ?? 0), 0);
  rows.sort((a, b) => count(b) - count(a));
  return (
    <Block title="Cada agente, em cada momento" explain="Tempo de metade das vezes. Toque num tempo para ver a divisão dele.">
      <div>
        <table className="w-full table-fixed border-separate border-spacing-1 text-[14px] sm:border-spacing-1.5">
          <thead><tr><th className="w-[35%] sm:w-[26%]"><span className="sr-only">Agente</span></th>{families.map(f => <th key={f.event} scope="col" className="px-1 pb-1.5 text-left text-[13.5px] font-medium text-muted-foreground">{HEAD[f.event] ?? TEXT[f.event].title}</th>)}</tr></thead>
          <tbody>
            {rows.map(r => {
              const [agent, surface] = nameOf(r);
              return (
                <tr key={id(r)}>
                  <th scope="row" className="pr-1 text-left font-medium"><span className="flex items-center gap-2 max-sm:gap-1.5"><AgentLogo provider={r.provider ?? ""} size={18} /><span className="min-w-0 leading-tight">{agent}<span className="block text-[12.5px] font-normal text-muted-foreground">{surface}</span></span></span></th>
                  {families.map(f => {
                    const c = f.cards.find(x => id(x) === id(r));
                    if (!c) return <td key={f.event} className="h-12 rounded-lg text-center text-faint"><span className="sr-only">sem dados</span></td>;
                    const Icon = c.verdict === "few" ? null : VERDICT[c.verdict].icon;
                    return (
                      <td key={f.event} className="p-0">
                        <a href={"#s-" + pageOf(f.event)} aria-label={agent + " " + surface + ", " + TEXT[f.event].title + ": " + (c.few ? fewText(c.total) : c.usually + ", " + VERDICT[c.verdict as Exclude<Verdict, "few">].label)}
                          className={cn("flex h-12 items-center gap-1.5 rounded-lg px-2.5 font-medium whitespace-nowrap tabular transition-[filter] hover:brightness-125 max-sm:flex-col max-sm:justify-center max-sm:gap-0.5 max-sm:px-1", CELL[c.verdict])}>
                          {Icon ? <Icon className="size-3.5 shrink-0" strokeWidth={2} /> : null}{brief(c)}
                        </a>
                      </td>
                    );
                  })}
                </tr>
              );
            })}
          </tbody>
        </table>
        <p className="mt-3 flex flex-wrap gap-x-4 gap-y-1 text-[13.5px] text-muted-foreground">
          {(["ok", "warn", "bad"] as const).map(k => { const v = VERDICT[k]; return <span key={k} className="inline-flex items-center gap-1.5"><v.icon className={cn("size-3.5", CELL[k].split(" ")[1])} strokeWidth={2} />{v.label}</span>; })}
        </p>
      </div>
    </Block>
  );
}

function Moments({ families }: { families: SpeedFamily[] }) {
  const split = families.filter(f => f.split && f.cards.length), whole = families.filter(f => !f.split);
  return (
    <>
      <div className="grid grid-cols-2 gap-px overflow-hidden rounded-xl border bg-border xl:grid-cols-4">
        {whole.map(f => {
          const c = f.cards[0], v = c && c.verdict !== "few" ? VERDICT[c.verdict] : null;
          return (
            <a key={f.event} href={"#s-" + pageOf(f.event)} className="flex flex-col bg-card p-4 transition-colors hover:bg-[color-mix(in_srgb,var(--accent)_45%,var(--card))] sm:p-5">
              <span className="text-[14px] text-muted-foreground text-pretty">{HEAD[f.event] ?? TEXT[f.event].title}</span>
              <span className={cn("mt-1 font-semibold leading-tight tracking-[-0.02em] tabular", v ? "text-[26px]" : "text-[16px] text-faint")}>{!c?.total ? "sem dados" : c.few ? "poucos dados" : brief(c)}</span>
              {v ? <span className={cn("mt-1 inline-flex items-center gap-1 text-[13.5px] font-medium", CELL[c.verdict].split(" ")[1])}><v.icon className="size-3.5" strokeWidth={2} />{v.label}</span> : null}
            </a>
          );
        })}
      </div>
      {split.length ? <Grid families={split} /> : null}
    </>
  );
}

export function Speed({ data, d, page }: { data: Summary; d: Derived; page: string | null }) {
  const s = section(page ?? "speed");
  const [system, setSystem] = useState<System>("all");
  const outer = useQ();
  const q = matches(outer, sectionText(s)) ? "" : outer;
  const wanted = page ? PAGE_EVENTS[page] : null;
  const families = speedFamilies(data.speed ?? [], system).filter(f => !wanted || wanted.includes(f.event)).filter(f => !q || matches(q, TEXT[f.event].title + " " + TEXT[f.event].explain + " " + f.event + " " + sectionText(section(pageOf(f.event)))));
  const others = page && page !== "speed-other" ? [] : d.speed.filter(c => !SPEED_EVENTS.includes(c.event));
  if (q && !families.length && !others.length) return null;
  const split = families.filter(f => f.split), whole = families.filter(f => !f.split);
  const nothing = families.every(f => !f.cards.length);
  const timed = families.flatMap(f => f.cards).filter(c => !c.few && c.total);
  // O sinal vem do pior veredito; as frases de tempo, do mais demorado: cada momento tem o próprio limite.
  const worst = [...timed].sort(slowFirst)[0], slowest = [...timed].sort(byTime)[0];
  const judged = families.flatMap(f => f.cards).filter(c => c.verdict !== "few"), quick = judged.filter(c => c.verdict === "ok").length;
  const mood = !worst ? undefined : (worst.verdict as Mood);
  const lead = !worst ? undefined : worst.verdict === "ok" ? <><b>Sim, tudo rápido.</b> {page === "speed" ? "Todos os momentos medidos estão bons." : <>O mais demorado leva <b>{slowest.usually}</b>.</>}</>
    : page === "speed" ? <><b>{!quick ? "Ainda não." : worst.verdict === "bad" ? "Nem sempre." : "Quase sempre."}</b> {quick ? fmt.format(quick) + " de " + quantity(judged.length, "momento está rápido", "momentos estão rápidos") : "Nenhum momento medido está rápido"}. O mais lento: {momentText(slowest)}, normalmente <b>{slowest.usually}</b>.</>
    : <>{judged.length > 1 ? "O mais lento é " : "Hoje: "}<b>{slowest.provider ? nameOf(slowest).join(" ") : lowerFirst(TEXT[slowest.event].title)}</b>, que normalmente leva <b>{slowest.usually}</b>.</>;
  return (
    <Section id={s.id} lead={page && page !== "speed-other" ? lead : undefined} mood={page && page !== "speed-other" ? mood : undefined}>
      {page === "speed-other" ? null : <ToggleGroup type="single" variant="outline" size="sm" className="flex-wrap justify-start" value={system} onValueChange={v => v && setSystem(v as System)} aria-label="Sistema">
        {SYSTEMS.map(([value, label]) => <ToggleGroupItem key={value} value={value} className="h-11 px-3 sm:h-8">{value === "all" ? <span>Todos<span className="max-sm:hidden">&nbsp;os sistemas</span></span> : label}</ToggleGroupItem>)}
      </ToggleGroup>}
      {nothing && families.length ? (
        <Empty>{system === "all" ? "Ainda sem medidas de velocidade no período." : "Nenhuma medida de velocidade do " + OS[system] + " no período."}</Empty>
      ) : page === "speed" ? <Moments families={families} /> : (
        <>
          {split.map(f => (
            <div key={f.event} className="space-y-3">
              {page ? null : <Title event={f.event} />}
              {f.cards.length ? (
                <Rows families={[f]} searching={!!outer} />
              ) : <Empty>Ainda sem dados desta versão.</Empty>}
            </div>
          ))}
          {whole.some(f => f.cards.length) ? (
            <Rows families={whole.filter(f => f.cards.length)} searching={!!outer} />
          ) : null}
        </>
      )}
      {page === "speed-other" && !others.length ? <Empty>Nenhum outro tempo medido no período.</Empty> : null}
      {others.length ? (
        <QueryScope value={matches(q, sectionText(section("speed-other"))) ? "" : q}><Group title={page ? "Cada duração" : "Outros tempos"}>
          {others.map(c => {
            const median = quantileBucket(new Map(c.bars.map(b => [b.key, b.value])), 0.5);
            return (
              <Block key={c.event} title={c.title} explain={c.explain} items={c.bars} text={b => b.label}>
                {() => (
                  <>
                    <p className="text-[14.5px] font-medium text-pretty">{c.sentence}</p>
                    <Columns rows={c.bars.map(b => ({ key: b.key, label: b.label, value: b.value }))} color={s.hue} highlight={median}
                      unit={["vez", "vezes"]} tick={k => SHORT[k] ?? k} height={140} />
                    <p className="text-[13px] text-muted-foreground">{quantity(c.total, "medida", "medidas")} no período · todos os sistemas.</p>
                  </>
                )}
              </Block>
            );
          })}
        </Group></QueryScope>
      ) : null}
      <p className="sr-only">{fmt.format(families.reduce((n, f) => n + f.cards.reduce((m, c) => m + c.total, 0), 0))} medidas no bloco.</p>
    </Section>
  );
}
