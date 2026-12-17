import { useEffect, useMemo, useState } from 'react';
import { Pressable, Text, TextInput, View } from 'react-native';
import Animated, { FadeIn, LinearTransition, useAnimatedStyle, useReducedMotion, useSharedValue, withTiming } from 'react-native-reanimated';
import { useRouter } from 'expo-router';
import { StyleSheet } from 'react-native-unistyles';
import { dreamErrorText, dreamLastText, dreamRowState, putDreamConfig, tildePath, type DreamMode, type DreamProject } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { Icon } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { EASE_OUT, Toggle, usePalette } from '../assistant/AssistantPageParts';
import type { useDream } from '../dream/useDream';
import { Seg, Switch } from './pageParts';
import {
  DREAM_MODES, FIRST_PAGE, MORE_PAGE, allSummary, boldParts, doneText, modeLabel, newProjectsText, saveProjects, sharedNames, visibleProjects,
  withChanges, type DreamFilter, type ProjectChange,
} from './dreamProjectsModel';

type Dream = ReturnType<typeof useDream>;
const FILTERS: readonly DreamFilter[] = ['all', 'on', 'off'];
const filterLabel = (f: DreamFilter) => (f === 'on' ? m.mobile_memory_dream_filter_on() : f === 'off' ? m.mobile_memory_dream_filter_off()
  : m.mobile_memory_dream_filter_all());

/** Seta da linha que abre a lista: gira para baixo quando aberta. */
export function ExpandChevron({ open }: { open: boolean }) {
  const p = usePalette();
  const reduced = useReducedMotion();
  const turn = useSharedValue(open ? 1 : 0);
  useEffect(() => { turn.value = withTiming(open ? 1 : 0, { duration: reduced ? 0 : 200, easing: EASE_OUT }); }, [open, reduced, turn]);
  const anim = useAnimatedStyle(() => ({ transform: [{ rotate: `${90 * turn.value}deg` }] }));
  return <Animated.View style={anim}><Icon name="ChevronRight" size={17} color={p.ter} /></Animated.View>;
}

