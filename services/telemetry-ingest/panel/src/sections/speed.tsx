import { useState, type ReactNode } from "react";
import { Bot, Check, DoorOpen, MessageSquare, Mic, Plus, Server, Smartphone, TriangleAlert, X, type LucideIcon } from "lucide-react";
import { Block, Empty, Group, Section, useQ, matches } from "@/components/kit";
import { Columns } from "@/components/charts";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { AgentLogo } from "@/lib/agents";
import { quantileBucket, type Derived } from "@/lib/derive";
import { has } from "@/lib/failure";
import { fmt, pct0, quantity } from "@/lib/format";
import { BUCKET_LABEL, MODEL_LABEL, VALUES } from "@/lib/labels";
import { section } from "@/lib/sections";
import { OLD, SPEED_BUCKETS, SPEED_EVENTS, speedFamilies, type Dist, type SpeedCard, type SpeedFamily, type SpeedLine, type System, type Verdict } from "@/lib/speed";
import type { Summary } from "@/lib/types";
import { cn } from "@/lib/utils";

const TEXT: Record<string, { title: string; explain: string; icon: LucideIcon; unit: [string, string]; tech: string }> = {
  session_ready: { title: "Abrir uma conversa nova", explain: "Do toque em \"Nova conversa\" até o agente estar pronto para receber a mensagem.",
    icon: Plus, unit: ["abertura", "aberturas"], tech: "opened_by=person" },
  first_reply: { title: "Primeira resposta do agente", explain: "Do envio da mensagem até a resposta começar a aparecer. A entrega é a parte do Hangar; o resto é o modelo pensando.",
    icon: MessageSquare, unit: ["mensagem", "mensagens"], tech: "send_ack" },
  session_first_send: { title: "Um agente abrindo outra sessão", explain: "Do pedido da sessão por outro agente até a primeira mensagem dele chegar nela.",
    icon: Bot, unit: ["abertura", "aberturas"], tech: "provider · surface" },
  app_ready: { title: "Abrir o app", explain: "Do app começar a abrir até a lista de sessões aparecer.",
    icon: Smartphone, unit: ["abertura", "aberturas"], tech: "client · route · servers" },
  chat_open: { title: "Entrar numa conversa que já existe", explain: "Do toque na conversa até ela aparecer desenhada.",
    icon: DoorOpen, unit: ["vez", "vezes"], tech: "client · route · cache · history" },
  server_startup: { title: "Ligar o Hangar", explain: "Do servidor começar a subir até responder.",
    icon: Server, unit: ["subida", "subidas"], tech: "server_startup_step" },
  dictation: { title: "Ditado", explain: "Do fim da fala até o texto ficar pronto. Só os ditados que deram certo.",
    icon: Mic, unit: ["ditado", "ditados"], tech: "status=ok · provider · audio · route" },
};
const BLOCK: Record<string, string> = { os: "Por sistema", prewarm: "Reserva pré-aquecida", model: "Por modelo", client: "Por app",
  route: "Por caminho até o servidor", provider: "Por serviço de transcrição", audio: "Por duração do áudio", worktree: "Em worktree",
  effort: "Por esforço", cache: "Conversa já no aparelho", history: "Por tamanho da conversa", servers: "Por servidores no app",
  "dictation:route": "Por onde ditou", machine: "Pelo estado da máquina que mediu" };
// Rótulo curto do seletor quando o cartão tem mais de uma divisão.
const PICK: Record<string, string> = { os: "Sistema", prewarm: "Pré-aquecida", worktree: "Worktree", model: "Modelo", effort: "Esforço", client: "App",
  route: "Caminho", "dictation:route": "Origem", cache: "Cache", history: "Tamanho", servers: "Servidores", provider: "Serviço", audio: "Áudio",
  machine: "Máquina" };
