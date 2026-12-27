import { Bug, Check, Cloud, Globe, Key, Link, List, MessageCircle, Monitor, Pencil, Plus, RefreshCw, Reply, Search, Send, Smartphone, Square, SquareArrowOutUpRight,
  SquareTerminal, Users, Wrench, X, Zap, FileText, FilePen, type LucideIcon } from "lucide-react";
import { useState } from "react";
import { BarList, Block, Empty, Num, Section, useQ } from "@/components/kit";
import { DailyArea, StackedDays } from "@/components/charts";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { AGENT_COLOR, AgentLogo, agentName, type AgentKey } from "@/lib/agents";
import type { MessageSource } from "@/lib/messageSources";
import { TOKEN_BAND_LABEL, TOKEN_BANDS, TOKEN_KIND_LABEL, TOKEN_KINDS } from "@/lib/responses";
import { byFailRate, failNote, failRate } from "@/lib/compare";
import { effortColor, effortLabel, effortRank, type Derived } from "@/lib/derive";
import { lowerFirst } from "@/lib/failure";
import { fmt, fullDay, pct0, quantity, upper } from "@/lib/format";
import { AGENTS, EVENTS, FEATURE_ICON, MODEL_LABEL, TOOLS, VALUES, type IconName } from "@/lib/labels";
import { section } from "@/lib/sections";
import { cn } from "@/lib/utils";

const ICONS: Record<IconName, LucideIcon> = { search: Search, send: Send, reply: Reply, square: Square, link: Link, list: List, bug: Bug, pencil: Pencil,
  key: Key, x: X, globe: Globe, users: Users, refresh: RefreshCw, terminal: SquareTerminal, plus: Plus, external: SquareArrowOutUpRight, filePen: FilePen,
  file: FileText, check: Check, chat: MessageCircle, wrench: Wrench, zap: Zap };
const Ico = ({ name }: { name: IconName }) => { const I = ICONS[name] ?? Zap; return <I className="size-4" strokeWidth={1.75} />; };

const SOURCE_COLOR: Record<MessageSource, string> = { person: "#45c2a8", hangar: "#8b93f0", agent: "#e8b45a", unknown: "#958d92" };

type View = "agent" | "source" | "turns";
const VIEWS: [View, string][] = [["agent", "Por agente"], ["source", "Por quem enviou"], ["turns", "Respostas"]];

