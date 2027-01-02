import { Pressable, Text, View } from 'react-native';
import * as Clipboard from 'expo-clipboard';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { leaveOutsideNote, removeOutsideNote, type ConnectedApp, type OutsideAppKind, type OutsideNote, type Server } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { useServers } from '../../stores/servers';
import { haptic } from '../../ui/haptics';
import { Icon } from '../../ui/Icon';
import { MultilineInput } from '../../ui/MultilineInput';
import { toast } from '../../ui/Toast';
import { sessionTarget } from '../assistant/suggestion';
import { useSettingsColors } from '../config/colors';
import { keptGet, useKept } from '../config/keptState';
import { SectionCard } from '../config/SectionCard';
import { Notice } from '../machines/parts';
import { GhostButton, MainButton } from '../mainMachine/Buttons';
import { useIdentities } from '../pair/identities';
import { openSession } from '../worktrees/worktreeUi';
import { AppHistory } from './AppHistory';
import { AppPath, SessionItem } from './AppPath';
import { connectedName } from './model';

const NO_SERVERS: Server[] = [];
/** O teto do servidor para um recado. */
const NOTE_CHARS = 4000;
const EXAMPLES = [m.outside_apps_example_session, m.outside_apps_example_memory, m.outside_apps_example_agenda];

/** O app escolhido: o caminho do pedido, a sessão mais nova, o que ele fez, o que pedir e os recados. */
export function AppCard({ server, app, k, rev, live, leaving, onDisconnect }: {
  server: Server; app: ConnectedApp; k: (field: string) => string; rev: number; live: boolean; leaving: boolean; onDisconnect: () => void;
}) {
  const c = useSettingsColors();
  const name = connectedName(app);
  const session = app.opened[0];
  const elsewhere = !!session?.session.includes('::');
  const servers = useServers((s) => s.servers);
  const { identities } = useIdentities(elsewhere ? servers : NO_SERVERS);
  const target = session && session.state !== 'closed' ? sessionTarget(session.session, server.id, server.id, identities) : null;
  return <>
    <SectionCard>
      <View style={styles.body}>
        <Text accessibilityRole="header" style={[styles.title, { color: c.text }]}>{m.outside_apps_idea_title({ app: name })}</Text>
        <Text style={[styles.text, { color: c.muted }]}>{m.outside_apps_idea_body({ app: name })}</Text>
        <AppPath kind={app.kind as OutsideAppKind} name={name} session={session} live={live} />
        <SessionItem name={name} session={session} />
        <View style={styles.actions}>
          <GhostButton label={m.outside_apps_disconnect()} disabled={leaving} onPress={onDisconnect} />
          {target ? <MainButton compact label={m.outside_apps_open_session()} look="accent" onPress={() => { haptic.selection(); openSession(target.serverId, target.name); }} /> : null}
        </View>
      </View>
    </SectionCard>
    <AppHistory server={server} app={app.id} name={name} k={k} rev={rev} live={live} />
    <Examples name={name} />
    <Notes server={server} app={app} name={name} k={k} />
  </>;
}

/** Pedidos prontos: tocar copia, para colar na conversa do app. */
function Examples({ name }: { name: string }) {
  const c = useSettingsColors();
  const copy = async (text: string) => {
    try {
      if (await Clipboard.setStringAsync(text) === false) throw new Error('clipboard_refused');
      toast.ok(m.outside_apps_example_copied());
    } catch { toast.erro(m.outside_apps_copy_failed()); }
  };
  return <SectionCard icon="MessageCircle" title={m.outside_apps_examples_title({ app: name })}>
    {EXAMPLES.map((example, index) => {
      const text = example();
      return <Pressable key={index} accessibilityRole="button" accessibilityLabel={text} onPress={() => { void copy(text); }}
        style={({ pressed }) => [styles.example, { borderTopColor: c.border }, pressed && { backgroundColor: c.hover }]}>
        <Text style={[styles.exampleText, { color: c.text }]}>{text}</Text>
        <Icon name="Copy" size={18} color={c.muted} />
      </Pressable>;
    })}
  </SectionCard>;
}