const SKIPPED: Record<string, [string, string]> = { cancelled: ["cancelado", "cancelados"], error: ["com erro", "com erro"], warning: ["com aviso", "com aviso"] };
const STEP_BLOCK: Record<string, string> = { session_ready: "Etapas da abertura · quanto cada uma leva", server_startup: "Etapas da subida · desde o servidor começar" };
const VERDICT: Record<Exclude<Verdict, "few">, { label: string; icon: LucideIcon; className: string }> = {
  ok: { label: "Rápido", icon: Check, className: "bg-ok/14 text-ok" },
  warn: { label: "Pode melhorar", icon: TriangleAlert, className: "bg-warn/14 text-warn" },
  bad: { label: "Lento", icon: X, className: "bg-destructive/14 text-destructive" },
};
// Da faixa mais rápida (verde) à mais lenta (vermelho), uma cor por faixa de SPEED_BUCKETS.
const SHADES = ["#2f9e5c", "#4cc777", "#8fd9a6", "#cfe08a", "#e8c35a", "#ffab2e", "#ff9a45", "#ff8a5c", "#ff7a5f", "#ff6b61"];
const SYSTEMS: [System, string][] = [["all", "Todos"], ["windows", "Windows"], ["linux", "Linux"], ["macos", "macOS"]];
const OS: Record<string, string> = { windows: "Windows", linux: "Linux", macos: "macOS", other: "Outro" };
const CLIENT: Record<string, string> = { native: "Desktop", ios: "iPhone", android: "Android", pwa: "Navegador", other: "Outro" };
const LINE_VALUES: Record<string, Record<string, string>> = {
  os: OS, client: CLIENT, route: VALUES.route, model: MODEL_LABEL,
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
    <div className="space-y-1.5">
      <div role="img" aria-label={"Distribuição: " + SPEED_BUCKETS.map((b, j) => b + " " + dist.buckets[j]).join(", ")}
        className={cn("speed-bar flex h-2.5 gap-0.5 overflow-hidden rounded-[5px]", dist.few && "opacity-45")}>
        {dist.buckets.map((n, j) => n ? <i key={j} className="block h-full" style={{ flex: n / dist.total, background: SHADES[j] }}
          title={BUCKET_LABEL[SPEED_BUCKETS[j]] + ": " + quantity(n, unit[0], unit[1]) + " · " + pct0.format(n / dist.total)} /> : null)}
      </div>
      <div className="flex flex-wrap gap-x-3 text-[11.5px] text-faint">
        <span><b className="mr-1 inline-block size-2 rounded-[2px] bg-[#4cc777] align-[-1px]" />até 1 s</span>
        <span><b className="mr-1 inline-block size-2 rounded-[2px] bg-[#ffab2e] align-[-1px]" />1 a 10 s</span>
        <span><b className="mr-1 inline-block size-2 rounded-[2px] bg-[#ff6b61] align-[-1px]" />mais de 10 s</span>
      </div>
    </div>
  );
}

function Lines({ title, by, lines, unit, head }: { title: string; by: string; lines: SpeedLine[]; unit: [string, string]; head?: ReactNode }) {
  return (
    <div className="flex flex-col gap-1.5 border-t pt-2.5">
      {head}
      <p className="text-[12px] text-muted-foreground">{title} · normalmente</p>
      {lines.slice(0, 10).map(line => {
        const name = lineName(by, line.key);
        return (
          <div key={line.key} title={(line.key === OLD ? OLD_LABEL : name) + " · " + quantity(line.total, unit[0], unit[1]) + (line.few ? "" : " · 9 em 10: " + line.nine)}
            className={cn("grid grid-cols-[minmax(0,1.7fr)_minmax(28px,0.8fr)_auto] items-center gap-2.5 text-[13px]", line.few && "opacity-55")}>
            <span className={cn("truncate", line.key === OLD ? "text-faint" : "text-muted-foreground")}>{name}</span>
            <span className="h-1.5 overflow-hidden rounded-[3px] bg-white/5">
              <i className="block h-full rounded-[3px]" style={{ width: ((line.level + 1) / SPEED_BUCKETS.length) * 100 + "%", background: line.few ? "var(--faint)" : SHADES[line.level] }} />
            </span>
            <span className={cn("whitespace-nowrap tabular", line.few && "text-[12px] text-faint")}>{line.few ? fewText(line.total) : line.usually}</span>
          </div>
        );
      })}
    </div>
  );
}

function Headline({ card, unit, caption }: { card: SpeedCard; unit: [string, string]; caption?: string }) {
  if (!card.total) return (
    <div>
      {caption ? <p className="text-[12px] text-muted-foreground">{caption}</p> : null}
      <p className="text-[18px] font-semibold text-muted-foreground">Sem medidas válidas</p>
      <p className="text-[13px] text-faint">Nenhuma medida concluída no período.</p>
    </div>
  );
  if (card.few) return (
    <div>
      {caption ? <p className="text-[12px] text-muted-foreground">{caption}</p> : null}
      <p className="text-[18px] font-semibold text-muted-foreground">{upperFirst(fewText(card.total))}</p>
      <p className="text-[13px] text-faint">Ainda sem padrão: {quantity(card.total, unit[0], unit[1])} até agora, {card.usually}.</p>
    </div>
  );
  const v = VERDICT[card.verdict as Exclude<Verdict, "few">];
  return (
    <div>
      {caption ? <p className="text-[12px] text-muted-foreground">{caption}</p> : null}
      <div className="flex flex-wrap items-baseline gap-2.5">
        <span className="text-[26px] font-[650] tracking-[-0.01em] tabular">{card.usually}</span>
        <span className={cn("inline-flex items-center gap-1 rounded-full px-2 py-0.5 text-[12px] font-semibold", v.className)}>
          <v.icon className="size-3.5" strokeWidth={2.2} />{v.label}
        </span>
      </div>
      <p className="text-[13px] text-muted-foreground">Normalmente · 9 em 10: {card.nine} · {quantity(card.total, unit[0], unit[1])}</p>
    </div>
  );
}
const upperFirst = (s: string) => s.charAt(0).toUpperCase() + s.slice(1);