// Lista e gráfico da mesma divisão: a linha destacada é sempre uma série do gráfico ao lado.
function Messages({ d, source }: { d: Derived; source?: boolean }) {
  const [pinned, setPinned] = useState<string | null>(null);
  const [hover, setHover] = useState<string | null>(null);
  const focus = hover ?? pinned, sources = d.messageSources.map(i => i.key);
  const sum = d.agents.reduce((n, k) => n + (d.agentTotals[k] ?? 0), 0);
  const list = source
    ? d.messageSources.map(i => ({ key: i.key as string, name: VALUES.sent_by[i.key], color: SOURCE_COLOR[i.key], n: i.count, of: d.messages, icon: <i className="size-2.5 rounded-full" style={{ background: SOURCE_COLOR[i.key] }} /> }))
    : rankedAgents(d).map(k => ({ key: k as string, name: agentName(k), color: AGENT_COLOR[k], n: d.agentTotals[k] ?? 0, of: sum, icon: <AgentLogo provider={k} size={18} /> }));
  const max = Math.max(1, ...list.map(r => r.n));
  return (
        <Block title={source ? "Mensagens por quem enviou" : "Mensagens por agente"} explain={source ? EVENTS.message_sent[2] : "Cada cor é um agente; a altura é o total do dia. Toque num agente para destacá-lo."}
          items={list} text={r => r.name + " " + r.key}>
          {found => (
            <div className="grid gap-x-10 gap-y-5 lg:grid-cols-[minmax(0,1.7fr)_minmax(0,1fr)]">
              {source ? <table className="sr-only">
          <caption>Mensagens por origem e dia</caption>
          <thead>
            <tr>
              <th scope="col">Data (UTC)</th>
              <th scope="col">Total</th>
              {sources.map(key => <th key={key} scope="col">{VALUES.sent_by[key]}</th>)}
            </tr>
          </thead>
          <tbody>
            {d.sourceDays.map(row => (
              <tr key={row.day}>
                <th scope="row">{fullDay(row.day)}</th>
                <td>{fmt.format(row.total)}</td>
                {sources.map(key => <td key={key}>{fmt.format(row[key] ?? 0)}</td>)}
              </tr>
            ))}
          </tbody>
        </table> : null}
              {source
                ? <StackedDays rows={d.sourceDays} keys={sources} color={k => SOURCE_COLOR[k]} name={k => VALUES.sent_by[k]} focus={focus as MessageSource | null} height={300} />
                : <StackedDays rows={d.agentDays} keys={d.agents} color={k => AGENT_COLOR[k]} name={agentName} focus={focus as AgentKey | null} height={300} />}
              <ul className="self-center">
                {found.map(r => (
                  <li key={r.key}>
                    <button type="button" aria-pressed={pinned === r.key} onClick={() => setPinned(p => (p === r.key ? null : r.key))} onMouseEnter={() => setHover(r.key)} onMouseLeave={() => setHover(null)}
                      aria-label={r.name + ": " + fmt.format(r.n) + " mensagens, " + pct0.format(r.n / r.of) + ". Destacar no gráfico"}
                      className={cn("grid min-h-11 w-full grid-cols-[20px_minmax(0,1fr)_auto_40px] items-center gap-x-3 rounded-lg px-2 py-1.5 text-left text-[14px] transition-colors hover:bg-accent/50", pinned === r.key && "bg-accent/70")}>
                      <span className="grid place-items-center">{r.icon}</span>
                      <span className="font-medium">{r.name}</span>
                      <Num value={r.n} className="text-right text-muted-foreground" />
                      <b className="text-right font-medium tabular">{pct0.format(r.n / r.of)}</b>
                      <span className="col-span-3 col-start-2 h-1.5 overflow-hidden rounded-full bg-muted"><i className="grow-x block h-full rounded-full" style={{ width: (r.n / max) * 100 + "%", background: r.color }} /></span>
                    </button>
                  </li>
                ))}
              </ul>
              {source && d.legacyMessages > 0 ? (
                <p className="text-[13.5px] text-muted-foreground lg:col-span-2">
                  Em “Sem classificação”, {quantity(d.legacyMessages, "envio veio", "envios vieram")} de versões que não informavam a origem. Evite comparar períodos com versões diferentes.
                </p>
              ) : null}
            </div>
          )}
        </Block>
  );
}
const rankedAgents = (d: Derived) => [...d.agents].sort((x, y) => (d.agentTotals[y] ?? 0) - (d.agentTotals[x] ?? 0));

export function Agents({ d }: { d: Derived }) {
  const s = section("agents");
  const [picked, setView] = useState<View>("agent");
  const q = useQ();
  const ranked = rankedAgents(d), sum = ranked.reduce((n, k) => n + (d.agentTotals[k] ?? 0), 0);
  // Mensagem de antes do período pode ter a resposta dentro dele.
  const answered = d.turnsDaily.some(r => r.value);
  // Receptor antigo não separa por agente: sobra a divisão por origem.
  const view = !d.messages ? "turns" : picked === "agent" && !sum ? "source" : picked;
  const person = d.messageSources.find(i => i.key === "person");
  if (!d.messages && !answered) return <Section id={s.id}><Block title="Mensagens enviadas"><Empty>Nenhuma mensagem enviada no período.</Empty></Block></Section>;
  const turns = (
        <Block title="Respostas do agente por dia" explain={EVENTS.turn_finished[2]}>
          <DailyArea rows={d.turnsDaily} unit={["resposta", "respostas"]} color={s.hue} label="Respostas do agente por dia" height={300} />
        </Block>
  );
  return (
    <Section id={s.id}
      lead={!d.messages ? "Nenhuma mensagem enviada no período, só respostas a mensagens de antes dele." : <><b>{quantity(d.messages, "mensagem enviada", "mensagens enviadas")}</b>.{sum ? <> {agentName(ranked[0])} recebeu <b>{pct0.format((d.agentTotals[ranked[0]] ?? 0) / sum)}</b>.</> : null}{person && !d.messageSources.some(i => i.key === "unknown" && i.count) ? <> {pct0.format(person.share)} foram escritas pelo dono.</> : null}</>}>
      {q ? <>{sum ? <Messages d={d} /> : null}{d.messages ? <Messages d={d} source /> : null}{turns}</> : (
        <>
          <ToggleGroup type="single" variant="outline" size="sm" value={view} onValueChange={v => v && setView(v as View)} aria-label="Dividir as mensagens">
            {VIEWS.map(([v, name]) => <ToggleGroupItem key={v} value={v} disabled={v === "agent" ? !sum : v === "source" && !d.messages} className="h-10 px-3 text-[14px] sm:h-8">{name}</ToggleGroupItem>)}
          </ToggleGroup>
          {view === "turns" ? turns : <Messages key={view} d={d} source={view === "source"} />}
        </>
      )}
    </Section>
  );
}