/** "Projetos que sonham": todos de uma vez, projetos novos, busca, filtro e a lista em páginas, cada um com quem paga e o interruptor. */
export function DreamProjectsBlock({ d }: { d: Dream }) {
  const router = useRouter();
  const p = usePalette();
  const reduced = useReducedMotion();
  const [filter, setFilter] = useState<DreamFilter>('all');
  const [query, setQuery] = useState('');
  const [shown, setShown] = useState(FIRST_PAGE);
  // Mudança otimista até a releitura do servidor; falhou, some e a lista volta ao valor real.
  const [changes, setChanges] = useState<Record<string, ProjectChange>>({});
  const [newDraft, setNewDraft] = useState<{ new_projects_enabled?: boolean; new_projects_mode?: DreamMode } | null>(null);
  // Ligados aqui e que nunca sonharam: a linha diz quando vão sonhar.
  const [turnedOn, setTurnedOn] = useState<ReadonlySet<string>>(() => new Set());
  const { status, config, dreamer, busy } = d;
  const projects = useMemo(() => withChanges(status?.projects ?? [], changes), [status, changes]);
  const shared = useMemo(() => sharedNames(projects), [projects]);
  const visible = useMemo(() => visibleProjects(projects, filter, query), [projects, filter, query]);
  if (!status || !config) return null;

  const change = (ids: string[], next: ProjectChange, done?: string) => {
    if (!dreamer || busy || !ids.length) return;
    const fresh = next.enabled ? ids.filter((id) => !status.projects.find((x) => x.id === id)?.last_dream_at) : [];
    setChanges((c) => { const out = { ...c }; for (const id of ids) out[id] = { ...out[id], ...next }; return out; });
    if (fresh.length) setTurnedOn((s) => new Set([...s, ...fresh]));
    void d.act(() => saveProjects(dreamer, ids, next), done).then((ok) => {
      // `act` responde depois de reler: a lista já traz o valor gravado, ou o antigo quando falhou.
      setChanges((c) => { const out = { ...c }; for (const id of ids) delete out[id]; return out; });
      if (!ok && fresh.length) setTurnedOn((s) => new Set([...s].filter((id) => !fresh.includes(id))));
    });
  };
  const changeNew = (next: { new_projects_enabled?: boolean; new_projects_mode?: DreamMode }) => {
    if (!dreamer || busy) return;
    setNewDraft((draft) => ({ ...draft, ...next }));
    void d.act(() => putDreamConfig(dreamer, next)).then(() => setNewDraft(null));
  };

  const filtered = filter !== 'all' || !!query.trim();
  const all = allSummary(visible);
  const ids = visible.map((x) => x.id);
  // Servidor sem os campos de projetos novos: a linha não aparece.
  const hasNew = typeof config.new_projects_enabled === 'boolean';
  const newOn = newDraft?.new_projects_enabled ?? config.new_projects_enabled;
  const newMode = newDraft?.new_projects_mode ?? config.new_projects_mode ?? 'key';
  const page = visible.slice(0, shown);
  const rest = visible.length - page.length;
  const live = d.progress ?? d.finished;

  return (
    <View style={styles.block}>
      <View style={[styles.card, { backgroundColor: p.s2, borderColor: p.line }]}>
        <View style={styles.cardTexts}>
          <Text style={[styles.cardTitle, { color: p.ink }]}>{filtered ? m.mobile_memory_dream_all_filtered({ n: visible.length }) : m.mobile_memory_dream_all_title()}</Text>
          <Text style={[styles.cardSub, { color: p.ter }]}>{m.mobile_memory_dream_all_sub({ on: all.on, total: all.total })}</Text>
        </View>
        <ModeSeg value={all.mode} label={m.dream_mode()} disabled={!ids.length}
          onPick={(mode) => change(ids, { mode }, doneText({ mode }, ids.length))} />
        <Toggle large value={all.checked === true} mixed={all.checked === 'mixed'} label={m.mobile_memory_dream_all_switch()} disabled={!ids.length}
          onChange={(enabled) => change(ids, { enabled }, doneText({ enabled }, ids.length))} />
      </View>
      {hasNew ? <View style={[styles.card, { backgroundColor: p.s2, borderColor: p.line }]}>
        <View style={styles.cardTexts}>
          <Text style={[styles.cardTitle, { color: p.ink }]}>{m.mobile_memory_dream_new_title()}</Text>
          <Text style={[styles.cardSub, { color: p.ter }]}>{newProjectsText(!!newOn, newMode)}</Text>
        </View>
        <ModeSeg value={newMode} label={m.dream_mode()} onPick={(mode) => changeNew({ new_projects_mode: mode })} />
        <Switch value={!!newOn} label={m.mobile_memory_dream_new_switch()} onChange={(on) => changeNew({ new_projects_enabled: on })} />
      </View> : null}
      <View style={styles.hint}>
        <Icon name="Info" size={14} color={p.ter} />
        <Text style={[styles.hintText, { color: p.sub }]}>
          {boldParts(m.mobile_memory_dream_pay_hint()).map((part, i) => (part.bold
            ? <Text key={i} style={[styles.bold, { color: p.ink }]}>{part.text}</Text> : part.text))}
        </Text>
      </View>
      <View style={[styles.search, { backgroundColor: p.canvas, borderColor: p.line }]}>
        <Icon name="Search" size={15} color={p.ter} />
        <TextInput value={query} onChangeText={(text) => { setQuery(text); setShown(FIRST_PAGE); }} placeholder={m.mobile_memory_dream_filter()}
          placeholderTextColor={p.ter} autoCapitalize="none" autoCorrect={false} clearButtonMode="while-editing" returnKeyType="search"
          accessibilityLabel={m.mobile_memory_dream_filter()} style={[styles.input, { color: p.ink }]} />
      </View>
      <Seg options={FILTERS.map((v) => ({ v, label: filterLabel(v) }))} value={filter} label={m.mobile_memory_dream_filter()}
        onChange={(v) => { setFilter(v); setShown(FIRST_PAGE); }} />
      {page.length ? <View style={[styles.list, { backgroundColor: p.s1 }]}>
        {page.map((x, i) => {
          const row = dreamRowState(live, x.id);
          // Com a rodada no ar (ou recém-acabada), a linha diz o que o sonho está fazendo com o projeto.
          const line = row ? row.text : x.last_error ? dreamErrorText(x.last_error)
            : x.enabled && !x.last_dream_at && turnedOn.has(x.id) ? m.mobile_memory_dream_next_night() : dreamLastText(x.last_dream_at, x.last_cost_usd);
          const error = row?.tone === 'error' || (!row && !!x.last_error);
          return <Animated.View key={x.id} entering={reduced ? undefined : FadeIn.duration(180)} layout={reduced ? undefined : LinearTransition.duration(200)}>
            {i > 0 ? <View style={[styles.divider, { backgroundColor: p.line }]} /> : null}
            <ProjectRow project={x} path={shared.has(x.name) && x.path ? tildePath(x.path) : ''} line={line} error={error}
              onOpen={() => router.push({ pathname: '/config/memoria-project', params: { id: x.id } } as never)}
              onMode={(mode) => change([x.id], { mode })} onEnabled={(enabled) => change([x.id], { enabled })} />
          </Animated.View>;
        })}
      </View> : <Text style={[styles.empty, { color: p.ter }]}>{m.mobile_memory_dream_empty()}</Text>}
      {rest > 0 ? <Pressable onPress={() => { haptic.selection(); setShown((n) => n + MORE_PAGE); }} accessibilityRole="button"
        accessibilityLabel={m.mobile_memory_dream_more({ n: rest })}
        style={({ pressed }) => [styles.more, { borderColor: pressed ? p.sub : p.line2, backgroundColor: pressed ? p.s2 : 'transparent' }]}>
        <Text style={[styles.moreText, { color: p.sub }]}>{m.mobile_memory_dream_more({ n: rest })}</Text>
      </Pressable> : null}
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
        {path ? <Text style={[styles.rowPath, { color: p.ter }]} numberOfLines={1} ellipsizeMode="middle">{path}</Text> : null}
        <Text style={[styles.rowLine, { color: error ? p.danger : p.ter }]} numberOfLines={2}>{line}</Text>
      </Pressable>
      <ModeSeg value={project.mode} label={`${project.name}: ${m.dream_mode()}`} onPick={onMode} />
      <Toggle value={project.enabled} label={project.name} onChange={onEnabled} />
    </View>
  );
}