// O mesmo tempo só com a máquina folgada: o que sobra de lentidão é do Hangar, não da máquina.
function Calm({ calm }: { calm: Dist }) {
  return (
    <div className={cn("rounded-lg border border-dashed px-3 py-2 text-[13px]", calm.few && "opacity-55")}>
      <span className="text-muted-foreground">Com a máquina folgada, </span>
      {calm.few ? <span className="text-faint">{fewText(calm.total)}</span>
        : <><b className="font-semibold tabular">{calm.usually}</b><span className="text-faint"> · 9 em 10: {calm.nine}</span></>}
    </div>
  );
}

// A parte do Hangar dentro da primeira resposta.
function Ack({ ack }: { ack: Dist | null }) {
  return (
    <div className={cn("rounded-lg border border-dashed px-3 py-2 text-[13px]", ack?.few && "opacity-55")}>
      <span className="text-muted-foreground">O Hangar entregou em </span>
      {!ack ? <span className="text-faint">{OLD_LABEL}</span> : ack.few ? <span className="text-faint">{fewText(ack.total)}</span>
        : <><b className="font-semibold tabular">{ack.usually}</b><span className="text-faint"> · 9 em 10: {ack.nine}</span></>}
    </div>
  );
}

function Card({ family, card, index, searching }: { family: SpeedFamily; card: SpeedCard; index: number; searching: boolean }) {
  const t = TEXT[card.event];
  const provider = card.provider ?? "";
  const [pick, setPick] = useState<string | null>(null);
  const dims = card.blocks.filter(b => b.by !== "step"), steps = card.blocks.filter(b => b.by === "step");
  const chosen = dims.find(b => b.by === pick) ?? dims[0];
  const blockTitle = (by: string) => (by === "step" ? STEP_BLOCK[card.event] : BLOCK[card.event + ":" + by] ?? BLOCK[by] ?? by);
  const picker = dims.length > 1 ? (
    <ToggleGroup type="single" variant="outline" size="sm" className="flex-wrap justify-start" value={chosen.by} onValueChange={v => v && setPick(v)} aria-label="Dividir por">
      {dims.map(b => <ToggleGroupItem key={b.by} value={b.by} className="h-9 px-2.5 text-[12px] sm:h-7">{PICK[card.event + ":" + b.by] ?? PICK[b.by] ?? b.by}</ToggleGroupItem>)}
    </ToggleGroup>
  ) : null;
  return (
    <div data-block data-hits={searching ? 1 : undefined} className="speed-card flex min-w-0 flex-col gap-3 rounded-xl border bg-card p-4" style={{ "--i": index } as React.CSSProperties}>
      {family.split ? (
        <div className="flex items-center gap-2">
          <AgentLogo provider={provider} size={18} />
          <h4 className="min-w-0 truncate text-[14.5px] font-semibold">
            {provider === OLD ? "agente não informado" : VALUES.provider[provider] ?? provider}
            <span className="font-normal text-muted-foreground"> · {card.surface === OLD ? "terminal não informado" : VALUES.surface[card.surface ?? ""] ?? card.surface}</span>
          </h4>
        </div>
      ) : <Title event={card.event} />}
      <Headline card={card} unit={t.unit} caption={family.hasAck ? "O modelo respondeu em" : undefined} />
      {family.hasAck ? <Ack ack={card.ack} /> : null}
      {card.calm && card.calm.total > 0 && card.calm.total < card.total ? <Calm calm={card.calm} /> : null}
      {card.skipped.length ? (
        <p className="text-[12px] text-faint">Fora da conta: {card.skipped.map(s => fmt.format(s.count) + " " + (SKIPPED[s.key]?.[s.count === 1 ? 0 : 1] ?? s.key)).join(" · ")}.</p>
      ) : null}
      {card.total ? <Bar dist={card} unit={t.unit} /> : null}
      {chosen ? <Lines title={blockTitle(chosen.by)} by={chosen.by} lines={chosen.lines} unit={t.unit} head={picker} /> : null}
      {steps.map(b => <Lines key={b.by} title={blockTitle(b.by)} by={b.by} lines={b.lines} unit={t.unit} />)}
      <div className="mt-auto flex justify-between gap-2 border-t border-dashed pt-2 font-mono text-[11px] text-faint">
        <span>{card.event}</span><span className="truncate">{t.tech}</span>
      </div>
    </div>
  );
}

