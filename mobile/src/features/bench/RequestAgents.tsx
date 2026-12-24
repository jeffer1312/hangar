import { useState } from 'react';
import { ActivityIndicator, Pressable, Text, View } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import {
  BENCH_HARNESSES, BENCH_REQUEST_MAX_AGENTS, BENCH_REQUEST_MIN_AGENTS, agentAccount, agentEfforts, agentName, agentVariant, basename, benchEffortName, getBenchAgentAccounts,
  getBenchAgentModels, splitModels, type BenchAgentAccount, type BenchAgentChange, type BenchAgentEntry, type BenchAgentModel, type BenchVariant, type Server,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { useSettingsColors } from '../config/colors';
import { MachineField, MachineGroup, MachineHelp, MachineRow } from '../machines/MachineRows';
import { ReportSheet, SheetScroll, SheetTitle } from '../usage/CostsVisuals';
import { haptic } from '../../ui/haptics';
import { Icon } from '../../ui/Icon';
import { ProviderGlyph } from '../../ui/ProviderGlyph';
import { GroupTitle, type Load } from './BenchParts';
import { Notice, Status, useLoad } from './benchLoad';

type Field = 'model' | 'account' | 'effort';
/** Os modelos que a folha já leu, com o tentar de novo dela. */
interface Known { load: Load<BenchAgentModel[]>; retry: () => void }
type Swap = (old: BenchAgentEntry | null, variant: BenchVariant) => Promise<boolean>;

/** Quem vai responder: um botão por agente, que abre a troca, e o de acrescentar outro. */
export function RequestAgents({ server, agents, busy, error, onOpen, onSwap, onRemove }: {
  server: Server; agents: BenchAgentEntry[]; busy: boolean; error: string | null; onOpen: () => void; onSwap: Swap; onRemove: (id: string) => void;
}) {
  const c = useSettingsColors();
  // A posição, e não o agente: trocar qualquer coisa nele dá outro id. A seguinte à última é o agente novo.
  const [at, setAt] = useState<number | null>(null);
  const open = (index: number) => { haptic.selection(); onOpen(); setAt(index); };
  return <>
    <View style={styles.chips}>
      {agents.map((agent, i) => <Pressable key={agent.id} onPress={() => open(i)} disabled={busy} accessibilityRole="button" accessibilityLabel={m.native_bench_request_swap({ name: agent.name })}
        accessibilityState={{ disabled: busy }} hitSlop={2} style={({ pressed }) => [styles.chip, { borderColor: c.borderStrong, backgroundColor: pressed ? c.hover : c.inset }, busy && styles.off]}>
        <ProviderGlyph provider={agent.harness} size={22} />
        <Text numberOfLines={1} style={[styles.name, { color: c.text }]}>{agent.name}</Text>
        <Icon name="ChevronDown" size={13} color={c.faint} />
      </Pressable>)}
      {agents.length < BENCH_REQUEST_MAX_AGENTS ? <Pressable onPress={() => open(agents.length)} disabled={busy} accessibilityRole="button" accessibilityLabel={m.native_bench_agent_add()}
        accessibilityState={{ disabled: busy, busy }} hitSlop={2} style={({ pressed }) => [styles.chip, styles.add, { borderColor: c.borderStrong }, pressed && { backgroundColor: c.hover }, busy && styles.off]}>
        {busy ? <ActivityIndicator size="small" color={c.muted} /> : <Icon name="Plus" size={15} color={c.muted} />}
        <Text style={[styles.name, { color: c.muted }]}>{m.native_bench_request_agent()}</Text>
      </Pressable> : null}
    </View>
    <ReportSheet open={at !== null} onDismiss={() => setAt(null)}>
      {at === null ? null : <AgentSheet key={at} server={server} agent={agents[at] ?? null} agents={agents} busy={busy} error={error} onSwap={onSwap}
        onClose={() => setAt(null)} onRemove={agents[at] && agents.length > BENCH_REQUEST_MIN_AGENTS ? () => { setAt(null); onRemove(agents[at].id); } : null} />}
    </ReportSheet>
  </>;
}

function AgentSheet({ server, agent, agents, busy, error, onSwap, onRemove, onClose }: {
  server: Server; agent: BenchAgentEntry | null; agents: BenchAgentEntry[]; busy: boolean; error: string | null;
  onSwap: Swap; onRemove: (() => void) | null; onClose: () => void;
}) {
  const c = useSettingsColors();
  const [field, setField] = useState<Field | null>(agent ? null : 'model');
  const harness = agent?.harness ?? '';
  const where = `${server.id}|${server.baseUrl}|${harness}`;
  const [accounts, retryAccounts] = useLoad<BenchAgentAccount[]>(harness ? () => getBenchAgentAccounts(server, harness) : null, where);
  const list = accounts.kind === 'ok' ? accounts.data : [];
  const account = agent ? agentAccount(list, agent.account) : null;
  // Sem saber como o catálogo chama a conta, a lista de níveis seria a de outra.
  const [models, retryModels] = useLoad<BenchAgentModel[]>(agent && accounts.kind === 'ok' ? () => getBenchAgentModels(server, harness, agent.account ? account : null) : null,
    `${where}|${agent?.account ?? ''}|${accounts.kind}`);
  const model = models.kind === 'ok' ? models.data.find((x) => x.value === agent?.model) ?? null : null;
  const change = async (next: BenchAgentChange) => {
    const variant = agentVariant(agent, next, model?.label ?? agent?.name ?? '', list, agents.find((x) => x.effort)?.effort ?? null);
    if (!variant) return;
    haptic.selection();
    const done = await onSwap(agent, variant);
    if (!done) return;
    if (agent) setField(null); else onClose();
  };
  const titles: Record<Field, string> = { model: m.native_bench_agent_model(), account: m.native_bench_agent_account(), effort: m.native_bench_agent_effort() };
  const title = field ? (agent ? titles[field] : m.native_bench_agent_add()) : agent?.name ?? '';
  return <View style={styles.sheet}>
    {field && agent ? <Pressable onPress={() => setField(null)} accessibilityRole="button" accessibilityLabel={`${m.comum_voltar()}: ${agent.name}`} style={styles.back}>
      <Icon name="ChevronLeft" size={18} color={c.muted} /><SheetTitle>{title}</SheetTitle>
    </Pressable> : <SheetTitle>{title}</SheetTitle>}
    {busy ? <View accessibilityRole="progressbar" accessibilityLabel={m.comum_carregando()}><ActivityIndicator color={c.accent} /></View> : null}
    {error ? <Notice text={error} error flush /> : null}
    <SheetScroll>
      {field === 'model' ? <Models server={server} agent={agent} account={account} known={accounts.kind === 'ok' ? { load: models, retry: retryModels } : null} used={agents.map((x) => x.model)} busy={busy}
        onPick={(h, x) => void change({ kind: 'model', harness: h, model: x })} />
        : field === 'account' ? <Status load={accounts} retry={retryAccounts}>{(all) => <MachineGroup>{all.map((x) => <MachineRow key={x.value} title={x.label} disabled={busy}
          selected={x === account} action={x !== account} onPress={() => void change({ kind: 'account', account: x })} />)}</MachineGroup>}</Status>
        : field === 'effort' ? <MachineGroup>
          {[null, ...agentEfforts(harness, model)].map((level) => <MachineRow key={level ?? ''} title={level ? benchEffortName(level) : m.native_bench_agent_effort_default()} disabled={busy}
            selected={level === (agent?.effort ?? null)} action={level !== (agent?.effort ?? null)} onPress={() => void change({ kind: 'effort', effort: level })} />)}
        </MachineGroup>
        : agent ? <MachineGroup>
          <MachineRow title={titles.model} value={model?.label ?? agent.name} disabled={busy} onPress={() => setField('model')} />
          <MachineRow title={titles.account} value={accountText(accounts, account, agent)} disabled={busy} onPress={() => setField('account')} />
          {agentEfforts(harness, model).length ? <MachineRow title={titles.effort} value={agent.effort ? benchEffortName(agent.effort) : m.native_bench_agent_effort_default()} disabled={busy}
            onPress={() => setField('effort')} /> : null}
          {onRemove ? <MachineRow title={m.native_bench_agent_remove({ nome: agent.name })} danger action disabled={busy} onPress={onRemove} /> : null}
        </MachineGroup> : null}
    </SheetScroll>
  </View>;
}

const accountText = (load: Load<unknown>, account: BenchAgentAccount | null, agent: BenchAgentEntry) =>
  (load.kind === 'loading' ? m.comum_carregando() : load.kind === 'error' ? m.native_bench_agent_account_unread()
    : account?.label ?? (agent.account ? basename(agent.account) : m.native_bench_agent_default_account()));

function Models({ server, agent, account, known, used, busy, onPick }: {
  server: Server; agent: BenchAgentEntry | null; account: BenchAgentAccount | null; known: Known | null; used: string[]; busy: boolean; onPick: (harness: string, model: BenchAgentModel) => void;
}) {
  const [query, setQuery] = useState('');
  return <View style={styles.models}>
    <MachineGroup><MachineField label={m.native_bench_agent_search()} value={query} onChangeText={setQuery} /></MachineGroup>
    {BENCH_HARNESSES.map((harness) => <HarnessModels key={harness} server={server} harness={harness} account={agent?.harness === harness && agent.account ? account : null}
      known={agent?.harness === harness ? known : null} current={agent?.harness === harness ? agent.model : null} used={used} query={query.trim().toLowerCase()} busy={busy}
      onPick={(x) => onPick(harness, x)} />)}
  </View>;
}

/** Os modelos de um dos agentes; cada um lê e falha sozinho. `known`: os que já foram lidos não são pedidos de novo. */
function HarnessModels({ server, harness, account, known, current, used, query, busy, onPick }: {
  server: Server; harness: string; account: BenchAgentAccount | null; known: Known | null; current: string | null; used: string[]; query: string; busy: boolean; onPick: (model: BenchAgentModel) => void;
}) {
  const [older, setOlder] = useState(false);
  const [own, retryOwn] = useLoad<BenchAgentModel[]>(known ? null : () => getBenchAgentModels(server, harness, account),
    `${server.id}|${server.baseUrl}|${harness}|${account?.value ?? ''}|${known ? 'known' : 'own'}`);
  const { load, retry } = known ?? { load: own, retry: retryOwn };
  const row = (x: BenchAgentModel) => <MachineRow key={x.value} title={x.label} disabled={busy} selected={x.value === current} action={x.value !== current} onPress={() => onPick(x)} />;
  return <>
    <GroupTitle>{agentName(harness)}</GroupTitle>
    <Status load={load} retry={retry}>{(models) => {
      // A busca procura também nos anteriores.
      const { now, before } = query ? { now: models.filter((x) => x.label.toLowerCase().includes(query)), before: [] } : splitModels(models, used);
      if (!now.length) return <MachineHelp>{m.native_bench_agent_models_none()}</MachineHelp>;
      return <MachineGroup>
        {now.map(row)}
        {before.length ? <MachineRow title={m.native_bench_agent_models_older({ n: String(before.length) })} expanded={older} onPress={() => setOlder((v) => !v)} /> : null}
        {older ? before.map(row) : null}
      </MachineGroup>;
    }}</Status>
  </>;
}

const styles = StyleSheet.create((theme) => ({
  chips: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[2] },
  chip: { minHeight: 40, maxWidth: '100%', flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], paddingHorizontal: theme.base.space[2], borderWidth: 1,
    borderRadius: theme.base.radius.md },
  add: { borderStyle: 'dashed', paddingHorizontal: theme.base.space[3] },
  name: { flexShrink: 1, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
  off: { opacity: 0.5 },
  sheet: { paddingHorizontal: theme.base.space[4], paddingBottom: theme.base.space[6], gap: theme.base.space[3] },
  back: { minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1] },
  models: { gap: theme.base.space[4] },
}));