export function Top({ d }: { d: Derived }) {
  const s = section("top");
  const fItems = d.features.map(([key, value]) => ({ key, value, text: (VALUES.feature[key] ?? key) + " " + key,
    label: VALUES.feature[key] ? upper(VALUES.feature[key]) : key, icon: <Ico name={FEATURE_ICON[key] ?? "zap"} /> }));
  const tItems = d.tools.map(([key, t]) => ({ key, value: t.value, text: (TOOLS[key]?.[0] ?? key) + " " + key,
    label: TOOLS[key]?.[0] ?? key, icon: <Ico name={TOOLS[key]?.[1] ?? "wrench"} />, bad: t.failed || undefined, note: failNote(t) }));
  const worst = d.tools.filter(([, t]) => failRate(t)).sort((x, y) => byFailRate(x[1], y[1]))[0];
  const fTotal = fItems.reduce((n, i) => n + i.value, 0), tTotal = tItems.reduce((n, i) => n + i.value, 0);
  return (
    <Section id={s.id}
      lead={fItems.length ? <><b>{fItems[0].label}</b> é o recurso mais usado do app.{worst ? <> Entre as ferramentas, <b>{TOOLS[worst[0]]?.[0] ?? worst[0]}</b> é a que mais falha: {fmt.format(worst[1].failed)} de {quantity(worst[1].value, "chamada", "chamadas")}.</> : null}</> : undefined}>
      <div className="grid gap-4 lg:grid-cols-2">
        <Block title="O que as pessoas mais usam" explain="Ações que deram certo no app." items={fItems} text={i => i.text}>
          {shown => shown.length ? <BarList items={shown} total={fTotal} limit={10} /> : <Empty>Nenhum recurso usado no período.</Empty>}
        </Block>
        <Block title="O que os agentes mais usam" explain="Ferramentas do Hangar que os agentes chamaram; em vermelho, a parte que falhou." items={tItems} text={i => i.text}>
          {shown => shown.length ? <BarList items={shown} total={tTotal} limit={10} unit={["chamada", "chamadas"]} /> : <Empty>Nenhuma ferramenta chamada no período.</Empty>}
        </Block>
      </div>
    </Section>
  );
}

export function Events({ d }: { d: Derived }) {
  const s = section("events");
  return (
    <Section id={s.id}>
      {!d.usage.length ? <Block title={s.name}><Empty>Nenhum outro evento no período.</Empty></Block> : (
        <div className="grid gap-4 md:grid-cols-2 xl:grid-cols-3">
          {d.usage.map(c => (
            <Block key={c.event} title={c.title} explain={c.explain} items={c.bars} text={b => b.label}>
              {shown => <BarList items={shown} limit={5} />}
            </Block>
          ))}
        </div>
      )}
    </Section>
  );
}

const TOP_MODELS = 8;
const PENDING = "Ainda sem dado: chega quando as máquinas atualizarem para a versão que mede cada resposta.";

const ENDS = [["completed", "concluiu", "var(--ok)"], ["interrupted", "a pessoa parou", "var(--faint)"], ["failed", "falhou", "var(--destructive)"]] as const;

