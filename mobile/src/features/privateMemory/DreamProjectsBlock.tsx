import { useEffect, useMemo, useRef, useState } from 'react';
import { Pressable, Text, View } from 'react-native';
import Animated, { FadeIn, LinearTransition, useReducedMotion } from 'react-native-reanimated';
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
import type { useDream } from '../dream/useDream';
import { SearchBox, Seg, Switch } from './pageParts';

type Dream = ReturnType<typeof useDream>;
type NewProjects = Pick<DreamConfigPatch, 'new_projects_enabled' | 'new_projects_mode'>;
const modeOptions = () => DREAM_MODES.map((v) => ({ v, label: dreamModeLabel(v) }));
const FILTERS: readonly DreamFilter[] = ['all', 'on', 'off'];
const filterLabel = (f: DreamFilter) => (f === 'on' ? m.mobile_memory_dream_filter_on() : f === 'off' ? m.mobile_memory_dream_filter_off()
  : m.mobile_memory_dream_filter_all());

/** "Projetos que sonham": todos de uma vez, projetos novos, busca, filtro e a lista em páginas, cada um com quem paga e o interruptor. */
export function DreamProjectsBlock({ d }: { d: Dream }) {
  const router = useRouter();
  const p = usePalette();
  const reduced = useReducedMotion();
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
  if (!hasNew && !hasProjects) return null;
  const newOn = newDraft?.new_projects_enabled ?? config.new_projects_enabled;
  const newMode = newDraft?.new_projects_mode ?? config.new_projects_mode ?? 'key';
  const page = visible.slice(0, shown);
  const rest = visible.length - page.length;
  const live = d.progress ?? d.finished;

  return (
    <View style={styles.block}>
      {hasProjects ? <View style={[styles.card, { backgroundColor: p.s2, borderColor: p.line }]}>
        <View style={styles.cardTexts}>
          <Text style={[styles.cardTitle, { color: p.ink }]}>{!filtered ? m.mobile_memory_dream_all_title() : visible.length === 1 ? m.mobile_memory_dream_all_filtered_one()
            : m.mobile_memory_dream_all_filtered({ n: visible.length })}</Text>
          <Text style={[styles.cardSub, { color: p.ter }]}>{m.mobile_memory_dream_all_sub({ on: all.on, total: all.total })}</Text>
        </View>
        <Seg compact options={modeOptions()} value={all.mode} label={m.dream_mode()} disabled={!ids.length}
          onChange={(mode) => change(ids, { mode }, dreamDoneText({ mode }, ids.length))} />
        <Toggle large value={all.checked === true} mixed={all.checked === 'mixed'} label={m.mobile_memory_dream_all_switch()} disabled={!ids.length}
          onChange={(enabled) => change(ids, { enabled }, dreamDoneText({ enabled }, ids.length))} />
      </View> : null}
      {hasNew ? <View style={[styles.card, { backgroundColor: p.s2, borderColor: p.line }]}>
        <View style={styles.cardTexts}>
          <Text style={[styles.cardTitle, { color: p.ink }]}>{m.mobile_memory_dream_new_title()}</Text>
          <Text style={[styles.cardSub, { color: p.ter }]}>{newDreamProjectsText(!!newOn, newMode)}</Text>
        </View>
        <Seg compact options={modeOptions()} value={newMode} label={m.dream_mode()} onChange={(mode) => changeNew({ new_projects_mode: mode })} />
        <Switch value={!!newOn} label={m.mobile_memory_dream_new_switch()} onChange={(on) => changeNew({ new_projects_enabled: on })} />
      </View> : null}
      <View style={styles.hint}>
        <Icon name="Info" size={14} color={p.ter} />
        <Text style={[styles.hintText, { color: p.sub }]}>
          {boldParts(m.mobile_memory_dream_pay_hint()).map((part, i) => (part.bold
            ? <Text key={i} style={[styles.bold, { color: p.ink }]}>{part.text}</Text> : part.text))}
        </Text>
      </View>
      {hasProjects ? <>
        <SearchBox value={query} onChange={(text) => { setQuery(text); setShown(DREAM_FIRST_PAGE); }} placeholder={m.mobile_memory_dream_filter()} />
        <Seg options={FILTERS.map((v) => ({ v, label: filterLabel(v) }))} value={filter} label={m.mobile_memory_dream_filter()}
          onChange={(v) => { setFilter(v); setShown(DREAM_FIRST_PAGE); }} />
        {page.length ? <View style={[styles.list, { backgroundColor: p.s1 }]}>
          {page.map((x, i) => {
            const row = dreamRowState(live, x.id);
            // Com a rodada no ar (ou recém-acabada), a linha diz o que o sonho está fazendo com o projeto.
            const line = row ? row.text : x.last_error ? dreamErrorText(x.last_error)
              : x.enabled && !x.last_dream_at ? m.mobile_memory_dream_next_night() : dreamLastText(x.last_dream_at, x.last_cost_usd);
            const error = row?.tone === 'error' || (!row && !!x.last_error);
            return <Animated.View key={x.id} entering={reduced ? undefined : FadeIn.duration(180)} layout={reduced ? undefined : LinearTransition.duration(200)}>
              {i > 0 ? <View style={[styles.divider, { backgroundColor: p.line }]} /> : null}
              <ProjectRow project={x} path={shared.has(x.name) && x.path ? tildePath(x.path) : ''} line={line} error={error}
                onOpen={() => router.push({ pathname: '/config/memoria-project', params: { id: x.id } } as never)}
                onMode={(mode) => change([x.id], { mode })} onEnabled={(enabled) => change([x.id], { enabled })} />
            </Animated.View>;
          })}
        </View> : <Text style={[styles.empty, { color: p.ter }]}>{m.mobile_memory_dream_empty()}</Text>}
        {rest > 0 ? <Pressable onPress={() => { haptic.selection(); setShown((n) => n + DREAM_MORE_PAGE); }} accessibilityRole="button"
          accessibilityLabel={m.mobile_memory_dream_more({ n: rest })}
          style={({ pressed }) => [styles.more, { borderColor: pressed ? p.sub : p.line2, backgroundColor: pressed ? p.s2 : 'transparent' }]}>
          <Text style={[styles.moreText, { color: p.sub }]}>{m.mobile_memory_dream_more({ n: rest })}</Text>
        </Pressable> : null}
      </> : null}
    </View>
  );
}