function Notes({ server, app, name, k }: { server: Server; app: ConnectedApp; name: string; k: (field: string) => string }) {
  const c = useSettingsColors();
  const [draft, setDraft] = useKept(k(`note:${app.id}`), '');
  const [sending, setSending] = useKept(k(`sending:${app.id}`), false);
  const [removing, setRemoving] = useKept<string | null>(k(`removing:${app.id}`), null);
  const [error, setError] = useKept(k(`note_error:${app.id}`), '');
  const text = draft.trim();
  const leave = async () => {
    // Dois toques seguidos chegam com o mesmo desenho: quem decide é o valor guardado.
    if (!text || keptGet(k(`sending:${app.id}`), false)) return;
    setSending(true); setError('');
    try {
      await leaveOutsideNote(server, app.id, text);
      setDraft((now) => (now.trim() === text ? '' : now));
      haptic.success();
    } catch { haptic.error(); setError(m.outside_apps_notes_failed()); } finally { setSending(false); }
  };
  const remove = async (note: OutsideNote) => {
    if (keptGet<string | null>(k(`removing:${app.id}`), null) !== null) return;
    setRemoving(note.id); setError('');
    try { await removeOutsideNote(server, app.id, note.id); } catch { haptic.error(); setError(m.outside_apps_action_failed()); } finally { setRemoving(null); }
  };
  return <SectionCard icon="PenLine" title={m.outside_apps_notes_title({ app: name })} subtitle={m.outside_apps_notes_hint()}>
    <View style={styles.write}>
      <View style={[styles.field, { borderColor: c.borderStrong, backgroundColor: c.inset }]}>
        <MultilineInput value={draft} onChangeText={setDraft} maxLength={NOTE_CHARS} maxHeight={160} placeholder={m.outside_apps_notes_placeholder()}
          accessibilityLabel={m.outside_apps_notes_title({ app: name })} />
      </View>
      <Notice error text={error} />
      <View style={styles.actions}>
        <MainButton compact label={m.outside_apps_notes_leave()} look={sending ? 'busy' : text ? 'accent' : 'off'} onPress={sending || !text ? undefined : () => { void leave(); }} />
      </View>
    </View>
    {app.notes.map((note) => <NoteRow key={note.id} note={note} removing={removing === note.id} onRemove={() => { void remove(note); }} />)}
  </SectionCard>;
}

function NoteRow({ note, removing, onRemove }: { note: OutsideNote; removing: boolean; onRemove: () => void }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const read = !!note.read_at;
  const state = read ? m.outside_apps_notes_read() : m.outside_apps_notes_unread();
  return <View style={[styles.note, { borderTopColor: c.border }, removing && styles.dim]}>
    <View accessible style={styles.noteTexts}>
      <Text style={[styles.exampleText, { color: c.text }]}>{note.text}</Text>
      <Text style={[styles.small, { color: c.muted }]}>
        <Text style={{ color: read ? theme.tokens.status.success : c.accentText }}>{state}</Text>{note.from ? ` · ${m.outside_apps_notes_from({ session: note.from })}` : ''}
      </Text>
    </View>
    <Pressable accessibilityRole="button" accessibilityLabel={`${m.outside_apps_notes_remove()}: ${note.text.slice(0, 60)}`} accessibilityState={{ disabled: removing }} disabled={removing} onPress={onRemove}
      style={({ pressed }) => [styles.trash, pressed && styles.dim]}>
      <Icon name="Trash2" size={18} color={c.muted} />
    </Pressable>
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  body: { padding: theme.base.space[4], gap: theme.base.space[2] },
  title: { fontSize: theme.base.text.lg, fontWeight: theme.base.weight.semibold },
  text: { fontSize: theme.base.text.xs, lineHeight: 19 },
  actions: { flexDirection: 'row', gap: theme.base.space[3], marginTop: theme.base.space[1] },
  example: { minHeight: 52, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], paddingHorizontal: theme.base.space[4], paddingVertical: theme.base.space[3], borderTopWidth: 1 },
  exampleText: { flex: 1, fontSize: theme.base.text.sm, lineHeight: 21 },
  write: { paddingHorizontal: theme.base.space[4], paddingBottom: theme.base.space[4], gap: theme.base.space[2] },
  field: { minHeight: 48, borderWidth: 1, borderRadius: theme.base.radius.md, borderCurve: 'continuous', paddingHorizontal: theme.base.space[1] },
  note: { flexDirection: 'row', alignItems: 'flex-start', gap: theme.base.space[2], paddingLeft: theme.base.space[4], paddingRight: theme.base.space[1], paddingVertical: theme.base.space[2], borderTopWidth: 1 },
  noteTexts: { flex: 1, minWidth: 0, paddingVertical: theme.base.space[1], gap: theme.base.space[0.5] },
  small: { fontSize: theme.base.text.xs, lineHeight: 18 },
  trash: { width: 44, height: 44, alignItems: 'center', justifyContent: 'center' },
  dim: { opacity: 0.5 },
}));
