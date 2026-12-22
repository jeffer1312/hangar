import { useEffect, useMemo, useRef, useState } from 'react';
import { Pressable, Text, View } from 'react-native';
import { useRouter } from 'expo-router';
import { StyleSheet } from 'react-native-unistyles';
import {
  DREAM_FIRST_PAGE, DREAM_MODES, DREAM_MORE_PAGE, boldParts, dreamAllSummary, dreamDoneText, dreamErrorText, dreamLastText, dreamModeLabel,
  dreamRowState, newDreamProjectsText, putDreamConfig, putDreamProject, putDreamProjects, sharedDreamNames, tildePath, visibleDreamProjects,
  withDreamChanges, type DreamConfigPatch, type DreamFilter, type DreamMode, type DreamProject, type DreamProjectsPatch,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { Icon } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { Toggle, usePalette } from '../assistant/AssistantPageParts';
import type { Dream } from '../dream/useDream';
import { ChoiceSheet, useSheet } from './MemorySheets';
import { Foot, Group, LinkRow, SearchBox, Seg, StateRow, Switch } from './pageParts';

type NewProjects = Pick<DreamConfigPatch, 'new_projects_enabled' | 'new_projects_mode'>;
type Payer = { of: 'all' } | { of: 'new' } | { of: 'one'; project: DreamProject };
const FILTERS: readonly DreamFilter[] = ['all', 'on', 'off'];
const filterLabel = (f: DreamFilter) => (f === 'on' ? m.mobile_memory_dream_filter_on() : f === 'off' ? m.mobile_memory_dream_filter_off()
  : m.mobile_memory_dream_filter_all());

/** Os projetos que sonham: todos de uma vez, projetos novos, busca, filtro e a lista em páginas, cada um com quem paga e o interruptor. */
export function DreamProjectsBlock({ d }: { d: Dream }) {
  const router = useRouter();
  const p = usePalette();
  const payer = useSheet<Payer>();
  const [filter, setFilter] = useState<DreamFilter>('all');
  const [query, setQuery] = useState('');
  const [shown, setShown] = useState(DREAM_FIRST_PAGE);
  // Mudança otimista até a releitura do servidor; falhou, some e a lista volta ao valor real.
  const [changes, setChanges] = useState<Record<string, DreamProjectsPatch>>({});
  const [newDraft, setNewDraft] = useState<NewProjects | null>(null);
  // Qual envio é dono de cada mudança otimista: a resposta de um envio velho não apaga a de um mais novo.
  const seq = useRef(0);
  const owner = useRef<Record<string, number>>({});
  const newOwner = useRef(0);
  // Mudança que o servidor aceitou fica até a primeira leitura que deu certo depois dela: releitura que falhou não
  // desfaz a gravação. `wrote` = leituras feitas quando a gravação respondeu.
  const confirmed = useRef<Record<string, { token: number; wrote: number }>>({});
  const newConfirmed = useRef<{ token: number; wrote: number } | null>(null);
  const { status, config, dreamer, busy, reads } = d;
  const projects = useMemo(() => withDreamChanges(status?.projects ?? [], changes), [status, changes]);
  const shared = useMemo(() => sharedDreamNames(projects), [projects]);
  const { visible, all, ids } = useMemo(() => {
    const list = visibleDreamProjects(projects, filter, query);
    return { visible: list, all: dreamAllSummary(list), ids: list.map((x) => x.id) };
  }, [projects, filter, query]);
  useEffect(() => {
    const done = Object.entries(confirmed.current).filter(([id, c]) => owner.current[id] !== c.token || reads.current > c.wrote);
    if (!done.length) return;
    const drop = done.filter(([id, c]) => owner.current[id] === c.token).map(([id]) => id);
    for (const [id] of done) delete confirmed.current[id];
    for (const id of drop) delete owner.current[id];
    if (drop.length) setChanges((c) => { const out = { ...c }; for (const id of drop) delete out[id]; return out; });
  }, [status, reads]);
  useEffect(() => {
    const c = newConfirmed.current;
    if (!c) return;
    const mine = newOwner.current === c.token;
    if (mine && reads.current <= c.wrote) return;
    newConfirmed.current = null;
    if (mine) { setNewDraft(null); newOwner.current = 0; }
  }, [config, reads]);
  if (!status || !config) return null;

  const change = (ids: string[], next: DreamProjectsPatch, done?: string) => {
    if (!dreamer || busy || !ids.length) return;
    const token = ++seq.current;
    const before = ids.map((id) => [id, changes[id], owner.current[id]] as const);
    for (const id of ids) owner.current[id] = token;
    setChanges((c) => { const out = { ...c }; for (const id of ids) out[id] = { ...out[id], ...next }; return out; });
    let sent = false;
    let wrote = 0;
    let applied = 0;
    const save = async () => {
      sent = true;
      try { return await (ids.length === 1 ? putDreamProject(dreamer, ids[0], next) : putDreamProjects(dreamer, ids, next)); }
      catch (e) { applied = (e as { applied?: number }).applied ?? 0; throw e; }
      finally { wrote = reads.current; }
    };
    void d.act(save, done).then((ok) => {
      // Recusada por outra ação em curso: nada foi gravado, volta o que estava antes deste toque.
      if (!sent) haptic.error();
      // Gravados: o lote inteiro, ou o começo dele quando parou no meio. Sem leitura nova depois da gravação, eles
      // ficam como o servidor aceitou; com ela, a lista já traz o que ele gravou.
      const saved = new Set(sent ? (ok ? ids : ids.slice(0, applied)) : []);
      const waiting = reads.current <= wrote;
      const mine = before.filter(([id]) => owner.current[id] === token);
      const held = (id: string) => saved.has(id) && waiting;
      const keep = (prev: DreamProjectsPatch | undefined, prevOwner: number | undefined) => !sent && !!prev && prevOwner !== undefined;
      for (const [id, prev, prevOwner] of mine) {
        if (held(id)) confirmed.current[id] = { token, wrote };
        else if (keep(prev, prevOwner)) owner.current[id] = prevOwner!; else delete owner.current[id];
      }
      setChanges((c) => {
        const out = { ...c };
        for (const [id, prev, prevOwner] of mine) {
          if (held(id)) continue;
          if (keep(prev, prevOwner)) out[id] = prev!; else delete out[id];
        }
        return out;
      });
    });
  };
  const changeNew = (next: NewProjects) => {
    if (!dreamer || busy) return;
    const token = ++seq.current;
    const before = [newDraft, newOwner.current] as const;
    newOwner.current = token;
    setNewDraft((draft) => ({ ...draft, ...next }));
    let sent = false;
    let wrote = 0;
    const save = async () => { sent = true; try { return await putDreamConfig(dreamer, next); } finally { wrote = reads.current; } };
    void d.act(save).then((ok) => {
      if (!sent) haptic.error();
      if (newOwner.current !== token) return;
      if (sent && ok && reads.current <= wrote) { newConfirmed.current = { token, wrote }; return; }
      if (sent || !before[0]) { setNewDraft(null); newOwner.current = 0; } else { setNewDraft(before[0]); newOwner.current = before[1]; }
    });
  };

  const filtered = filter !== 'all' || !!query.trim();
  // Servidor sem os campos de projetos novos: a linha não aparece. Sem projeto ainda, só ela e a dica.
  const hasNew = typeof config.new_projects_enabled === 'boolean';
  const hasProjects = status.projects.length > 0;
  if (!hasNew && !hasProjects) return <StateRow text={m.mobile_memory_dream_empty_on()} />;
  const newOn = newDraft?.new_projects_enabled ?? config.new_projects_enabled;
  const newMode = newDraft?.new_projects_mode ?? config.new_projects_mode ?? 'key';
  const page = visible.slice(0, shown);
  const rest = visible.length - page.length;
  const live = d.progress ?? d.finished;
  // O servidor recusa qualquer mudança nos projetos enquanto a rodada anda.
  const running = !!status.running || !!d.progress;
  const allTitle = !filtered ? m.mobile_memory_dream_all_title() : visible.length === 1 ? m.mobile_memory_dream_all_filtered_one()
    : m.mobile_memory_dream_all_filtered({ n: visible.length });
  const picking = payer.value;
  const picked = !picking ? null : picking.of === 'all' ? { title: allTitle, mode: all.mode, pick: (mode: DreamMode) => change(ids, { mode }, dreamDoneText({ mode }, ids.length)) }
    : picking.of === 'new' ? { title: m.mobile_memory_dream_new_title(), mode: newMode, pick: (mode: DreamMode) => changeNew({ new_projects_mode: mode }) }
    : { title: picking.project.name, mode: projects.find((x) => x.id === picking.project.id)?.mode ?? null,
      pick: (mode: DreamMode) => change([picking.project.id], { mode }) };

  return (
    <View style={styles.block}>
      {running ? <Foot>{m.mobile_memory_dream_running_note()}</Foot> : null}
      <Group plain>
        {hasProjects ? <View style={styles.row}>
          <View style={styles.rowTexts}>
            <Text style={[styles.rowName, { color: p.ink }]}>{allTitle}</Text>
            <Text style={[styles.rowLine, { color: p.ter }]}>{m.mobile_memory_dream_all_sub({ on: all.on, total: all.total })}</Text>
          </View>
          <PayPill mode={all.mode} disabled={!ids.length || running} onPress={() => payer.show({ of: 'all' })} />
          <Toggle large value={all.checked === true} mixed={all.checked === 'mixed'} label={m.mobile_memory_dream_all_switch()} disabled={!ids.length || running}
            onChange={(enabled) => change(ids, { enabled }, dreamDoneText({ enabled }, ids.length))} />
        </View> : null}
        {hasNew ? <View style={styles.row}>
          <View style={styles.rowTexts}>
            <Text style={[styles.rowName, { color: p.ink }]}>{m.mobile_memory_dream_new_title()}</Text>
            <Text style={[styles.rowLine, { color: p.ter }]}>{newDreamProjectsText(!!newOn)}</Text>
          </View>
          <PayPill name={m.mobile_memory_dream_new_title()} mode={newMode} disabled={running} onPress={() => payer.show({ of: 'new' })} />
          <Switch value={!!newOn} label={m.mobile_memory_dream_new_switch()} disabled={running} onChange={(on) => changeNew({ new_projects_enabled: on })} />
        </View> : null}
      </Group>
      <Foot>{boldParts(m.mobile_memory_dream_pay_hint()).map((part, i) => (part.bold
        ? <Text key={i} style={[styles.bold, { color: p.ink }]}>{part.text}</Text> : part.text))}</Foot>
      {hasProjects ? <>
        <SearchBox value={query} onChange={(text) => { setQuery(text); setShown(DREAM_FIRST_PAGE); }} placeholder={m.mobile_memory_dream_filter()} />
        <Seg options={FILTERS.map((v) => ({ v, label: filterLabel(v) }))} value={filter} label={m.mobile_memory_dream_filter()}
          onChange={(v) => { setFilter(v); setShown(DREAM_FIRST_PAGE); }} />
        {page.length ? <Group plain>
          {page.map((x) => {
            const row = dreamRowState(live, x.id);
            // Com a rodada no ar (ou recém-acabada), a linha diz o que o sonho está fazendo com o projeto.
            const line = row ? row.text : x.last_error ? dreamErrorText(x.last_error)
              : x.enabled && !x.last_dream_at ? m.mobile_memory_dream_next_night() : dreamLastText(x.last_dream_at, x.last_cost_usd);
            const error = row?.tone === 'error' || (!row && !!x.last_error);
            return <ProjectRow key={x.id} project={x} path={shared.has(x.name) && x.path ? tildePath(x.path) : ''} line={line} error={error} locked={running}
              onOpen={() => router.push({ pathname: '/config/memoria-project', params: { id: x.id } } as never)}
              onPay={() => payer.show({ of: 'one', project: x })} onEnabled={(enabled) => change([x.id], { enabled })} />;
          })}
          {rest > 0 ? <LinkRow label={m.mobile_memory_dream_more({ n: rest })} onPress={() => setShown((n) => n + DREAM_MORE_PAGE)} /> : null}
        </Group> : <Text style={[styles.empty, { color: p.ter }]}>{filter === 'on' && !query.trim() ? m.mobile_memory_dream_empty_on() : m.mobile_memory_dream_empty()}</Text>}
      </> : null}
      {picked ? <ChoiceSheet open={payer.open} onClose={payer.close} onGone={payer.gone} title={`${m.dream_mode()}: ${picked.title}`}
        options={DREAM_MODES.map((mode) => ({ id: mode, title: dreamModeLabel(mode), selected: mode === picked.mode,
          subtitle: mode === 'account' ? m.mobile_memory_pay_subscription_hint() : m.mobile_memory_pay_api_hint() }))}
        onPick={(mode) => picked.pick(mode as DreamMode)} /> : null}
    </View>
  );
}

/** Quem paga: a pílula mostra a escolha e abre a folha para trocar. Sem `mode`, os projetos estão de jeitos diferentes. */
function PayPill({ name, mode, disabled, onPress }: { name?: string; mode: DreamMode | null; disabled: boolean; onPress: () => void }) {
  const p = usePalette();
  const value = mode ? dreamModeLabel(mode) : m.mobile_memory_pay_mixed();
  return (
    <Pressable onPress={() => { haptic.selection(); onPress(); }} disabled={disabled} hitSlop={{ top: 8, bottom: 8, left: 4, right: 4 }}
      accessibilityRole="button" accessibilityLabel={[name, `${m.dream_mode()}: ${value}`].filter(Boolean).join('. ')} accessibilityState={{ disabled }}
      style={({ pressed }) => [styles.pay, { backgroundColor: pressed ? p.s3 : p.s2 }, disabled && styles.off]}>
      <Text style={[styles.payText, { color: p.sub }]} numberOfLines={1}>{value}</Text>
      <Icon name="ChevronDown" size={12} color={p.ter} />
    </Pressable>
  );
}

/** Linha do projeto: nome (abre a tela dele), a pasta quando o nome se repete, o último sonho, quem paga e o interruptor. */
function ProjectRow({ project, path, line, error, locked, onOpen, onPay, onEnabled }: {
  project: DreamProject; path: string; line: string; error: boolean; locked: boolean; onOpen: () => void; onPay: () => void; onEnabled: (on: boolean) => void;
}) {
  const p = usePalette();
  return (
    <View style={styles.row}>
      <Pressable onPress={onOpen} accessibilityRole="button" accessibilityLabel={[project.name, path, line].filter(Boolean).join('. ')}
        style={({ pressed }) => [styles.rowTexts, pressed && { opacity: 0.6 }]}>
        <Text style={[styles.rowName, { color: p.ink }]} numberOfLines={1}>{project.name}</Text>
        {path ? <Text style={[styles.rowPath, { color: p.ter }]} numberOfLines={1} ellipsizeMode="head">{path}</Text> : null}
        <Text style={[styles.rowLine, { color: error ? p.danger : p.ter }]} numberOfLines={2}>{line}</Text>
      </Pressable>
      <PayPill name={project.name} mode={project.mode} disabled={locked} onPress={onPay} />
      <Toggle large value={project.enabled} label={project.name} disabled={locked} onChange={onEnabled} />
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  block: { gap: theme.base.space[2] },
  bold: { fontWeight: theme.base.weight.medium },
  row: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], paddingVertical: theme.base.space[2], paddingHorizontal: theme.base.space[3], minHeight: 56 },
  rowTexts: { flex: 1, minWidth: 0, minHeight: 44, justifyContent: 'center' },
  rowName: { fontSize: theme.base.text.sm },
  rowPath: { fontSize: theme.base.text.xxs, fontFamily: theme.base.fontMono, marginTop: 1 },
  rowLine: { fontSize: theme.base.text.xs, marginTop: 1, lineHeight: 17 },
  pay: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1], minHeight: 32, paddingHorizontal: theme.base.space[3], borderRadius: theme.base.radius.full },
  payText: { fontSize: theme.base.text.xs },
  off: { opacity: 0.45 },
  empty: { fontSize: theme.base.text.xs, textAlign: 'center', paddingVertical: theme.base.space[4] },
}));