/** Linha do projeto: nome (abre a tela dele), a pasta quando o nome se repete, o último sonho, quem paga e o interruptor. */
function ProjectRow({ project, path, line, error, onOpen, onMode, onEnabled }: {
  project: DreamProject; path: string; line: string; error: boolean; onOpen: () => void; onMode: (mode: DreamMode) => void; onEnabled: (on: boolean) => void;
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
      <Seg compact options={modeOptions()} value={project.mode} label={`${project.name}: ${m.dream_mode()}`} onChange={onMode} />
      <Toggle value={project.enabled} label={project.name} onChange={onEnabled} />
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  block: { gap: theme.base.space[2], marginTop: theme.base.space[2] },
  card: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], paddingVertical: theme.base.space[2], paddingHorizontal: theme.base.space[3],
    borderRadius: theme.base.radius.md, borderWidth: 1 },
  cardTexts: { flex: 1, minWidth: 0 },
  cardTitle: { fontSize: theme.base.text.sm },
  cardSub: { fontSize: theme.base.text.xs, marginTop: 1, lineHeight: 17 },
  hint: { flexDirection: 'row', alignItems: 'flex-start', gap: theme.base.space[2], paddingHorizontal: theme.base.space[1], paddingTop: theme.base.space[0.5] },
  hintText: { flex: 1, fontSize: theme.base.text.xs, lineHeight: 18 },
  bold: { fontWeight: theme.base.weight.medium },
  list: { borderRadius: theme.base.radius.md, overflow: 'hidden' },
  divider: { height: StyleSheet.hairlineWidth * 2, marginLeft: theme.base.space[3] },
  row: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], paddingVertical: theme.base.space[2], paddingHorizontal: theme.base.space[3], minHeight: 56 },
  rowTexts: { flex: 1, minWidth: 0, minHeight: 44, justifyContent: 'center' },
  rowName: { fontSize: theme.base.text.sm },
  rowPath: { fontSize: theme.base.text.xxs, fontFamily: theme.base.fontMono, marginTop: 1 },
  rowLine: { fontSize: theme.base.text.xs, marginTop: 1 },
  empty: { fontSize: theme.base.text.xs, textAlign: 'center', paddingVertical: theme.base.space[4] },
  more: { minHeight: 44, borderRadius: theme.base.radius.md, borderWidth: 1, borderStyle: 'dashed', alignItems: 'center', justifyContent: 'center' },
  moreText: { fontSize: theme.base.text.sm },
}));
