import { useCallback, useEffect, useRef, useState } from 'react';
import { Pressable, ScrollView, Text, TextInput, View } from 'react-native';
import * as Clipboard from 'expo-clipboard';
import { KeyboardAvoidingView } from 'react-native-keyboard-controller';
import { StyleSheet } from 'react-native-unistyles';
import {
  errorText, memoryClaudeImport, memoryClaudeSources, memoryPlace, memoryPlaceName, type MemoryClaudeGroup, type MemoryPlaceId,
  type MemoryPlaces, type MemoryPreview, type Server,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { Sheet } from '../../ui/Sheet';
import { Icon } from '../../ui/Icon';
import { toast } from '../../ui/Toast';
import { haptic } from '../../ui/haptics';
import { usePalette } from '../assistant/AssistantPageParts';
import { keptClear, keptGet, keptSet, serverScope, useKept, useKeptPage } from '../config/keptState';
import { ChoiceSheet, useSheet } from './MemorySheets';
import { CLAUDE_BRAND, Group, Pill, Row, Section, StateRow } from './pageParts';
import {
  claudeEntered, claudeLeftOut, claudeNewNotes, claudeSummary, importTargets, keepLeftOut, leftOutText, undoLeft, undoTargets, undoText,
  type LeftOut, type UndoLeft, type UndoTarget,
} from './transferModel';

type Sources = { kind: 'loading' } | { kind: 'error'; text: string } | { kind: 'ok'; groups: MemoryClaudeGroup[] };
// O andamento da folha de colar, à parte do rascunho (`markdown`, `topic`), que só sai quando entra inteiro na memória.
const PASTE_FLOW = ['open', 'step', 'chosen', 'busy', 'error'];

/** O que não voltou no Desfazer e o que ficou fora da importação: fixos no bloco até resolver ou dispensar. */
interface UndoPending { left: UndoLeft[]; busy: boolean }
const NO_UNDO: UndoPending = { left: [], busy: false };
const NONE_LEFT_OUT: LeftOut[][] = [];
const useTransferNotices = (server: Server) => {
  const page = useKeptPage('memory-transfer', serverScope(server));
  return { undoKey: page('undo'), skippedKey: page('skipped') };
};

/** Desfaz cada lote por si; o que não voltou fica em `undoKey`, para tentar de novo só ele. */
async function undoBatches(server: Server, targets: UndoTarget[], undoKey: string, onDone: () => void) {
  keptSet<UndoPending>(undoKey, (was) => ({ ...was, busy: true }), NO_UNDO);
  const left = undoLeft(targets, await Promise.allSettled(targets.map((t) => memoryPlace(server, t.place).undo(t.batch))));
  keptSet<UndoPending>(undoKey, (was) => {
    // Um lote de outra importação que já esperava continua esperando.
    const others = was.left.filter((w) => !targets.some((t) => t.batch === w.batch));
    return { left: [...others, ...left], busy: false };
  }, NO_UNDO);
  onDone();
  if (left.length) toast.erro(undoText(left));
  else toast.ok(m.mobile_memory_undone());
}

/** "Trazer e levar": memórias do Claude Code, colar Markdown num lugar e exportar um lugar em Markdown. */
export function MemoryTransferBlock({ server, places, onChanged }: { server: Server; places: MemoryPlaces; onChanged: () => void }) {
  const [sources, setSources] = useState<Sources>({ kind: 'loading' });
  const claude = useSheet<true>();
  const paste = useSheet<true>();
  const exporting = useSheet<true>();
  // A folha de colar volta aberta, com a importação em curso ou como ela terminou.
  const pasteKey = useKeptPage('memory-paste', serverScope(server));
  const [pasteOpen, setPasteOpen] = useKept(pasteKey('open'), false);
  useEffect(() => { if (pasteOpen && !paste.value) paste.show(true); }, [pasteOpen, paste.value, paste.show]);
  // Fechada sem nada em curso, abre limpa da próxima vez; o rascunho fica.
  const leavePaste = () => {
    if (keptGet(pasteKey('busy'), false)) setPasteOpen(false);
    else for (const field of PASTE_FLOW) keptClear(pasteKey(field));
  };
  const { undoKey, skippedKey } = useTransferNotices(server);
  const [undo, setUndo] = useKept(undoKey, NO_UNDO);
  const [leftOut, setLeftOut] = useKept(skippedKey, NONE_LEFT_OUT);
  const seq = useRef(0);
  const load = useCallback(() => {
    const id = ++seq.current;
    setSources({ kind: 'loading' });
    memoryClaudeSources(server).then((d) => { if (id === seq.current) setSources({ kind: 'ok', groups: d.groups }); },
      (e: unknown) => { if (id === seq.current) setSources({ kind: 'error', text: errorText(e) }); });
  }, [server]);
  useEffect(() => { load(); return () => { ++seq.current; }; }, [load]);

  const targets = importTargets(places);
  const doExport = async (place: MemoryPlaceId) => {
    const name = memoryPlaceName(place, places.projects);
    try {
      const { markdown } = await memoryPlace(server, place).export();
      await Clipboard.setStringAsync(markdown);
      toast.ok(m.mobile_memory_export_done({ name }));
    } catch (e) {
      toast.erro(errorText(e));
    }
  };

  const claudeText = sources.kind === 'loading' ? m.mobile_memory_claude_looking() : sources.kind === 'error' ? sources.text
    : sources.groups.length ? claudeSummary(sources.groups) : m.mobile_memory_claude_none();
  return (
    <Section title={m.mobile_memory_transfer()}>
      <Group>
        <Row glyph="✳" iconColor={CLAUDE_BRAND} title={m.mobile_memory_claude()} description={claudeText} chevron
          disabled={sources.kind !== 'ok' || !sources.groups.length} onPress={() => claude.show(true)} />
        <Row glyph="M↓" title={m.mobile_memory_paste()} chevron onPress={() => { setPasteOpen(true); paste.show(true); }} />
        <Row glyph="⤓" title={m.mobile_memory_export()} chevron onPress={() => exporting.show(true)} />
      </Group>
      {sources.kind === 'error' ? <StateRow error text={sources.text} retryLabel={m.lista_tentar_novamente()} onRetry={load} /> : null}
      {leftOut.map((items, i) => <View key={i} style={styles.notice}>
        <StateRow error text={leftOutText(items)} dismissLabel={m.session_dismiss()} onDismiss={() => setLeftOut((all) => all.filter((x) => x !== items))} />
      </View>)}
      {undo.left.length ? <View style={styles.notice}>
        <StateRow error text={undoText(undo.left)} retryLabel={m.mobile_memory_undo()}
          onRetry={undo.busy ? undefined : () => { void undoBatches(server, undo.left, undoKey, onChanged); }}
          dismissLabel={m.session_dismiss()} onDismiss={undo.busy ? undefined : () => setUndo(NO_UNDO)} />
      </View> : null}
      {claude.value && sources.kind === 'ok' ? <Sheet open={claude.open} onDismiss={claude.gone} sizes={['large']} scrollable>
        <ClaudeImport server={server} groups={sources.groups} onClose={claude.close} onDone={() => { load(); onChanged(); }} />
      </Sheet> : null}
      {paste.value ? <Sheet open={paste.open} onDismiss={() => { leavePaste(); paste.gone(); }} sizes={['large']} scrollable>
        <PasteImport server={server} places={places} onClose={() => { leavePaste(); paste.close(); }} onDone={onChanged} />
      </Sheet> : null}
      {exporting.value ? <ChoiceSheet open={exporting.open} onClose={exporting.close} onGone={exporting.gone} title={m.mobile_memory_export_where()}
        options={targets.map((t) => ({ id: t.place, title: t.name, subtitle: t.hint, selected: false }))}
        onPick={(id) => void doExport(id as MemoryPlaceId)} /> : null}
    </Section>
  );
}

/** Linha marcável das folhas de importação. */
function Check({ on, title, detail, disabled, onPress }: { on: boolean; title: string; detail?: string; disabled?: boolean; onPress: () => void }) {
  const p = usePalette();
  return (
    <Pressable onPress={() => { haptic.selection(); onPress(); }} disabled={disabled} accessibilityRole="checkbox" accessibilityLabel={title}
      accessibilityHint={detail} accessibilityState={{ checked: on, disabled: !!disabled }}
      style={({ pressed }) => [styles.check, pressed && { backgroundColor: p.s2 }, disabled && styles.off]}>
      <View style={[styles.box, { borderColor: on ? p.acc : p.line2, backgroundColor: on ? p.acc : 'transparent' }]}>
        {on ? <Icon name="Check" size={13} color={p.onAcc} /> : null}
      </View>
      <Text style={[styles.checkText, { color: p.ink }]}>{title}</Text>
      {detail ? <Text style={[styles.checkDetail, { color: p.ter }]}>{detail}</Text> : null}
    </Pressable>
  );
}

function ClaudeImport({ server, groups, onClose, onDone }: { server: Server; groups: MemoryClaudeGroup[]; onClose: () => void; onDone: () => void }) {
  const p = usePalette();
  // Marcados de saída: os projetos que ainda têm nota nova.
  const [chosen, setChosen] = useState(() => new Set(groups.filter((g) => claudeNewNotes(g) > 0).map((g) => g.project_id)));
  const [busy, setBusy] = useState(false);
  const { undoKey, skippedKey } = useTransferNotices(server);
  const run = async () => {
    const picked = groups.filter((g) => chosen.has(g.project_id));
    const sources = picked.flatMap((g) => g.sources.map((s) => s.source_id));
    setBusy(true);
    try {
      const result = await memoryClaudeImport(server, sources);
      onClose();
      onDone();
      const left = claudeLeftOut(result, picked);
      keptSet<LeftOut[][]>(skippedKey, (was) => keepLeftOut(was, left, claudeEntered(picked, left)), NONE_LEFT_OUT);
      const undo = undoTargets(result);
      toast.notice(m.mobile_memory_imported({ n: result.imported_notes }), m.mobile_memory_claude_imported_body(), undo.length ? {
        label: m.mobile_memory_undo(),
        onPress: () => { void undoBatches(server, undo, undoKey, onDone); },
      } : undefined);
    } catch (e) {
      toast.erro(errorText(e));
    } finally {
      setBusy(false);
    }
  };
  const count = chosen.size;
  return (
    <ScrollView contentContainerStyle={styles.sheet} nestedScrollEnabled>
      <Text style={[styles.title, { color: p.ink }]} accessibilityRole="header">{m.mobile_memory_claude()}</Text>
      <Text style={[styles.text, { color: p.sub }]}>{m.mobile_memory_claude_hint()}</Text>
      <Group>
        {groups.map((g) => {
          const fresh = claudeNewNotes(g);
          const accounts = [...new Set(g.sources.map((s) => s.account))].join(', ');
          return <Check key={g.project_id || g.project_label} on={chosen.has(g.project_id)} disabled={busy || fresh <= 0}
            title={accounts ? `${g.project_label} · ${accounts}` : g.project_label}
            detail={fresh <= 0 ? m.mobile_memory_claude_done() : g.existing_notes
              ? m.mobile_memory_claude_new_existing({ n: fresh, existing: g.existing_notes }) : m.mobile_memory_claude_new({ n: fresh })}
            onPress={() => setChosen((s) => { const next = new Set(s); if (next.has(g.project_id)) next.delete(g.project_id); else next.add(g.project_id); return next; })} />;
        })}
      </Group>
      <View style={styles.buttons}>
        <Pill label={m.comum_cancelar()} onPress={onClose} />
        <Pill label={count ? (count === 1 ? m.mobile_memory_claude_import_one() : m.mobile_memory_claude_import({ n: count })) : m.mobile_memory_claude_pick()}
          primary disabled={busy || !count} onPress={() => void run()} />
      </View>
    </ScrollView>
  );
}

type PasteStep = { step: 'where' } | { step: 'text'; place: MemoryPlaceId } | { step: 'review'; place: MemoryPlaceId; preview: MemoryPreview };

/** Colar Markdown: o lugar, o texto e a revisão do que entra. */
function PasteImport({ server, places, onClose, onDone }: { server: Server; places: MemoryPlaces; onClose: () => void; onDone: () => void }) {
  const p = usePalette();
  // O texto colado e o tema voltam com a folha até entrarem inteiros na memória; a etapa, a escolha, a importação em curso e o
  // erro dela também, para sair e voltar mostrar como ela está ou como terminou.
  const draft = useKeptPage('memory-paste', serverScope(server));
  const [state, setState] = useKept<PasteStep>(draft('step'), { step: 'where' });
  const [markdown, setMarkdown] = useKept(draft('markdown'), '');
  const [topic, setTopic] = useKept(draft('topic'), '');
  const [chosenIds, setChosenIds] = useKept<string[]>(draft('chosen'), []);
  const chosen = new Set(chosenIds);
  const toggleChosen = (id: string) => setChosenIds((ids) => (ids.includes(id) ? ids.filter((x) => x !== id) : [...ids, id]));
  const [busy, setBusy] = useKept(draft('busy'), false);
  const [error, setError] = useKept(draft('error'), '');
  const { undoKey, skippedKey } = useTransferNotices(server);
  const source = () => ({ markdown, ...(state.step !== 'where' && state.place === 'conhecimento' ? { topic: topic.trim() } : {}) });

  if (state.step === 'where') {
    return <ScrollView contentContainerStyle={styles.sheet} nestedScrollEnabled>
      <Text style={[styles.title, { color: p.ink }]} accessibilityRole="header">{m.mobile_memory_paste_where()}</Text>
      <Group>
        {importTargets(places).map((t) => <Row key={t.place} title={t.name} description={t.hint} chevron
          onPress={() => setState({ step: 'text', place: t.place })} />)}
      </Group>
    </ScrollView>;
  }
  const name = memoryPlaceName(state.place, places.projects);
  const api = memoryPlace(server, state.place);
  const review = async () => {
    if (!markdown.trim()) { toast.erro(m.mobile_memory_paste_empty()); return; }
    if (state.place === 'conhecimento' && !topic.trim()) { toast.erro(m.mobile_memory_topic_required()); return; }
    setBusy(true);
    setError('');
    try {
      const preview = await api.preview(source());
      setChosenIds(preview.entries.map((e) => e.id));
      setState({ step: 'review', place: state.place, preview });
    } catch (e) {
      setError(errorText(e));
      toast.erro(errorText(e));
    } finally {
      setBusy(false);
    }
  };
  const importNow = async () => {
    if (state.step !== 'review') return;
    setBusy(true);
    setError('');
    const sent = { markdown, topic };
    const { place } = state;
    // No Conhecimento o ID da nota leva o tema: o mesmo título noutro tema é outra nota.
    const target = place === 'conhecimento' ? `${place}/${topic.trim()}` : place;
    const titles = new Set(state.preview.entries.filter((e) => chosen.has(e.id)).map((e) => e.title));
    try {
      const { batch, imported, skipped_notes } = await api.import(source(), state.preview.digest, [...chosen]);
      const left = (skipped_notes ?? []).map((note): LeftOut => ({ place: target, label: name, sources: [], note }));
      const kept = keepLeftOut(keptGet(skippedKey, NONE_LEFT_OUT), left,
        (x) => !x.sources.length && x.place === target && !!x.note && titles.has(x.note.file));
      keptSet(skippedKey, kept, NONE_LEFT_OUT);
      // O rascunho só sai sem nota colada esperando: ele pode ser a única cópia dela, e importar de novo não duplica. O que a
      // pessoa editou enquanto a importação corria também fica.
      const waiting = kept.some((items) => items.some((x) => !x.sources.length));
      if (!waiting && keptGet(draft('markdown'), '') === sent.markdown && keptGet(draft('topic'), '') === sent.topic) keptClear(draft(''));
      else for (const field of PASTE_FLOW) keptClear(draft(field));
      onClose();
      onDone();
      toast.notice(m.mobile_memory_imported_in({ n: imported, name }), '', batch ? {
        label: m.mobile_memory_undo(),
        onPress: () => { void undoBatches(server, [{ place, batch }], undoKey, onDone); },
      } : undefined);
    } catch (e) {
      setError(errorText(e));
      toast.erro(errorText(e));
      setBusy(false);
    }
  };
  return (
    <KeyboardAvoidingView behavior="padding" automaticOffset style={styles.flex}>
      <ScrollView contentContainerStyle={styles.sheet} nestedScrollEnabled keyboardShouldPersistTaps="handled" keyboardDismissMode="on-drag">
        <Text style={[styles.title, { color: p.ink }]} accessibilityRole="header">{m.mobile_memory_paste_into({ name })}</Text>
        {state.step === 'text' ? <>
          {state.place === 'conhecimento' ? <TextInput value={topic} onChangeText={setTopic} placeholder={m.mobile_memory_topic_title()}
            placeholderTextColor={p.ter} autoCapitalize="none" accessibilityLabel={m.mobile_memory_topic_title()}
            style={[styles.field, { backgroundColor: p.s2, color: p.ink }]} /> : null}
          <TextInput value={markdown} onChangeText={setMarkdown} multiline textAlignVertical="top" placeholder={m.mobile_memory_paste_placeholder()}
            placeholderTextColor={p.ter} accessibilityLabel={m.mobile_memory_paste()} style={[styles.field, styles.area, { backgroundColor: p.s2, color: p.ink }]} />
          {error ? <StateRow error text={error} /> : null}
          <View style={styles.buttons}>
            <Pill label={m.comum_cancelar()} onPress={onClose} />
            <Pill label={m.mobile_memory_paste_review()} primary disabled={busy || !markdown.trim()} onPress={() => void review()} />
          </View>
        </> : <>
          <Text style={[styles.text, { color: p.sub }]}>{m.mobile_memory_paste_found({ n: state.preview.entries.length })}</Text>
          {state.preview.entries.length ? <Group>
            {state.preview.entries.map((e) => <Check key={e.id} on={chosen.has(e.id)} title={e.title} disabled={busy}
              onPress={() => toggleChosen(e.id)} />)}
          </Group> : <StateRow text={m.mobile_memory_paste_nothing()} />}
          {error ? <StateRow error text={error} /> : null}
          <View style={styles.buttons}>
            <Pill label={m.comum_cancelar()} onPress={onClose} />
            <Pill label={m.mobile_memory_paste_import()} primary disabled={busy || !chosen.size} onPress={() => void importNow()} />
          </View>
        </>}
      </ScrollView>
    </KeyboardAvoidingView>
  );
}

const styles = StyleSheet.create((theme) => ({
  flex: { flex: 1 },
  sheet: { paddingHorizontal: theme.base.space[4], paddingBottom: theme.base.space[10], gap: theme.base.space[2] },
  title: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold },
  text: { fontSize: theme.base.text.xs, lineHeight: 18 },
  notice: { marginTop: theme.base.space[2] },
  buttons: { flexDirection: 'row', gap: theme.base.space[2], marginTop: theme.base.space[2] },
  check: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], minHeight: 48, paddingHorizontal: theme.base.space[3],
    paddingVertical: theme.base.space[2] },
  box: { width: 22, height: 22, borderRadius: theme.base.radius.xs, borderWidth: 1.5, alignItems: 'center', justifyContent: 'center' },
  checkText: { flex: 1, fontSize: theme.base.text.sm },
  checkDetail: { fontSize: theme.base.text.xs, maxWidth: '45%', textAlign: 'right' },
  off: { opacity: 0.45 },
  field: { minHeight: 44, borderRadius: theme.base.radius.md, paddingHorizontal: theme.base.space[3], fontSize: theme.base.text.sm },
  area: { minHeight: 200, paddingTop: theme.base.space[3] },
}));
