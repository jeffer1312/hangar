import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { Pressable, Text, TextInput, View } from 'react-native';
import * as Clipboard from 'expo-clipboard';
import { Stack, useFocusEffect, useRouter } from 'expo-router';
import { StyleSheet } from 'react-native-unistyles';
import {
  errorText, intlLocale, memoryCorrection, memoryPlace, tildePath, type MemoryListSort, type MemoryPlaceId, type MemoryPlaceNote,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { Icon } from '../../ui/Icon';
import { toast } from '../../ui/Toast';
import { Pagina } from '../config/Pagina';
import { usePalette } from '../assistant/AssistantPageParts';
import { InputSheet, useSheet } from './MemorySheets';
import { Chips, Group, Row, Seg, StateRow, Switch, Tag } from './pageParts';
import {
  KIND_FILTERS, SORTS, kindFilterLabel, kindTag, moreText, noteWhen, placeLead, sortLabel, taughtTitle, usesShort, type KindFilter,
} from './notesModel';
import { useMemoryServer } from './useMemoryPage';

type List = { kind: 'loading' } | { kind: 'error'; text: string }
  | { kind: 'ok'; notes: MemoryPlaceNote[]; total: number; capped: boolean; next?: number; paused?: boolean };

/** O que a página Memória manda para a lista de um lugar. */
export type PlaceParams = { place: MemoryPlaceId; name: string; dir?: string; team?: boolean };

const PAGE = 30;

/** Notas de um lugar (Pessoal, Conhecimento ou projeto): busca, ordem, tipo, "Ensinar algo" e a lista em páginas. */
export function PlaceNotes({ place, name, dir, team }: PlaceParams) {
  const router = useRouter();
  const p = usePalette();
  const server = useMemoryServer();
  const api = useMemo(() => (server ? memoryPlace(server, place) : null), [server, place]);
  const project = place.startsWith('projeto:');
  const [sort, setSort] = useState<MemoryListSort>('recent');
  const [kind, setKind] = useState<KindFilter>('all');
  const [typed, setTyped] = useState('');
  const [query, setQuery] = useState('');
  const [list, setList] = useState<List>({ kind: 'loading' });
  const [more, setMore] = useState(false);
  const [teach, setTeach] = useState('');
  const [saving, setSaving] = useState(false);
  const [pausing, setPausing] = useState(false);
  const topic = useSheet<string>();
  const seq = useRef(0);

  // A busca espera a pessoa parar de digitar.
  useEffect(() => { const t = setTimeout(() => setQuery(typed.trim()), 300); return () => clearTimeout(t); }, [typed]);

  const load = useCallback(async (quiet = false) => {
    if (!api) return;
    const id = ++seq.current;
    if (!quiet) setList({ kind: 'loading' });
    try {
      const data = await api.list({ sort, kind: kind === 'all' ? undefined : kind, query: query || undefined, offset: 0, limit: PAGE });
      if (id !== seq.current) return;
      setList({ kind: 'ok', notes: data.notes, total: data.total, capped: !!data.total_capped, next: data.next_offset, paused: data.paused });
    } catch (e) {
      if (id === seq.current) setList({ kind: 'error', text: errorText(e) });
    }
  }, [api, sort, kind, query]);
  useEffect(() => { void load(); }, [load]);
  // A volta da nota aberta relê calado: ela pode ter sido corrigida, fixada ou esquecida. Pela ref, a troca de filtro
  // não dispara o foco de novo, e a lista sai num pedido só.
  const loadRef = useRef(load);
  loadRef.current = load;
  const focused = useRef(false);
  useFocusEffect(useCallback(() => {
    if (focused.current) void loadRef.current(true);
    focused.current = true;
  }, []));

  const loadMore = async () => {
    if (!api || list.kind !== 'ok' || list.next === undefined || more) return;
    const id = seq.current;
    setMore(true);
    try {
      const data = await api.list({ sort, kind: kind === 'all' ? undefined : kind, query: query || undefined, offset: list.next, limit: PAGE });
      if (id !== seq.current) return;
      setList((l) => (l.kind === 'ok' ? { ...l, notes: [...l.notes, ...data.notes], next: data.next_offset, total: data.total,
        capped: !!data.total_capped } : l));
    } catch (e) {
      toast.erro(errorText(e));
    } finally {
      setMore(false);
    }
  };

  const save = async (text: string, theme?: string) => {
    if (!api) return false;
    setSaving(true);
    try {
      await api.save(memoryCorrection(null, taughtTitle(text), text.trim()), theme);
      setTeach('');
      toast.ok(m.mobile_memory_taught());
      void load(true);
      return true;
    } catch (e) {
      toast.erro(errorText(e));
      return false;
    } finally {
      setSaving(false);
    }
  };
  const submitTeach = () => {
    const text = teach.trim();
    if (!text || saving) return;
    // Conhecimento guarda por assunto: antes de gravar, pergunta qual.
    if (place === 'conhecimento') topic.show(text);
    else void save(text);
  };

  const pause = async (paused: boolean) => {
    if (!server || !project) return;
    setPausing(true);
    try {
      const data = await memoryPlace(server, place as `projeto:${string}`).pause(paused);
      setList((l) => (l.kind === 'ok' ? { ...l, paused: data.paused } : l));
    } catch (e) {
      toast.erro(errorText(e));
    } finally {
      setPausing(false);
    }
  };

  const open = (note: MemoryPlaceNote) => router.push({ pathname: '/config/memoria-note',
    params: { place, id: note.id, name, title: note.title, ...(dir ? { dir } : {}), ...(team ? { team: '1' } : {}) } } as never);

  const locale = intlLocale();
  const filtered = !!query || kind !== 'all';
  const notes = list.kind === 'ok' ? list.notes : [];
  const count = list.kind === 'ok' && !filtered ? list.total : null;

  const header = <>
    <Stack.Screen options={{ title: '' }} />
    <View style={styles.titleRow}>
      <Text style={[styles.big, { color: p.ink }]} accessibilityRole="header" numberOfLines={2}>{name}{count !== null
        ? <Text style={[styles.count, { color: p.sub }]}>{`  ${count === 1 ? m.mobile_memory_notes_one() : m.mobile_memory_notes_many({ n: count.toLocaleString(locale) })}`}</Text>
        : null}</Text>
      <Text style={[styles.lead, { color: p.sub }]}>{placeLead(place, dir)}</Text>
    </View>
    <View style={[styles.search, { backgroundColor: p.s2 }]}>
      <Icon name="Search" size={16} color={p.ter} />
      <TextInput value={typed} onChangeText={setTyped} placeholder={m.mobile_memory_search_notes()} placeholderTextColor={p.ter}
        autoCapitalize="none" autoCorrect={false} clearButtonMode="while-editing" returnKeyType="search"
        accessibilityLabel={m.mobile_memory_search_notes()} style={[styles.input, { color: p.ink }]} />
    </View>
    <View style={styles.filters}>
      <Seg options={SORTS.map((v) => ({ v, label: sortLabel(v) }))} value={sort} onChange={setSort} label={m.mobile_memory_sort_label()} />
      <Chips options={KIND_FILTERS.map((v) => ({ v, label: kindFilterLabel(v) }))} value={kind} onChange={setKind} label={m.mobile_memory_kind_label()} />
    </View>
    <View style={[styles.teach, { backgroundColor: p.s1, borderColor: p.line }]}>
      <TextInput value={teach} onChangeText={setTeach} placeholder={m.mobile_memory_teach_placeholder({ name })} placeholderTextColor={p.ter}
        maxLength={2000} returnKeyType="done" onSubmitEditing={submitTeach} editable={!saving} accessibilityLabel={m.mobile_memory_teach_label()}
        accessibilityHint={m.mobile_memory_teach_hint()} style={[styles.teachInput, { color: p.ink }]} />
      <Pressable onPress={submitTeach} disabled={!teach.trim() || saving} accessibilityRole="button" accessibilityLabel={m.mobile_memory_teach_save()}
        accessibilityState={{ disabled: !teach.trim() || saving }} style={[styles.teachBtn, { backgroundColor: p.acc }, (!teach.trim() || saving) && styles.off]}>
        <Text style={[styles.teachBtnText, { color: p.onAcc }]}>{m.mobile_memory_teach_save()}</Text>
      </Pressable>
    </View>
    {list.kind === 'loading' ? <StateRow text={m.comum_carregando()} /> : null}
    {list.kind === 'error' ? <StateRow error text={list.text} retryLabel={m.lista_tentar_novamente()} onRetry={() => void load()} /> : null}
    {list.kind === 'ok' && !notes.length ? <StateRow text={filtered ? m.mobile_memory_notes_none_filter()
      : project ? m.mobile_memory_notes_none_project() : m.mobile_memory_notes_none()} /> : null}
  </>;

  const footer = <View style={styles.footer}>
    {list.kind === 'ok' && list.next !== undefined ? <Pressable onPress={() => void loadMore()} disabled={more} accessibilityRole="button"
      style={({ pressed }) => [styles.more, { backgroundColor: pressed ? p.s2 : p.s1 }, more && styles.off]}>
      <Text style={[styles.moreText, { color: p.acc2 }]}>{moreText(notes.length, list.total, list.capped)}</Text>
    </Pressable> : null}
    {project || dir ? <Group style={styles.bottom}>
      {project && list.kind === 'ok' ? <Row title={m.mobile_memory_take_notes()} description={m.mobile_memory_take_notes_hint()}
        right={<Switch value={!list.paused} label={m.mobile_memory_take_notes()} disabled={pausing} onChange={(on) => void pause(!on)} />} /> : null}
      {dir ? <Row icon="Folder" title={m.mobile_memory_md_files()} description={tildePath(dir)}
        right={<Pressable hitSlop={12} accessibilityRole="button" accessibilityLabel={m.mobile_memory_copy_path()}
          onPress={() => { Clipboard.setStringAsync(dir).then(() => toast.ok(m.mobile_memory_copied()), () => toast.erro(m.erro_desconhecido())); }}>
          <Text style={[styles.link, { color: p.acc2 }]}>{m.mobile_memory_copy()}</Text>
        </Pressable>} /> : null}
    </Group> : null}
    {topic.value !== null ? <InputSheet open={topic.open} onClose={topic.close} onGone={topic.gone} title={m.mobile_memory_topic_title()}
      hint={m.mobile_memory_topic_hint()} value="" placeholder="rust" onSave={(text) => {
        const theme = text.trim();
        if (!theme) { toast.erro(m.mobile_memory_topic_required()); return false; }
        return save(topic.value ?? '', theme);
      }} /> : null}
  </View>;

  return (
    <Pagina footer={footer} list={{
      data: notes,
      keyExtractor: (note) => note.id,
      renderItem: ({ item, index }) => <NoteRow note={item} first={index === 0} last={index === notes.length - 1} onPress={() => open(item)} />,
    }}>
      {header}
    </Pagina>
  );
}

/** Linha da lista: tipo, título (● quando fixada), "Lida N×" ou "nunca usada" e quando mudou. */
function NoteRow({ note, first, last, onPress }: { note: MemoryPlaceNote; first: boolean; last: boolean; onPress: () => void }) {
  const p = usePalette();
  const tag = kindTag(note.kind);
  const reads = note.uses?.reads ?? 0;
  return (
    <Pressable onPress={onPress} accessibilityRole="button"
      accessibilityLabel={[tag.text, note.pinned ? m.mobile_memory_pinned() : '', note.title, usesShort(reads), noteWhen(note.updated_at)].filter(Boolean).join('. ')}
      style={({ pressed }) => [styles.noteRow, { backgroundColor: pressed ? p.s2 : p.s1 }, first && styles.firstRow, last && styles.lastRow]}>
      {!first ? <View style={[styles.divider, { backgroundColor: p.line }]} /> : null}
      <View style={styles.tagBox}><Tag text={tag.text} tone={tag.tone} /></View>
      <View style={styles.noteTexts}>
        <Text style={[styles.noteTitle, { color: p.ink }]}>
          {note.pinned ? <Text style={{ color: p.acc2 }}>{'● '}</Text> : null}{note.title}
        </Text>
        <Text style={[styles.noteMeta, { color: p.sub }]}>
          <Text style={{ color: reads ? p.acc2 : p.ter }}>{usesShort(reads)}</Text>{` · ${noteWhen(note.updated_at)}`}
        </Text>
      </View>
      <Icon name="ChevronRight" size={17} color={p.ter} />
    </Pressable>
  );
}

const styles = StyleSheet.create((theme) => ({
  titleRow: { gap: theme.base.space[1], marginHorizontal: theme.base.space[1.5] },
  big: { fontSize: theme.base.text.xxl, fontWeight: theme.base.weight.bold, letterSpacing: -0.5 },
  count: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium, letterSpacing: 0 },
  lead: { fontSize: theme.base.text.xs, lineHeight: 18 },
  search: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], borderRadius: theme.base.radius.md,
    paddingHorizontal: theme.base.space[3], minHeight: 40, marginHorizontal: theme.base.space[1] },
  input: { flex: 1, fontSize: theme.base.text.sm, paddingVertical: theme.base.space[2] },
  filters: { gap: theme.base.space[2], marginHorizontal: theme.base.space[1] },
  teach: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], borderRadius: theme.base.radius.md, borderWidth: 1,
    paddingLeft: theme.base.space[3], padding: theme.base.space[1.5], marginHorizontal: theme.base.space[1] },
  teachInput: { flex: 1, fontSize: theme.base.text.sm, minHeight: 36 },
  teachBtn: { minHeight: 36, paddingHorizontal: theme.base.space[3], borderRadius: theme.base.radius.sm, justifyContent: 'center' },
  teachBtnText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  off: { opacity: 0.4 },
  noteRow: { flexDirection: 'row', alignItems: 'flex-start', gap: theme.base.space[3], paddingVertical: theme.base.space[3],
    paddingHorizontal: theme.base.space[3], marginHorizontal: theme.base.space[1], minHeight: 48 },
  firstRow: { borderTopLeftRadius: theme.base.radius.md, borderTopRightRadius: theme.base.radius.md },
  lastRow: { borderBottomLeftRadius: theme.base.radius.md, borderBottomRightRadius: theme.base.radius.md },
  divider: { position: 'absolute', top: 0, left: 54, right: 0, height: StyleSheet.hairlineWidth * 2 },
  tagBox: { marginTop: theme.base.space[0.5] },
  noteTexts: { flex: 1, minWidth: 0 },
  noteTitle: { fontSize: theme.base.text.sm },
  noteMeta: { fontSize: theme.base.text.xs, marginTop: 1 },
  footer: { paddingTop: theme.base.space[2], marginHorizontal: theme.base.space[1] },
  more: { minHeight: 48, borderRadius: theme.base.radius.md, alignItems: 'center', justifyContent: 'center' },
  moreText: { fontSize: theme.base.text.sm },
  bottom: { marginTop: theme.base.space[3] },
  link: { fontSize: theme.base.text.xs },
}));