export function Effort({ d }: { d: Derived }) {
  const s = section("effort");
  const rows = d.models.map(m => ({ ...m, name: MODEL_LABEL[m.model] ?? m.model,
    efforts: [...m.efforts].sort((x, y) => effortRank(x[0]) - effortRank(y[0])),
    most: [...m.efforts].sort((x, y) => y[1] - x[1])[0][0] }));
  const text = (m: (typeof rows)[number]) => [m.name, m.model, m.provider, ...m.efforts.map(([e]) => effortLabel(e))].join(" ");
  const turns = d.turnModels, turnTotal = turns.reduce((n, m) => n + m.total, 0), opened = rows.reduce((n, m) => n + m.total, 0);
  return (
    <Section id={s.id}
      lead={rows.length ? <><b>{rows[0].name}</b> abre {pct0.format(rows[0].total / opened)} das sessões, mais vezes no esforço <b>{effortLabel(rows[0].most)}</b>.</> : undefined}>
      <Block title="Sessões abertas por modelo" explain="Cada faixa da barra é um nível de esforço, do mais leve ao maior." items={rows} text={text}>
        {shown => {
          if (!shown.length) return <Empty>Nenhuma sessão aberta no período.</Empty>;
          const top = shown.slice(0, TOP_MODELS), max = top[0].total;
          const used = [...new Set(top.flatMap(m => m.efforts.map(([e]) => e)))].sort((x, y) => effortRank(x) - effortRank(y));
          return (
            <div className="space-y-4">
              <div className="flex flex-wrap gap-x-4 gap-y-1.5 text-[13px] text-muted-foreground">
                {used.map(e => <span key={e} className="flex items-center gap-1.5"><i className="size-2.5 rounded-[3px]" style={{ background: effortColor(e) }} />{effortLabel(e)}</span>)}
              </div>
              <ul className="space-y-1">
                {top.map(m => (
                  <li key={m.provider + m.model} className="grid min-h-10 grid-cols-[minmax(0,1fr)_auto] items-center gap-x-4 gap-y-1.5 sm:grid-cols-[200px_minmax(0,1fr)_128px]">
                    <span className="flex min-w-0 items-center gap-2" title={(AGENTS[m.provider] ?? m.provider) + " · " + m.name}>
                      <AgentLogo provider={m.provider} size={16} /><b className="truncate text-[14px] font-medium">{m.name}</b>
                    </span>
                    <span className="col-span-2 row-start-2 flex h-3 overflow-hidden rounded-full sm:col-span-1 sm:row-start-1 sm:col-start-2" style={{ width: Math.max(4, (m.total / max) * 100) + "%" }}>
                      {m.efforts.map(([e, n], i) => (
                        <i key={e} className="grow-x h-full" title={m.name + " · " + effortLabel(e) + ": " + quantity(n, "sessão", "sessões") + " (" + pct0.format(n / m.total) + ")"}
                          style={{ flex: n, background: effortColor(e), marginLeft: i ? 2 : 0 }} />
                      ))}
                    </span>
                    <span className="text-right text-[13px] text-muted-foreground sm:col-start-3">
                      <Num value={m.total} className="block text-[14px] font-medium text-foreground" />mais: {effortLabel(m.most)}
                    </span>
                  </li>
                ))}
              </ul>
              {shown.length > TOP_MODELS ? <p className="text-[13px] text-muted-foreground">Mais {quantity(shown.length - TOP_MODELS, "modelo", "modelos")} em Dados brutos</p> : null}
            </div>
          );
        }}
      </Block>
      <Block title="Cada resposta" explain="Modelo com versão de cada resposta do agente, o esforço mais usado e quantos tokens ela gasta normalmente, no tipo de token que mais pesa."
        items={turns} text={m => [m.model, MODEL_LABEL[m.model] ?? "", m.provider, AGENTS[m.provider] ?? "", ...[...m.efforts.keys()].map(effortLabel)].join(" ")}>
        {shown => shown.length ? (
          <ul className="divide-y">
            {shown.slice(0, TOP_MODELS).map(m => {
              const [effort] = [...m.efforts].sort((x, y) => y[1] - x[1])[0];
              const cost = d.tokens.find(r => r.provider === m.provider && r.model === m.model);
              const kind = cost ? TOKEN_KINDS.filter(k => cost.typical[k]).sort((x, y) => TOKEN_BANDS.indexOf(cost.typical[y]!) - TOKEN_BANDS.indexOf(cost.typical[x]!))[0] : undefined;
              return (
                <li key={m.provider + m.model} className="grid grid-cols-[20px_minmax(0,1fr)_40px] items-center gap-x-3 gap-y-1 py-2.5 text-[14px] sm:grid-cols-[20px_160px_minmax(0,1fr)_40px_110px_170px]">
                  <AgentLogo provider={m.provider} size={18} />
                  <span className="truncate font-medium">{MODEL_LABEL[m.model] ?? m.model}</span>
                  <span className="hidden h-1.5 overflow-hidden rounded-full bg-muted sm:block"><i className="grow-x block h-full rounded-full bg-(--hue)" style={{ width: Math.max(2, (m.total / shown[0].total) * 100) + "%" }} /></span>
                  <b className="text-right font-medium tabular">{pct0.format(m.total / turnTotal)}</b>
                  <span className="col-span-2 col-start-2 text-muted-foreground sm:col-span-1 sm:col-start-auto">esforço {effortLabel(effort)}<span className="sm:hidden">{cost && kind ? ", " + TOKEN_BAND_LABEL[cost.typical[kind]!] + " de " + TOKEN_KIND_LABEL[kind] : ""}</span></span>
                  <span className="hidden text-right text-muted-foreground sm:block">{cost && kind ? TOKEN_BAND_LABEL[cost.typical[kind]!] + " de " + TOKEN_KIND_LABEL[kind] : "tokens não medidos"}</span>
                </li>
              );
            })}
          </ul>
        ) : <Empty>{PENDING}</Empty>}
      </Block>
      <Block title="Como as respostas terminaram" explain="Respostas que o agente concluiu, que a pessoa interrompeu e que falharam."
        items={d.outcomes} text={r => [AGENTS[r.provider] ?? "", r.provider, "concluiu parou falhou"].join(" ")}>
        {shown => shown.length ? (
          <div className="space-y-3">
            <div className="flex flex-wrap gap-x-4 gap-y-1 text-[13.5px] text-muted-foreground">
              {ENDS.map(([k, name, color]) => <span key={k} className="flex items-center gap-1.5"><i className="size-2 rounded-[2px]" style={{ background: color }} />{name}</span>)}
            </div>
            <ul className="space-y-1">
              {shown.map(r => (
                <li key={r.provider} className="grid min-h-9 grid-cols-[20px_84px_minmax(0,1fr)_auto] items-center gap-x-3 text-[14px]">
                  <AgentLogo provider={r.provider} size={18} />
                  <span className="truncate font-medium">{AGENTS[r.provider] ?? r.provider}</span>
                  <span className="sr-only">{ENDS.map(([k, name]) => name + " " + pct0.format((r.counts[k] ?? 0) / r.total)).join(", ")}</span>
                  <span className="grow-x flex h-3 gap-0.5 overflow-hidden rounded-full" aria-hidden="true">{ENDS.map(([k, , color]) => r.counts[k] ? <i key={k} className="min-w-[3px]" style={{ flex: r.counts[k], background: color }} /> : null)}</span>
                  <span className="text-right tabular" aria-hidden="true"><b className="font-medium">{pct0.format((r.counts.completed ?? 0) / r.total)}</b>{r.counts.failed ? <span className="ml-3 text-destructive">{pct0.format(r.counts.failed / r.total)}</span> : null}</span>
                </li>
              ))}
            </ul>
          </div>
        ) : <Empty>{PENDING}</Empty>}
      </Block>
    </Section>
  );
}