/** Chave | Conta compacto; `null` = nenhum aceso (os visíveis pagam de jeitos diferentes). */
function ModeSeg({ value, onPick, label, disabled }: { value: DreamMode | null; onPick: (mode: DreamMode) => void; label: string; disabled?: boolean }) {
  const p = usePalette();
  return (
    <View style={[styles.mini, { backgroundColor: p.canvas, borderColor: p.line }, disabled && styles.dim]} accessibilityRole="radiogroup" accessibilityLabel={label}>
      {DREAM_MODES.map((mode) => <ModeButton key={mode} on={value === mode} text={modeLabel(mode)} disabled={disabled}
        onPress={() => { if (value !== mode) { haptic.selection(); onPick(mode); } }} />)}
    </View>
  );
}

function ModeButton({ on, text, onPress, disabled }: { on: boolean; text: string; onPress: () => void; disabled?: boolean }) {
  const p = usePalette();
  const reduced = useReducedMotion();
  const lit = useSharedValue(on ? 1 : 0);
  const press = useSharedValue(1);
  useEffect(() => { lit.value = withTiming(on ? 1 : 0, { duration: reduced ? 0 : 160, easing: EASE_OUT }); }, [on, reduced, lit]);
  const fill = useAnimatedStyle(() => ({ opacity: lit.value }));
  const scale = useAnimatedStyle(() => ({ transform: [{ scale: press.value }] }));
  return (
    <Pressable onPress={onPress} disabled={disabled} hitSlop={{ top: 8, bottom: 8, left: 2, right: 2 }} accessibilityRole="radio" accessibilityLabel={text}
      accessibilityState={{ checked: on, selected: on, disabled: !!disabled }}
      onPressIn={() => { if (!reduced) press.value = withTiming(0.94, { duration: 90 }); }}
      onPressOut={() => { press.value = withTiming(1, { duration: reduced ? 0 : 160, easing: EASE_OUT }); }}>
      <Animated.View style={[styles.miniBtn, scale]}>
        <Animated.View style={[styles.miniFill, { backgroundColor: p.s3, borderColor: p.line2 }, fill]} />
        <Text style={[styles.miniText, { color: on ? p.ink : p.sub }]}>{text}</Text>
      </Animated.View>
    </Pressable>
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
  search: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], borderRadius: theme.base.radius.md, borderWidth: 1,
    paddingHorizontal: theme.base.space[3], minHeight: 44 },
  input: { flex: 1, fontSize: theme.base.text.sm, paddingVertical: theme.base.space[2] },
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
  mini: { flexDirection: 'row', padding: theme.base.space[0.5], gap: theme.base.space[0.5], borderRadius: theme.base.radius.sm, borderWidth: 1 },
  miniBtn: { minHeight: 28, paddingHorizontal: theme.base.space[2], alignItems: 'center', justifyContent: 'center' },
  miniFill: { position: 'absolute', top: 0, left: 0, right: 0, bottom: 0, borderRadius: theme.base.radius.sm - 3, borderWidth: 1 },
  miniText: { fontSize: theme.base.text.xs },
  dim: { opacity: 0.45 },
}));
