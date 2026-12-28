import { useMemo, type ReactNode } from "react";
import { ArrowRight, CalendarX, CircleCheck, Info } from "lucide-react";
import { BarList, Block, Empty, Num, Section } from "@/components/kit";
import { Figures } from "@/components/figures";
import { useConnect, useWider } from "@/lib/api";
import { DailyArea } from "@/components/charts";
import { byFailRate, failRate, periodChange } from "@/lib/compare";
import { connectView, nameLabel, outcome } from "@/lib/connect";
import { derive, recordKey, type Derived } from "@/lib/derive";
import { happened, headline, lowerFirst, splitActive } from "@/lib/failure";
import { fmt, pct0, quantity } from "@/lib/format";
import { TOOLS } from "@/lib/labels";
import { section } from "@/lib/sections";
import { speedFamilies, type SpeedCard } from "@/lib/speed";
import type { ConnectOverview, Summary } from "@/lib/types";
import { comparedVersions } from "@/lib/versions";
import { momentText, slowFirst } from "./speed";

// Abaixo disto a falha de uma ferramenta é ruído.
const TOOL_FAIL_SHARE = 0.05;

type Task = { id: string; now: boolean; title: ReactNode; note: string; act: string };

// O que pede ação, de qualquer página, já em frase: o que houve, com quem e onde ver.
function tasksOf(data: Summary, d: Derived, speed: SpeedCard[], connect: ConnectOverview | undefined): Task[] {
  const view = connect ? connectView(connect, Date.now()) : null, who = view?.groups[0];
  const active = splitActive(data.records).active.filter(r => r.level === "error");
  const v = comparedVersions(data);
  const slow = speed.filter(c => c.verdict === "bad").sort(slowFirst);
  const tools = d.tools.filter(([, t]) => (failRate(t) ?? 0) >= TOOL_FAIL_SHARE).sort((x, y) => byFailRate(x[1], y[1]));
  const logErrors = data.logs.filter(l => l.level === "error").length;
  const [tool, use] = tools[0] ?? [];
  return [
    view?.fails24h ? { id: "connect", now: true, title: <><b>{quantity(view.fails24h, "tentativa", "tentativas")}</b> de entrar no Connect {view.fails24h === 1 ? "falhou" : "falharam"} nas últimas 24 h</>,
      note: who ? "Quem mais aparece: " + nameLabel(who.name) + ", " + lowerFirst(outcome(who.outcome, who.kind)[0]) + ", " + quantity(who.count, "vez", "vezes") + " em 7 dias." : "", act: "Abrir o Connect" } : null,
    active.length ? { id: "problems", now: true, title: <><b>{quantity(active.length, "erro", "erros")}</b> {active.length === 1 ? "continua acontecendo" : "continuam acontecendo"}</>,
      note: "O que atinge mais gente: “" + headline(active[0]) + "”, em " + quantity(active[0].machines, "máquina", "máquinas") + ".", act: "Ver os erros" }
      : !data.records.length && d.failCount ? { id: "problems", now: false, title: <><b>{quantity(d.failCount, "falha", "falhas")}</b> no período</>, note: "Sem o detalhe de quando foi a última.", act: "Ver as falhas" } : null,
    tool && use ? { id: "top", now: false, title: <>{TOOLS[tool]?.[0] ?? tool} falha em <b>{pct0.format(use.failed / use.value)}</b> das vezes</>,
      note: fmt.format(use.failed) + " de " + quantity(use.value, "uso", "usos") + "." + (tools.length > 1 ? " Mais " + quantity(tools.length - 1, "ferramenta falha", "ferramentas falham") + " bastante." : ""), act: "Ver ferramentas" } : null,
    slow.length ? { id: "speed", now: false, title: <><b>Lento:</b> {momentText(slow[0])}</>, note: "Normalmente " + slow[0].usually + "." + (slow.length > 1 ? " Mais " + quantity(slow.length - 1, "momento lento", "momentos lentos") + "." : ""), act: "Ver tempos" } : null,
    v && v.near + v.far ? { id: "machines", now: false, title: <><b>{quantity(v.far || v.near, "máquina", "máquinas")}</b> {v.far ? "bem para trás na versão" : "com versão um pouco atrás"}</>,
      note: v.far ? "3 ou mais versões de atraso." + (v.near ? (v.near === 1 ? " Outra está" : " Outras " + fmt.format(v.near) + " estão") + " quase em dia." : "") : "1 ou 2 versões de atraso.", act: "Ver máquinas" } : null,
    logErrors ? { id: "log", now: false, title: <>O servidor registrou <b>{quantity(logErrors, "erro diferente", "erros diferentes")}</b></>, note: "No período, somando todas as máquinas.", act: "Ver avisos" } : null,
  ].filter(t => t !== null);
}