const DEVICES: [string, string, LucideIcon, string][] = [["native", "App do PC", Monitor, "#8b93f0"], ["ios", "iPhone/iPad", Smartphone, "#45c2a8"],
  ["android", "Android", Smartphone, "#e8a23a"], ["pwa", "Navegador", Globe, "#5aaee8"]];
const SURFACES: [string, string, LucideIcon, string][] = [["terminal", "Com terminal", SquareTerminal, "#d97757"], ["headless", "Sem terminal", Cloud, "#b48cf0"]];

// Um todo dividido em até seis partes: a barra alta mostra a fatia, a legenda embaixo diz o nome e a quantidade.
function Tall({ parts }: { parts: { key: string; name: string; Icon: LucideIcon; color: string; share: number; note: string }[] }) {
  return (
    <div className="space-y-4">
      <div className="grow-x flex h-14 gap-0.5 overflow-hidden rounded-lg" aria-hidden="true">
        {parts.map(p => <span key={p.key} className="grid min-w-1 place-items-center overflow-hidden text-[16px] font-semibold text-[#121013] tabular" style={{ flex: p.share, background: p.color }}>{p.share >= 0.12 ? pct0.format(p.share) : ""}</span>)}
      </div>
      <ul className="grid grid-cols-2 gap-x-6 gap-y-3 md:flex md:flex-wrap md:gap-x-10">
        {parts.map(p => (
          <li key={p.key} className="flex items-start gap-2 text-[14px]">
            <p.Icon className="mt-0.5 size-4 shrink-0" style={{ color: p.color }} strokeWidth={1.75} />
            <span><b className="font-medium">{p.name}</b> {pct0.format(p.share)}<span className="block text-[13.5px] text-muted-foreground tabular">{p.note}</span></span>
          </li>
        ))}
      </ul>
    </div>
  );
}

