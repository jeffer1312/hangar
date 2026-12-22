import { useEffect, useMemo, useRef, useState } from 'react';
import { Pressable, Text, View } from 'react-native';
import { useRouter } from 'expo-router';
import { StyleSheet } from 'react-native-unistyles';
import {
  DREAM_FIRST_PAGE, DREAM_MODES, DREAM_MORE_PAGE, boldParts, dreamAllSummary, dreamDoneText, dreamErrorText, dreamFolderNames, dreamLastText,
  dreamModeLabel, dreamRowState, intlLocale, isDreaming, newDreamProjectsText, putDreamConfig, sharedDreamNames, splitDreamProjects,
  tildePath, visibleDreamProjects, type DreamConfigPatch, type DreamFilter, type DreamMode, type DreamProject,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { Icon } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { Toggle, usePalette } from '../assistant/AssistantPageParts';
import type { Dream } from '../dream/useDream';
import { ChoiceSheet, useSheet } from './MemorySheets';
import { MEMORY_ROUTES } from './memoryRoutes';
import { Foot, Group, LinkRow, Row, SearchBox, Seg, StateRow, Switch, Value } from './pageParts';
import { useProjectChanges } from './useProjectChanges';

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
  const { projects, change } = useProjectChanges(d);
  const [newDraft, setNewDraft] = useState<NewProjects | null>(null);
  // Como em `useProjectChanges`: qual envio é dono da mudança otimista e quantas leituras havia quando ele respondeu.
  const newSeq = useRef(0);
  const newOwner = useRef(0);
  const newConfirmed = useRef<{ token: number; wrote: number } | null>(null);
  const { status, config, dreamer, busy, reads } = d;
  const { main, outside } = useMemo(() => splitDreamProjects(projects), [projects]);
  const shared = useMemo(() => sharedDreamNames(projects), [projects]);
  const { visible, all, ids } = useMemo(() => {
    const list = visibleDreamProjects(main, filter, query);
    return { visible: list, all: dreamAllSummary(list), ids: list.map((x) => x.id) };
  }, [main, filter, query]);
  useEffect(() => {
    const c = newConfirmed.current;
    if (!c) return;
    const mine = newOwner.current === c.token;
    if (mine && reads.current <= c.wrote) return;
    newConfirmed.current = null;
    if (mine) { setNewDraft(null); newOwner.current = 0; }
  }, [config, reads]);
  if (!status || !config) return null;

  const changeNew = (next: NewProjects) => {
    if (!dreamer || busy) return;
    const token = ++newSeq.current;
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
  // Servidor sem os campos de projetos novos ou de pastas: a linha de cada um não aparece. Sem projeto ainda, só elas e a dica.
  const hasNew = typeof config.new_projects_enabled === 'boolean';
  const folders = config.project_folders;
  const hasProjects = main.length > 0;
  if (!hasNew && !status.projects.length) return <StateRow text={m.mobile_memory_dream_empty_on()} />;
  const newOn = newDraft?.new_projects_enabled ?? config.new_projects_enabled;
  const newMode = newDraft?.new_projects_mode ?? config.new_projects_mode ?? 'key';
  const page = visible.slice(0, shown);
  const rest = visible.length - page.length;
  const live = d.progress ?? d.finished;
  const running = isDreaming(d);
  const allTitle = !filtered ? m.mobile_memory_dream_all_title() : visible.length === 1 ? m.mobile_memory_dream_all_filtered_one()
    : m.mobile_memory_dream_all_filtered({ n: visible.length });
  const foldersText = folders?.length ? dreamFolderNames(folders) : m.dream_folders_none();
  const picking = payer.value;
  const picked = !picking ? null : picking.of === 'all' ? { title: allTitle, mode: all.mode, pick: (mode: DreamMode) => change(ids, { mode }, dreamDoneText({ mode }, ids.length)) }
    : picking.of === 'new' ? { title: m.mobile_memory_dream_new_title(), mode: newMode, pick: (mode: DreamMode) => changeNew({ new_projects_mode: mode }) }
    : { title: picking.project.name, mode: projects.find((x) => x.id === picking.project.id)?.mode ?? null,
      pick: (mode: DreamMode) => change([picking.project.id], { mode }) };

  return (
    <View style={styles.block}>
      {running ? <Foot>{m.mobile_memory_dream_running_note()}</Foot> : null}
      {folders ? <Group>
        <Row icon="Folder" accent title={m.dream_folders_title()} description={foldersText} label={`${m.dream_folders_title()}. ${foldersText}`} chevron
          right={folders.length ? null : <Value text={m.dream_folders_pick()} />} onPress={() => router.push(MEMORY_ROUTES.folders as never)} />
      </Group> : null}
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
            <Text style={[styles.rowLine, { color: p.ter }]}>{newDreamProjectsText(!!newOn, !!folders?.length)}</Text>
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
            const line = row ? row.text : dreamLine(x);
            const error = row?.tone === 'error' || (!row && !!x.last_error);
            return <ProjectRow key={x.id} project={x} path={shared.has(x.name) && x.path ? tildePath(x.path) : ''} line={line} error={error} locked={running}
              onPay={() => payer.show({ of: 'one', project: x })} onEnabled={(enabled) => change([x.id], { enabled })} />;
          })}
          {rest > 0 ? <LinkRow label={m.mobile_memory_dream_more({ n: rest })} onPress={() => setShown((n) => n + DREAM_MORE_PAGE)} /> : null}
        </Group> : <Text style={[styles.empty, { color: p.ter }]}>{filter === 'on' && !query.trim() ? m.mobile_memory_dream_empty_on() : m.mobile_memory_dream_empty()}</Text>}
      </> : outside.length ? <Text style={[styles.empty, { color: p.ter }]}>{m.dream_folders_none_inside()}</Text> : null}
      {/* Sem projeto na lista, o campo de busca some: o texto que ficou nele não esconde esta linha. */}
      {folders?.length && outside.length && (!hasProjects || !query.trim()) ? <Group plain>
        <Row title={m.dream_folders_outside()} description={m.dream_folders_outside_hint()} chevron right={<Value text={outside.length.toLocaleString(intlLocale())} />}
          label={`${m.dream_folders_outside()}. ${outside.length}`} onPress={() => router.push(MEMORY_ROUTES.outside as never)} />
      </Group> : null}
      {picked ? <PayerSheet sheet={payer} title={picked.title} mode={picked.mode} onPick={picked.pick} /> : null}
    </View>
  );
}

