import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { Alert, Pressable, ScrollView, Text, TextInput, View } from 'react-native';
import * as Clipboard from 'expo-clipboard';
import { Stack, useRouter } from 'expo-router';
import { EnrichedMarkdownText } from 'react-native-enriched-markdown';
import { KeyboardAvoidingView } from 'react-native-keyboard-controller';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import {
  errorText, memoryCorrection, memoryEvidenceText, memoryPlace, memoryUsesText, teamDraftExists, type MemoryHistory, type MemoryNote, type MemoryPlaceId, type MemoryPlaceRead,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { mkMarkdownStyle } from '../../chat/AssistantBubble';
import { onMarkdownLinkPress } from '../../chat/openTextLink';
import { Sheet } from '../../ui/Sheet';
import { toast } from '../../ui/Toast';
import { Pagina } from '../config/Pagina';
import { usePalette } from '../assistant/AssistantPageParts';
import { useSheet } from './MemorySheets';
import { Foot, Group, HoldBar, Pill, Row, StateRow, Switch, Tag, WeekBars } from './pageParts';
import { kindTag, noteWhen, relativeFile, validFor } from './notesModel';
import { useMemoryServer } from './useMemoryPage';

type Load = { kind: 'loading' } | { kind: 'error'; text: string } | { kind: 'ok'; data: MemoryPlaceRead };
const conflict = (e: unknown) => (e as { status?: number } | null)?.status === 409 || (e as { code?: string } | null)?.code === 'memory_conflict';

/** A nota aberta: texto, de onde veio, arquivo, para quem vale e uso; corrigir, fixar, histórico, compartilhar e esquecer. */
// `serverId` prende a nota ao servidor de onde ela veio (a folha da ferramenta no chat); sem ele, vale o ativo.
export function NotePage({ place, id, name, dir, team, serverId }: { place: MemoryPlaceId; id: string; name: string; dir?: string; team?: boolean; serverId?: string }) {
  const router = useRouter();
  const p = usePalette();
  const { theme } = useUnistyles();
  const server = useMemoryServer(serverId);
  const api = useMemo(() => (server ? memoryPlace(server, place) : null), [server, place]);
  const project = place.startsWith('projeto:');
  const [load, setLoad] = useState<Load>({ kind: 'loading' });
  const [busy, setBusy] = useState(false);
  // A folha guarda a nota lida ao abrir: depois de um conflito, gravar de novo volta a conflitar em vez de sobrescrever.
  const edit = useSheet<MemoryNote>();
  const history = useSheet<true>();
  const share = useSheet<true>();
  const seq = useRef(0);

  const read = useCallback(async (quiet = false) => {
    if (!api) return;
    const n = ++seq.current;
    if (!quiet) setLoad({ kind: 'loading' });
    try {
      const data = await api.read(id);
      if (n === seq.current) setLoad({ kind: 'ok', data });
    } catch (e) {
      if (n === seq.current) setLoad({ kind: 'error', text: errorText(e) });
    }
  }, [api, id]);
  useEffect(() => { void read(); }, [read]);

  /** Uma ação por vez; revisão velha relê a nota e avisa, em vez de gravar por cima. */
  const act = async (run: () => Promise<unknown>, ok?: string) => {
    setBusy(true);
    try {
      await run();
      if (ok) toast.ok(ok);
      return true;
    } catch (e) {
      if (conflict(e)) { toast.erro(m.memory_beta_conflict()); void read(true); } else toast.erro(errorText(e));
      return false;
    } finally {
      setBusy(false);
    }
  };

  if (load.kind !== 'ok') {
    return <Pagina>
      <Stack.Screen options={{ title: name }} />
      {!server && serverId ? <StateRow error text={m.chat_servidor_removido()} />
        : load.kind === 'loading' ? <StateRow text={m.comum_carregando()} />
        : <StateRow error text={load.text} retryLabel={m.lista_tentar_novamente()} onRetry={() => void read()} />}
    </Pagina>;
  }
  const { note, file, uses } = load.data;
  const tag = kindTag(note.kind);
  const opened = edit.value;
  const pin = (pinned: boolean) => void act(async () => {
    const saved = await api!.pin(note, pinned);
    setLoad({ kind: 'ok', data: { ...load.data, note: saved.note } });
  }, pinned ? m.mobile_memory_pin_on() : m.mobile_memory_pin_off());
  const forget = () => void act(async () => {
    await api!.forget(note);
    toast.ok(m.mobile_memory_forgotten());
    router.back();
  });
  const confirmForget = () => Alert.alert(m.mobile_memory_forget_title(), m.mobile_memory_forget_foot(), [
    { text: m.comum_cancelar(), style: 'cancel' },
    { text: m.mobile_memory_forget_confirm(), style: 'destructive', onPress: forget },
  ]);
  const doShare = async (replace: boolean): Promise<void> => {
    if (!server || !project) return;
    setBusy(true);
    try {
      await memoryPlace(server, place as `projeto:${string}`).share(note.id, replace);
      share.close();
      toast.ok(m.mobile_memory_share_done());
    } catch (e) {
      if (!replace && teamDraftExists(e)) {
        // O projeto já tem um rascunho na equipe: trocar só com a pessoa dizendo.
        Alert.alert(m.mobile_memory_share_replace_title(), m.mobile_memory_share_replace_body(), [
          { text: m.comum_cancelar(), style: 'cancel' },
          { text: m.mobile_memory_share_replace(), style: 'destructive', onPress: () => void doShare(true) },
        ]);
      } else toast.erro(errorText(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Pagina>
      <Stack.Screen options={{ title: name }} />
      <View style={styles.head}>
        <View style={styles.tags}>
          <Tag text={tag.text} tone={tag.tone} />
          {note.pinned ? <Tag text={m.mobile_memory_pinned()} tone="accent" /> : null}
        </View>
        <Text selectable style={[styles.h2, { color: p.ink }]} accessibilityRole="header">{note.title}</Text>
        <EnrichedMarkdownText markdown={note.body} markdownStyle={mkMarkdownStyle(theme)} flavor="github" onLinkPress={onMarkdownLinkPress} />
      </View>
      <Group>
        <Row title={m.mobile_memory_from()} description={memoryEvidenceText(note.evidence)} />
        <Row title={m.mobile_memory_file()} description={relativeFile(file, dir)}
          right={<Pressable hitSlop={12} accessibilityRole="button" accessibilityLabel={m.mobile_memory_copy_file()}
            onPress={() => { Clipboard.setStringAsync(file).then(() => toast.ok(m.mobile_memory_copied()), () => toast.erro(m.erro_desconhecido())); }}>
            <Text style={[styles.link, { color: p.acc2 }]}>{m.mobile_memory_copy()}</Text>
          </Pressable>} />
        <Row title={m.mobile_memory_valid_for()} description={validFor(place, name)} />
        <Row title={m.mobile_memory_use()} description={memoryUsesText(uses)}
          below={uses.reads ? <View style={styles.spark}><WeekBars days={uses.days} /></View> : null} />
      </Group>
      <Group>
        <Row icon="PenLine" accent title={m.mobile_memory_correct()} description={m.mobile_memory_correct_hint()} chevron disabled={busy}
          onPress={() => edit.show(note)} />
        <Row title={m.mobile_memory_pin()} description={m.mobile_memory_pin_hint()}
          right={<Switch value={note.pinned} label={m.mobile_memory_pin()} disabled={busy} onChange={pin} />} />
        <Row title={m.mobile_memory_history()} chevron disabled={busy}
          description={note.revision === 1 ? m.mobile_memory_versions_one() : m.mobile_memory_versions({ n: note.revision })}
          onPress={() => history.show(true)} />
        {project && team ? <Row icon="Users" accent title={m.mobile_memory_share()} description={m.mobile_memory_share_hint()} chevron
          disabled={busy} onPress={() => share.show(true)} /> : null}
      </Group>
      <View>
        <HoldBar label={m.mobile_memory_hold_forget()} disabled={busy} onDone={forget} onConfirm={confirmForget} />
        <Foot>{m.mobile_memory_forget_foot()}</Foot>
      </View>
      {opened ? <EditSheet open={edit.open} note={opened} busy={busy} onClose={edit.close} onGone={edit.gone}
        onSave={(title, body) => act(async () => {
          await api!.save(memoryCorrection(opened, title, body));
          await read(true);
        }, m.mobile_memory_corrected())} /> : null}
      {history.value ? <HistorySheet open={history.open} onGone={history.gone} load={() => api!.history(note.id)} /> : null}
      {share.value ? <Sheet open={share.open} onDismiss={share.gone}>
        <View style={styles.sheet}>
          <Text style={[styles.sheetTitle, { color: p.ink }]} accessibilityRole="header">{m.mobile_memory_share_title()}</Text>
          <Text style={[styles.sheetText, { color: p.sub }]}>{m.mobile_memory_share_body()}</Text>
          <View style={styles.buttons}>
            <Pill label={m.comum_cancelar()} onPress={share.close} />
            <Pill label={m.mobile_memory_share_create()} primary disabled={busy} onPress={() => void doShare(false)} />
          </View>
        </View>
      </Sheet> : null}
    </Pagina>
  );
}

/** Corrigir: título e texto; grava com a revisão lida, e a nota mudada por outro lado não é sobrescrita. */
function EditSheet({ open, note, busy, onSave, onClose, onGone }: {
  open: boolean; note: MemoryNote; busy: boolean; onSave: (title: string, body: string) => Promise<boolean>; onClose: () => void; onGone: () => void;
}) {
  const p = usePalette();
  const [title, setTitle] = useState(note.title);
  const [body, setBody] = useState(note.body);
  const ready = title.trim() && body.trim();
  return (
    <Sheet open={open} onDismiss={onGone} sizes={['large']}>
      <KeyboardAvoidingView behavior="padding" automaticOffset style={styles.flex}>
        <View style={styles.sheet}>
          <Text style={[styles.sheetTitle, { color: p.ink }]} accessibilityRole="header">{m.mobile_memory_correct()}</Text>
          <TextInput value={title} onChangeText={setTitle} accessibilityLabel={m.mobile_memory_edit_title()} placeholder={m.mobile_memory_edit_title()}
            placeholderTextColor={p.ter} style={[styles.field, { backgroundColor: p.s2, color: p.ink }]} />
          <TextInput value={body} onChangeText={setBody} multiline accessibilityLabel={m.mobile_memory_edit_body()} placeholder={m.mobile_memory_edit_body()}
            placeholderTextColor={p.ter} textAlignVertical="top" style={[styles.field, styles.area, { backgroundColor: p.s2, color: p.ink }]} />
          <Text style={[styles.sheetText, { color: p.ter }]}>{m.mobile_memory_correct_hint()}</Text>
          <View style={styles.buttons}>
            <Pill label={m.comum_cancelar()} onPress={onClose} />
            <Pill label={m.mobile_memory_save()} primary disabled={busy || !ready}
              onPress={() => { void onSave(title.trim(), body.trim()).then((ok) => { if (ok) onClose(); }); }} />
          </View>
        </View>
      </KeyboardAvoidingView>
    </Sheet>
  );
}

/** As versões da nota, da mais nova para a mais velha. */
function HistorySheet({ open, onGone, load }: { open: boolean; onGone: () => void; load: () => Promise<MemoryHistory> }) {
  const p = usePalette();
  const { theme } = useUnistyles();
  const [state, setState] = useState<{ kind: 'loading' } | { kind: 'error'; text: string } | { kind: 'ok'; notes: MemoryNote[]; unreadable: number[] }>({ kind: 'loading' });
  const loader = useRef(load);
  loader.current = load;
  const run = useCallback(() => {
    setState({ kind: 'loading' });
    loader.current().then((d) => setState({ kind: 'ok', notes: [...d.notes].sort((a, b) => b.revision - a.revision), unreadable: d.unreadable ?? [] }),
      (e: unknown) => setState({ kind: 'error', text: errorText(e) }));
  }, []);
  // Uma leitura por abertura: a folha monta ao abrir.
  useEffect(() => { run(); }, [run]);
  return (
    <Sheet open={open} onDismiss={onGone} sizes={['large']} scrollable>
      <ScrollView contentContainerStyle={styles.sheet} nestedScrollEnabled>
        <Text style={[styles.sheetTitle, { color: p.ink }]} accessibilityRole="header">{m.mobile_memory_history()}</Text>
        {state.kind === 'loading' ? <StateRow text={m.comum_carregando()} /> : null}
        {state.kind === 'error' ? <StateRow error text={state.text} retryLabel={m.lista_tentar_novamente()} onRetry={run} /> : null}
        {state.kind === 'ok' && !state.notes.length ? <StateRow text={m.mobile_memory_history_empty()} /> : null}
        {state.kind === 'ok' ? state.notes.map((n, i) => (
          <View key={n.revision} style={[styles.version, { backgroundColor: p.s1 }]}>
            <Text style={[styles.versionHead, { color: p.sub }]}>
              {[i === 0 && !state.unreadable.some((x) => x > n.revision) ? m.mobile_memory_version_current({ n: n.revision }) : m.mobile_memory_version({ n: n.revision }), noteWhen(n.updated_at)].join(' · ')}
            </Text>
            <Text style={[styles.versionTitle, { color: p.ink }]}>{n.title}</Text>
            <EnrichedMarkdownText markdown={n.body} markdownStyle={mkMarkdownStyle(theme)} flavor="github" onLinkPress={onMarkdownLinkPress} />
          </View>
        )) : null}
        {state.kind === 'ok' && state.unreadable.length ? <StateRow error text={m.memory_history_unreadable({ n: state.unreadable.join(', ') })} /> : null}
      </ScrollView>
    </Sheet>
  );
}

const styles = StyleSheet.create((theme) => ({
  flex: { flex: 1 },
  head: { gap: theme.base.space[2], marginHorizontal: theme.base.space[1.5] },
  tags: { flexDirection: 'row', gap: theme.base.space[1.5] },
  h2: { fontSize: theme.base.text.xl, fontWeight: theme.base.weight.bold, lineHeight: 28 },
  link: { fontSize: theme.base.text.xs },
  spark: { paddingLeft: theme.base.space[3], paddingRight: theme.base.space[3], paddingBottom: theme.base.space[3] },
  sheet: { paddingHorizontal: theme.base.space[4], paddingBottom: theme.base.space[8], gap: theme.base.space[2] },
  sheetTitle: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold },
  sheetText: { fontSize: theme.base.text.xs, lineHeight: 18 },
  buttons: { flexDirection: 'row', gap: theme.base.space[2], marginTop: theme.base.space[2] },
  field: { minHeight: 44, borderRadius: theme.base.radius.md, paddingHorizontal: theme.base.space[3], fontSize: theme.base.text.sm },
  area: { minHeight: 180, paddingTop: theme.base.space[3] },
  version: { borderRadius: theme.base.radius.md, padding: theme.base.space[3], gap: theme.base.space[1] },
  versionHead: { fontSize: theme.base.text.xxs },
  versionTitle: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
}));