export function Places({ d }: { d: Derived }) {
  const s = section("places");
  const known = DEVICES.map(x => x[0]);
  const devices = [...DEVICES, ...[...d.minutes.keys()].filter(k => !known.includes(k)).sort()
    .map(k => [k, VALUES.client[k] ?? k, Monitor, "#857c81"] as [string, string, LucideIcon, string])].filter(([k]) => d.minutes.get(k));
  const total = devices.reduce((n, [k]) => n + d.minutes.get(k)!, 0);
  const knownS = SURFACES.map(x => x[0]);
  const kinds = [...SURFACES, ...[...d.surfaces.keys()].filter(k => !knownS.includes(k)).sort().map(k => [k, k, SquareTerminal, "#857c81"] as [string, string, LucideIcon, string])]
    .filter(([k]) => d.surfaces.get(k));
  const sTotal = kinds.reduce((n, [k]) => n + d.surfaces.get(k)!, 0);
  const most = [...devices].sort((a, b) => d.minutes.get(b[0])! - d.minutes.get(a[0])!)[0];
  return (
    <Section id={s.id}
      lead={most ? <><b>{pct0.format(d.minutes.get(most[0])! / total)} do tempo</b> é no {lowerFirst(most[1])}.{d.surfaces.get("terminal") ? <> {pct0.format(d.surfaces.get("terminal")! / sTotal)} das mensagens vão para sessões com terminal.</> : null}</> : undefined}>
      <div className="grid gap-4">
        <Block title="Tempo com o app aberto" explain="Tempo de tela de cada app no período." items={devices} text={([k, label]) => label + " " + k}>
          {shown => shown.length ? <Tall parts={shown.map(([k, name, Icon, color]) => ({ key: k, name, Icon, color, share: d.minutes.get(k)! / total, note: d.minutes.get(k)! < 60 ? quantity(d.minutes.get(k)!, "minuto", "minutos") : quantity(Math.round(d.minutes.get(k)! / 60), "hora", "horas") }))} />
          : <Empty>Nenhum app mandou o tempo de tela no período.</Empty>}
        </Block>
        <Block title="Com ou sem terminal" explain="Mensagens a sessões com terminal (tmux) e sem terminal." items={kinds} text={([, label]) => label}>
          {shown => shown.length ? <Tall parts={shown.map(([k, name, Icon, color]) => ({ key: k, name, Icon, color, share: d.surfaces.get(k)! / sTotal, note: quantity(d.surfaces.get(k)!, "mensagem", "mensagens") }))} />
          : <Empty>Nenhuma mensagem enviada no período.</Empty>}
        </Block>
      </div>
    </Section>
  );
}