/** O último sonho do projeto, a falha dele ou que ele sonha na próxima noite. */
export const dreamLine = (x: DreamProject) => (x.last_error ? dreamErrorText(x.last_error)
  : x.enabled && !x.last_dream_at ? m.mobile_memory_dream_next_night() : dreamLastText(x.last_dream_at, x.last_cost_usd));

/** Folha de quem paga: a chave de API ou a assinatura. */
export function PayerSheet({ sheet, title, mode, onPick }: {
  sheet: { open: boolean; close: () => void; gone: () => void }; title: string; mode: DreamMode | null; onPick: (mode: DreamMode) => void;
}) {
  return <ChoiceSheet open={sheet.open} onClose={sheet.close} onGone={sheet.gone} title={`${m.dream_mode()}: ${title}`}
    options={DREAM_MODES.map((id) => ({ id, title: dreamModeLabel(id), selected: id === mode,
      subtitle: id === 'account' ? m.mobile_memory_pay_subscription_hint() : m.mobile_memory_pay_api_hint() }))}
    onPick={(id) => onPick(id as DreamMode)} />;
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

/** Linha do projeto: nome (abre a tela dele), a pasta quando o nome se repete, a frase de baixo, quem paga e o interruptor. */
export function ProjectRow({ project, path, line, error, locked, onPay, onEnabled }: {
  project: DreamProject; path: string; line: string; error?: boolean; locked: boolean; onPay: () => void; onEnabled: (on: boolean) => void;
}) {
  const p = usePalette();
  const router = useRouter();
  const onOpen = () => router.push({ pathname: '/config/memoria-project', params: { id: project.id } } as never);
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