function Tasks({ title, explain, tasks }: { title: string; explain: string; tasks: Task[] }) {
  return (
    <Block title={title} explain={explain} flush>
      <ul className="border-t">
        {tasks.map(t => {
          const s = section(t.id);
          return (
            <li key={t.id} className="border-b last:border-b-0">
              <a href={"#s-" + t.id} className="flex items-start gap-3.5 px-4 py-4 transition-colors hover:bg-accent/40 active:bg-accent/60 sm:px-5">
                <span className="grid size-9 shrink-0 place-items-center rounded-full" style={{ color: s.hue, background: "color-mix(in srgb, " + s.hue + " 15%, transparent)" }} aria-hidden="true"><s.icon className="size-[18px]" strokeWidth={1.75} /></span>
                <span className="min-w-0 flex-1">
                  <span className="block text-[15px] leading-snug text-pretty [&_b]:font-semibold">{t.title}</span>
                  <span className="mt-0.5 block text-[13px] text-muted-foreground text-pretty">{t.note}</span>
                  <span className="mt-1.5 inline-flex items-center gap-1 text-[14px] font-medium text-primary">{t.act}<ArrowRight className="size-3.5" strokeWidth={2} /></span>
                </span>
              </a>
            </li>
          );
        })}
      </ul>
    </Block>
  );
}

function Good({ items }: { items: ReactNode[] }) {
  return (
    <Block title="Indo bem" explain="O que melhorou ou está dentro do esperado no período.">
      <ul className="space-y-3">
        {items.map((x, i) => <li key={i} className="flex items-start gap-3 text-[14px] text-pretty [&_b]:font-semibold"><CircleCheck className="mt-0.5 size-[18px] shrink-0 text-ok" strokeWidth={1.75} /><span>{x}</span></li>)}
      </ul>
    </Block>
  );
}

const ACCEPT = { send: "#5fb98a", declined: "#d97757", revoked: "#c08a1c" };
function acceptance(data: Summary) {
  const send = data.period.machines || 0, declined = data.refusals?.declined || 0, revoked = data.refusals?.revoked || 0;
  const refused = declined + revoked, total = send + refused;
  return { send, declined, revoked, refused, total, share: total ? send / total : 0 };
}
function Acceptance({ data }: { data: Summary }) {
  const { send, declined, revoked, refused, total, share } = acceptance(data);
  const parts = ([["send", send, ["enviou", "enviam"]], ["declined", declined, ["recusou no aviso", "recusaram no aviso"]],
    ["revoked", revoked, ["desligou depois", "desligaram depois"]]] as const).filter(p => p[1]);
  return (
    <Block title="Quem aceita mandar dados" explain="Máquinas que mandaram dados no período contra as recusas do período. As recusas contam uma vez por máquina e não trazem identificação.">
      {!total ? <Empty icon={Info}>Nenhuma máquina mandou dados nem recusou no período.</Empty> : (
        <div className="space-y-4">
          <p className="text-[16px] font-medium">{refused ? "Cerca de " + pct0.format(share) + " das máquinas enviam dados" : "Nenhuma recusa no período."}</p>
          <div className="flex h-3 gap-0.5 overflow-hidden rounded-full" role="img"
            aria-label={parts.map(([, n, verb]) => fmt.format(n) + " " + verb[n === 1 ? 0 : 1]).join(", ")}>
            {parts.map(([k, n]) => <span key={k} className="grow-x min-w-[3px]" style={{ flex: n, background: ACCEPT[k] }} />)}
          </div>
          <div className="flex flex-wrap gap-x-8 gap-y-3">
            {parts.map(([k, n, verb]) => (
              <div key={k} className="flex items-baseline gap-2 text-[14px] text-muted-foreground">
                <i className="size-2.5 self-center rounded-[3px]" style={{ background: ACCEPT[k] }} aria-hidden="true" />
                <Num value={n} className="text-[20px] font-semibold tracking-[-0.02em] text-foreground" />
                <span>{(n === 1 ? "máquina " + verb[0] : "máquinas " + verb[1]) + " · " + pct0.format(n / total)}</span>
              </div>
            ))}
          </div>
        </div>
      )}
    </Block>
  );
}