function Title({ event }: { event: string }) {
  const t = TEXT[event];
  return (
    <div className="flex items-start gap-2.5">
      <span className="grid size-8 shrink-0 place-items-center rounded-[9px] bg-[color-mix(in_srgb,var(--hue)_16%,transparent)] text-(--hue)">
        <t.icon className="size-[18px]" strokeWidth={1.9} />
      </span>
      <div className="min-w-0">
        <h3 className="text-[15px] font-semibold leading-snug text-balance">{t.title}</h3>
        <p className="text-[13px] text-muted-foreground text-pretty">{t.explain}</p>
      </div>
    </div>
  );
}

function EmptyCard({ event, index }: { event: string; index: number }) {
  return (
    <div className="speed-card flex min-w-0 flex-col gap-3 rounded-xl border bg-card p-4" style={{ "--i": index } as React.CSSProperties}>
      <Title event={event} />
      <Empty>Ainda sem dados desta versão.</Empty>
    </div>
  );
}

const GRID = "grid gap-3 [grid-template-columns:repeat(auto-fill,minmax(min(320px,100%),1fr))]";
const SHORT: Record<string, string> = { lt100ms: "<0,1s", lt300ms: "<0,3s", lt1s: "<1s", lt2s: "<2s", lt3s: "<3s", lt5s: "<5s", lt10s: "<10s", lt20s: "<20s", lt30s: "<30s", ge30s: "30s+" };

export function Speed({ data, d }: { data: Summary; d: Derived }) {
  const s = section("speed");
  const [system, setSystem] = useState<System>("all");
  const outer = useQ();
  const q = matches(outer, s.name) ? "" : outer;
  const families = speedFamilies(data.speed ?? [], system).filter(f => !q || matches(q, TEXT[f.event].title + " " + TEXT[f.event].explain + " " + f.event));
  const others = d.speed.filter(c => !SPEED_EVENTS.includes(c.event));
  if (q && !families.length && !others.length) return null;
  const split = families.filter(f => f.split), whole = families.filter(f => !f.split);
  const nothing = families.every(f => !f.cards.length);
  return (
    <Section id={s.id} title={s.name} explain={s.explain} hue={s.hue} icon={s.icon}>
      <ToggleGroup type="single" variant="outline" size="sm" className="flex-wrap justify-start" value={system} onValueChange={v => v && setSystem(v as System)} aria-label="Sistema">
        {SYSTEMS.map(([value, label]) => <ToggleGroupItem key={value} value={value} className="h-11 px-3 sm:h-8">{value === "all" ? <span>Todos<span className="max-sm:hidden">&nbsp;os sistemas</span></span> : label}</ToggleGroupItem>)}
      </ToggleGroup>
      {nothing && families.length ? (
        <Empty>{system === "all" ? "Ainda sem medidas de velocidade no período." : "Nenhuma medida de velocidade do " + OS[system] + " no período."}</Empty>
      ) : (
        <>
          {split.map(f => (
            <div key={f.event} className="space-y-3">
              <Title event={f.event} />
              {f.cards.length ? (
                <div className={GRID}>{f.cards.map((c, i) => <Card key={c.id} family={f} card={c} index={i} searching={!!outer} />)}</div>
              ) : <Empty>Ainda sem dados desta versão.</Empty>}
            </div>
          ))}
          {whole.length ? (
            <div className={GRID}>
              {whole.map((f, i) => f.cards.length ? <Card key={f.event} family={f} card={f.cards[0]} index={i} searching={!!outer} /> : <EmptyCard key={f.event} event={f.event} index={i} />)}
            </div>
          ) : null}
        </>
      )}
      {others.length ? (
        <Group title="Outros tempos">
          {others.map(c => {
            const median = quantileBucket(new Map(c.bars.map(b => [b.key, b.value])), 0.5);
            return (
              <Block key={c.event} title={c.title} explain={c.explain} items={c.bars} text={b => b.label}>
                {() => (
                  <>
                    <p className="text-[13.5px] font-medium text-pretty">{c.sentence}</p>
                    <Columns rows={c.bars.map(b => ({ key: b.key, label: b.label, value: b.value }))} color={s.hue} highlight={median}
                      unit={["vez", "vezes"]} tick={k => SHORT[k] ?? k} height={140} />
                    <p className="text-[12px] text-muted-foreground">{quantity(c.total, "medida", "medidas")} no período · todos os sistemas.</p>
                  </>
                )}
              </Block>
            );
          })}
        </Group>
      ) : null}
      <p className="sr-only">{fmt.format(families.reduce((n, f) => n + f.cards.reduce((m, c) => m + c.total, 0), 0))} medidas no bloco.</p>
    </Section>
  );
}