export function Overview({ data, d, live }: { data: Summary; d: Derived; live: boolean }) {
  const s = section("overview"), a = data.active;
  const speed = useMemo(() => speedFamilies(data.speed ?? [], "all").flatMap(f => f.cards), [data]);
  const connect = useConnect();
  // Receptor antigo só conta as falhas, sem dizer quais ainda acontecem.
  const blind = !data.records.length && d.failCount > 0;
  const tasks = tasksOf(data, d, speed, connect.data), wider = useWider(data.days, live), accept = acceptance(data);
  const change = useMemo(() => {
    const w = wider?.period.batches ? derive(wider) : null, first = wider?.daily[0]?.day;
    // Lista cortada: a série de falhas só tem os contadores, que não somam o mesmo que o cartão.
    return { messages: w && periodChange(w.sourceDays.map(r => ({ day: r.day, value: r.total })), data.days, first),
      fails: w && !w.recordsCut ? periodChange(w.failCountDaily, data.days, first) : null };
  }, [wider, data.days]);
  if (!data.period.batches) {
    return (
      <Section id={s.id}>
        <Block title="Nenhum pacote chegou neste período">
          <Empty icon={CalendarX}>Nas versões com envio horário, cada máquina atualiza o dia a cada hora e manda o pacote final depois que o dia fecha em UTC.</Empty>
        </Block>
        {accept.refused ? <Acceptance data={data} /> : null}
      </Section>
    );
  }
  const partial = data.period.partial_batches || 0, dropped = d.droppedRecords + d.droppedSteps;
  // Receptor antigo não manda as pessoas do período: os cartões ficam nos 30 dias.
  const legacy = data.period.owners == null, days = data.days;
  const inPeriod = (n7: number) => (days === 7 ? "nos últimos 7 dias" : fmt.format(n7) + " na última semana");
  const machinesKpi = legacy ? { value: a.machines_30d, note: a.machines_7d + " nos últimos 7 dias" } : { value: data.period.machines, note: inPeriod(a.machines_7d) };
  const ownersKpi = legacy ? { value: a.owners_30d, note: a.owners_7d + " nos últimos 7 dias" } : { value: data.period.owners ?? 0, note: inPeriod(a.owners_7d) };
  // As falhas com detalhe dizem o que aconteceu; receptor antigo sem elas fica com os contadores.
  const topRecords = [...data.records].sort((x, y) => y.count - x.count).slice(0, 7);
  const titleCounts = new Map<string, number>();
  for (const r of topRecords) { const h = headline(r); titleCounts.set(h, (titleCounts.get(h) ?? 0) + 1); }
  const recordLabel = (r: Summary["records"][number]) => {
    const h = headline(r);
    if ((titleCounts.get(h) ?? 0) <= 1) return h;
    const extra = happened(r).cause?.replace(/\.$/, "") ?? r.codigo ?? r.event;
    return extra ? h + " (" + lowerFirst(extra) + ")" : h;
  };
  const common = topRecords.length
    ? topRecords.map(r => ({ key: recordKey(r), label: recordLabel(r), value: r.count, machines: r.machines }))
    : d.failures.slice(0, 7);
  const commonLink = d.failKinds === 1 ? "Ver a falha" : "Ver as " + fmt.format(d.failKinds) + " falhas";
  const notes = [
    partial ? "Parte dos envios ainda não fechou: os números podem mudar." : "",
    dropped ? "Corte no envio: " + [d.droppedRecords ? quantity(d.droppedRecords, "registro de falha não coube", "registros de falha não couberam") : "",
      d.droppedSteps ? quantity(d.droppedSteps, "passo do caminho não coube", "passos do caminho não couberam") : ""].filter(Boolean).join("; ") + "." : "",
  ].filter(Boolean);
  const now = tasks.filter(t => t.now), later = tasks.filter(t => !t.now);
  const noConnect = connect.off === "connect_off" ? " O Connect não está ligado a este painel, então as tentativas de entrada não entram aqui." : "";
  const lead = now.length ? <><b>Funcionando, com {quantity(now.length, "coisa", "coisas")} para olhar agora.</b>{later.length ? (later.length === 1 ? " Outra pode" : " Outras " + fmt.format(later.length) + " podem") + " esperar." : ""}</>
    : connect.lost ? <><b>Nada urgente no que deu para ler.</b> O Connect não respondeu, então as tentativas de entrada podem estar faltando.</>
    : blind ? <><b>Houve falhas no período.</b> Os dados não dizem se ainda acontecem.</>
    : d.recordsCut ? <><b>Nada urgente no que chegou.</b> A lista de falhas veio cortada, então pode faltar alguma.</>
    : connect.isPending ? undefined
    : later.length ? <><b>Está tudo bem.</b> {quantity(later.length, "coisa pode", "coisas podem")} ser vista{later.length === 1 ? "" : "s"} quando der.{noConnect}</> : <><b>Está tudo bem.</b> Nada precisa de você agora.{noConnect}</>;
  const quick = speed.filter(c => c.verdict === "ok").sort((a, b) => b.total - a.total)[0];
  const before = "que nos " + days + " dias anteriores";
  const good: ReactNode[] = [
    change.messages && change.messages > 0.02 ? <><b>{pct0.format(change.messages)} mais mensagens</b> {before}.</> : null,
    change.fails && change.fails < -0.02 ? <><b>{pct0.format(-change.fails)} menos falhas</b> {before}.</> : null,
    quick ? <><b>Rápido:</b> {momentText(quick)}, {quick.usually}.</> : null,
    accept.send ? <><b>{pct0.format(accept.share)} das máquinas</b> aceitam mandar dados.</> : null,
  ].filter(x => x !== null);
  return (
    <Section id={s.id} lead={lead} mood={now.length || connect.lost || blind || d.recordsCut ? "warn" : lead ? "ok" : undefined}>
      <div className="grid items-start gap-4 lg:grid-cols-2">
        <div className="grid gap-4">
          {now.length ? <Tasks title="Para olhar agora" explain="O que está falhando neste momento. Toque para abrir a página." tasks={now} /> : null}
          {good.length ? <Good items={good} /> : null}
        </div>
        {later.length ? <Tasks title="Quando der" explain="Não está quebrado, mas dá para melhorar." tasks={later} /> : null}
      </div>
      <Figures items={[
        { label: "Máquinas ativas", value: machinesKpi.value, note: machinesKpi.note, href: "#s-machines", trend: d.machinesDaily.map(r => r.value), hue: section("machines").hue },
        { label: "Pessoas", value: ownersKpi.value, note: ownersKpi.note, href: "#s-machines" },
        { label: "Mensagens enviadas", value: d.messages, note: quantity(d.turns, "resposta do agente", "respostas do agente"), href: "#s-agents", change: change.messages,
          trend: d.sourceDays.map(r => r.total), hue: section("agents").hue },
        { label: "Falhas", value: d.failCount, note: d.failCount ? quantity(d.failKinds, "tipo", "tipos") + " no período" : "nenhuma no período", href: "#s-problems",
          bad: d.failCount > 0, change: change.fails, upIsBad: true, trend: d.failCountDaily.map(r => r.value), hue: section("problems").hue },
      ]} />
      <div className="grid gap-4 lg:grid-cols-2">
        <Block title="Falhas mais comuns" explain="O que mais deu errado no período.">
          {common.length ? (
            <div style={{ "--hue": section("problems").hue } as React.CSSProperties} className="flex flex-1 flex-col">
              <BarList items={common} />
              <a href={data.records.length ? "#failure-details" : "#s-problems"} className="mt-auto inline-flex min-h-11 items-center gap-1 pt-2 text-[14px] text-primary hover:underline">
                {commonLink}<ArrowRight className="size-3.5" />
              </a>
            </div>
          ) : <Empty tone="ok">Nenhuma falha no período.</Empty>}
        </Block>
        <div className="grid gap-4">
        <Block title="Máquinas ativas por dia" explain="Quantas máquinas mandaram dados em cada dia (UTC).">
          <DailyArea rows={d.machinesDaily} unit={["máquina", "máquinas"]} color={section("machines").hue} label="Máquinas ativas por dia" height={200} />
        </Block>
        <Acceptance data={data} />
        </div>
      </div>
      {notes.length ? <p className="flex items-start gap-2 text-[13.5px] text-muted-foreground"><Info className="mt-0.5 size-3.5 shrink-0" />{notes.join(" ")}</p> : null}
    </Section>
  );
}
