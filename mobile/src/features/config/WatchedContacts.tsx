import { useEffect, useMemo, useState, type ReactNode } from 'react';
import { ActivityIndicator, Pressable, ScrollView, Text, TextInput, View } from 'react-native';
import { KeyboardAvoidingView } from 'react-native-keyboard-controller';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import {
  WATCHED_CONTACTS_MAX, formatPhone, getPersonalChats, getZapChats, isGroupJid, jidDigits, phoneJid, removeWatched, setWatchedMode, watchModes,
  zapGroupPeople, zapPhoneDigits, zapPhoneError, type Server, type WatchMode, type WatchedContact, type WhatsappNumber,
} from '@hangar/core';
import { Segmented } from './Segmented';
import { useInputStyle } from './ServerConfigParts';
import { Button, Card } from './WhatsAppParts';
import { useSettingsColors, withAlpha } from './colors';
import { zapErrorText } from './zapStore';
import { Icon } from '../../ui/Icon';
import { Sheet } from '../../ui/Sheet';
import { haptic } from '../../ui/haptics';
import * as m from '@hangar/core/src/paraglide/messages';

// Contatos vigiados de um número e a folha de escolher contato, comuns ao pessoal e ao de agente.

const MODE_LABEL: Record<WatchMode, () => string> = {
  notify: m.whatsapp_watched_mode_notify,
  draft: m.whatsapp_watched_mode_draft,
  reply: m.whatsapp_watched_mode_reply,
};
const SEARCH_DEBOUNCE_MS = 300;

/** Uma conversa que a folha oferece. `taken`: já está na lista, aparece sem o Adicionar. */
export interface ContactOption { jid: string; name: string; sub: string; group: boolean; taken: boolean }

/** O nome de uma conversa: o que a tela já conhece, senão o número formatado. */
export function contactName(jid: string, known: readonly { jid: string; name: string }[]): string {
  const named = known.find((c) => c.jid === jid && c.name.trim())?.name.trim();
  if (named) return named;
  const digits = jidDigits(jid);
  return digits ? formatPhone(digits) : jid.split('@')[0] ?? jid;
}

export function Avatar({ name, group, small }: { name: string; group: boolean; small?: boolean }) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const initial = (name.replace(/^\+/, '').trim().charAt(0) || '#').toUpperCase();
  const tint = group ? theme.tokens.status.success : c.accent;
  return <View style={[small ? styles.avatarSmall : styles.avatar, { backgroundColor: withAlpha(tint, 0.18) }]} accessible={false}>
    <Text style={[styles.avatarText, { color: group ? theme.tokens.status.success : c.accentText }]}>{initial}</Text>
  </View>;
}

/** O cartão "Contatos vigiados" de `number`: o modo de cada um, tirar e o "+ contato". */
export function WatchedCard({ number, contacts, disabled, onSave, onAdd }: {
  number: WhatsappNumber; contacts: WatchedContact[]; disabled?: boolean;
  onSave: (mine: WatchedContact[]) => void; onAdd: () => void;
}) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const modes = watchModes(number);
  const full = contacts.length >= WATCHED_CONTACTS_MAX;
  const setMode = (jid: string, mode: WatchMode) => {
    haptic.selection();
    onSave(setWatchedMode(contacts, number, jid, mode));
  };
  return <Card>
    <View style={styles.head}>
      <View style={styles.flex}>
        <Text accessibilityRole="header" style={[styles.title, { color: c.text }]}>{m.whatsapp_watched_title()}</Text>
        <Text style={[styles.body, { color: c.muted }]}>
          {number === 'agent' ? m.whatsapp_watched_body_agent() : m.whatsapp_watched_body_personal()}
        </Text>
      </View>
      <SmallButton label={m.whatsapp_contact_add_contact()} onPress={onAdd} disabled={disabled || full} />
    </View>
    {contacts.length === 0 ? <Text style={[styles.small, { color: c.faint }]}>{m.whatsapp_watched_empty()}</Text> : null}
    {contacts.map((w, i) => {
      const group = isGroupJid(w.jid);
      const name = contactName(w.jid, [w]);
      return <View key={w.jid} style={[styles.watch, i > 0 && { borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: c.border }]}>
        <View style={styles.who}>
          <Avatar name={name} group={group} />
          <View style={styles.flex}>
            <Text style={[styles.body, { color: c.text }]} numberOfLines={1}>{name}</Text>
            <Text style={[styles.small, { color: c.faint }]}>{group ? m.whatsapp_watched_kind_group() : m.whatsapp_watched_kind_chat()}</Text>
          </View>
          <Pressable onPress={() => { haptic.selection(); onSave(removeWatched(contacts, number, w.jid)); }} disabled={disabled}
            accessibilityRole="button" accessibilityLabel={m.whatsapp_contact_remove({ name })} hitSlop={12} style={styles.remove}>
            <Icon name="X" size={16} color={c.muted} />
          </Pressable>
        </View>
        <Segmented options={modes.map((v) => ({ v, label: MODE_LABEL[v]() }))} value={modes.includes(w.mode) ? w.mode : 'notify'}
          onChange={(mode) => setMode(w.jid, mode)} label={m.whatsapp_watched_mode_label({ name })} disabled={disabled} />
      </View>;
    })}
    {full ? <Text style={[styles.small, { color: theme.tokens.status.warning }]}>{m.whatsapp_watched_full({ max: String(WATCHED_CONTACTS_MAX) })}</Text> : null}
  </Card>;
}

export function SmallButton({ label, onPress, disabled, tone = 'plain' }: {
  label: string; onPress: () => void; disabled?: boolean; tone?: 'plain' | 'primary' | 'danger';
}) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const color = tone === 'primary' ? theme.ink.onAction : tone === 'danger' ? theme.tokens.status.error : c.text;
  const look = tone === 'primary' ? { backgroundColor: c.accent, borderColor: c.accent }
    : { borderColor: tone === 'danger' ? withAlpha(theme.tokens.status.error, 0.35) : c.borderStrong };
  return <Pressable onPress={onPress} disabled={disabled} accessibilityRole="button" accessibilityLabel={label}
    accessibilityState={{ disabled: !!disabled }} hitSlop={8}
    style={({ pressed }) => [styles.smallButton, look, disabled && { opacity: 0.45 }, pressed && { opacity: 0.75 }]}>
    <Text style={[styles.smallButtonText, { color }]}>{label}</Text>
  </Pressable>;
}

/** De onde vêm as conversas da folha: uma lista pronta, ou as conversas do pessoal ou os contatos e grupos do número de
 *  agente, buscados no servidor. */
export type ContactSource = { kind: 'list'; options: ContactOption[] }
  | { kind: 'personal' | 'agent'; server: Server; taken: ReadonlySet<string> };

/** "Escolher contato": busca, a lista (quando o número tem) e o campo de digitar um número. Sem `allowPeople`, só grupos e
 *  sem o campo de número. */
export function ContactSheet({ open, title, source, notice, allowGroups, allowPeople = true, labels, refuse, step, onPick, onClose }: {
  open: boolean; title: string; source: ContactSource; notice?: string; allowGroups: boolean; allowPeople?: boolean;
  labels?: { search: string; pick: string; taken: string };
  /** O motivo de não aceitar a pessoa; vazio aceita. Recusada, ela some da lista, e o número digitado mostra o motivo. */
  refuse?: (jid: string) => string;
  /** O passo depois da escolha, no lugar da lista. */
  step?: ReactNode;
  onPick: (contact: { jid: string; name: string }) => void; onClose: () => void;
}) {
  const insets = useSafeAreaInsets();
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const input = useInputStyle();
  const [query, setQuery] = useState('');
  const [typed, setTyped] = useState('');
  const [typedError, setTypedError] = useState('');
  const searchLabel = labels?.search ?? m.whatsapp_contact_search();
  const pickLabel = labels?.pick ?? m.whatsapp_contact_add();
  const remote = source.kind === 'list' ? null : source;
  const chats = useChatSearch(open && remote ? remote.server : null, remote?.kind ?? 'personal', query);
  useEffect(() => { if (!open) { setQuery(''); setTyped(''); setTypedError(''); } }, [open]);

  const options: ContactOption[] = useMemo(() => {
    if (source.kind === 'list') {
      const q = query.trim().toLowerCase();
      return source.options.filter((o) => !q || o.name.toLowerCase().includes(q) || o.jid.includes(q.replace(/\D/g, '') || q));
    }
    return (chats.list ?? []).map((chat): ContactOption => ({
      jid: chat.jid, name: chat.name.trim() || (chat.number ? formatPhone(chat.number) : chat.jid), group: chat.group,
      sub: chat.group ? zapGroupPeople(chat.participants) ?? m.whatsapp_watched_kind_group() : chat.number ? formatPhone(chat.number) : '',
      taken: source.taken.has(chat.jid),
    }));
  }, [source, chats.list, query]);
  const people = allowPeople ? options.filter((o) => !o.group && (o.taken || !refuse?.(o.jid))) : [];
  const groups = allowGroups ? options.filter((o) => o.group) : [];

  const addTyped = () => {
    const digits = zapPhoneDigits(typed);
    const refused = zapPhoneError(typed) || refuse?.(phoneJid(digits));
    if (refused) { setTypedError(refused); haptic.error(); return; }
    onPick({ jid: phoneJid(digits), name: formatPhone(digits) });
  };
  const row = (o: ContactOption) => <View key={o.jid} style={styles.option}>
    <Avatar name={o.name} group={o.group} />
    <View style={styles.flex}>
      <Text style={[styles.body, { color: c.text }]} numberOfLines={1}>{o.name}</Text>
      {o.sub ? <Text style={[styles.small, { color: c.faint }]} numberOfLines={1}>{o.sub}</Text> : null}
    </View>
    {o.taken ? <Text style={[styles.small, { color: c.accentText }]}>{labels?.taken ?? m.whatsapp_contact_taken()}</Text>
      : <SmallButton label={pickLabel} onPress={() => onPick({ jid: o.jid, name: o.name })} />}
  </View>;

  return <Sheet open={open} sizes={['large']} onDismiss={onClose} scrollable>
    <KeyboardAvoidingView behavior="padding" automaticOffset style={styles.fill}>
      <ScrollView contentContainerStyle={[styles.sheet, { paddingBottom: insets.bottom + 24 }]} keyboardShouldPersistTaps="handled" keyboardDismissMode="on-drag" nestedScrollEnabled>
        {step ?? <>
        <Text accessibilityRole="header" style={[styles.sheetTitle, { color: c.text }]}>{title}</Text>
        {notice ? <Text style={[styles.body, { color: c.muted }]}>{notice}</Text> : null}
        {source.kind !== 'list' || source.options.length > 0 ? <TextInput {...input} value={query} onChangeText={setQuery}
          placeholder={searchLabel} accessibilityLabel={searchLabel} autoCorrect={false} autoCapitalize="none"
          returnKeyType="search" /> : null}
        {source.kind !== 'list' && chats.loading && !chats.list ? <View style={styles.option}>
          <ActivityIndicator size="small" color={c.accent} />
          <Text style={[styles.body, { color: c.muted }]}>{m.native_server_loading()}</Text>
        </View> : null}
        {source.kind !== 'list' && chats.error ? <Text accessibilityRole="alert" style={[styles.body, { color: theme.tokens.status.error }]}>
          {m.whatsapp_contact_list_error({ error: chats.error })}
        </Text> : null}
        {source.kind !== 'list' && chats.list && people.length + groups.length === 0 ? <Text style={[styles.small, { color: c.faint }]}>{m.whatsapp_contact_list_empty()}</Text> : null}
        {people.length ? <Text style={[styles.section, { color: c.faint }]}>
          {source.kind === 'agent' ? m.whatsapp_contact_section_agent() : m.whatsapp_contact_section_people()}
        </Text> : null}
        {people.map(row)}
        {groups.length ? <Text style={[styles.section, { color: c.faint }]}>{m.whatsapp_contact_section_groups()}</Text> : null}
        {groups.map(row)}
        {allowPeople ? <>
          <Text style={[styles.section, { color: c.faint }]}>{m.whatsapp_contact_section_typed()}</Text>
          <View style={styles.typed}>
            <TextInput {...input} style={[input.style, styles.flex]} value={typed} onChangeText={(t) => { setTyped(t); setTypedError(''); }}
              placeholder={m.whatsapp_contact_typed_placeholder()} accessibilityLabel={m.whatsapp_contact_typed_placeholder()}
              keyboardType="phone-pad" textContentType="telephoneNumber" autoComplete="tel" autoCorrect={false} returnKeyType="done"
              onSubmitEditing={addTyped} />
            <SmallButton label={pickLabel} onPress={addTyped} disabled={!zapPhoneDigits(typed)} />
          </View>
          {typedError ? <Text accessibilityRole="alert" style={[styles.small, { color: theme.tokens.status.error }]}>{typedError}</Text> : null}
        </> : null}
        <Button kind="ghost" label={m.native_cancel()} onPress={onClose} />
        </>}
      </ScrollView>
    </KeyboardAvoidingView>
  </Sheet>;
}

/** Uma conversa achada no servidor: `number` só com os algarismos, vazio no grupo; `participants` só no grupo do número de
 *  agente de tamanho conhecido. */
interface Found { jid: string; name: string; number: string; group: boolean; participants?: number }

/** As conversas do pessoal ou os contatos e grupos do número de agente que casam com a busca; a busca espera a pessoa
 *  parar de digitar. */
function useChatSearch(server: Server | null, kind: 'personal' | 'agent', query: string) {
  const [state, setState] = useState<{ list: Found[] | null; loading: boolean; error: string }>({ list: null, loading: false, error: '' });
  useEffect(() => {
    if (!server) { setState({ list: null, loading: false, error: '' }); return; }
    let live = true;
    setState((s) => ({ ...s, loading: true, error: '' }));
    const t = setTimeout(() => {
      const search: Promise<Found[]> = kind === 'agent'
        ? getZapChats(server, query).then((r) => r.chats)
        : getPersonalChats(server, query).then((r) => r.chats.map((chat) => ({ jid: chat.chat, name: chat.name, number: jidDigits(chat.chat), group: chat.is_group })));
      search
        .then((list) => { if (live) setState({ list, loading: false, error: '' }); })
        .catch((e: unknown) => { if (live) setState((s) => ({ ...s, loading: false, error: zapErrorText(e) })); });
    }, query ? SEARCH_DEBOUNCE_MS : 0);
    return () => { live = false; clearTimeout(t); };
  }, [server, kind, query]);
  return state;
}

const styles = StyleSheet.create((theme) => ({
  fill: { flex: 1 },
  flex: { flex: 1, minWidth: 0, gap: theme.base.space[0.5] },
  head: { flexDirection: 'row', alignItems: 'flex-start', gap: theme.base.space[3] },
  title: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold },
  body: { fontSize: theme.base.text.sm, lineHeight: 20 },
  small: { fontSize: theme.base.text.xs, lineHeight: 18 },
  section: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold, marginTop: theme.base.space[2] },
  watch: { gap: theme.base.space[2], paddingVertical: theme.base.space[2] },
  who: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3] },
  // 44 pt: alvo de toque mínimo.
  remove: { width: 44, height: 44, alignItems: 'center', justifyContent: 'center' },
  avatar: { width: 32, height: 32, borderRadius: theme.base.radius.full, alignItems: 'center', justifyContent: 'center' },
  avatarSmall: { width: 22, height: 22, borderRadius: theme.base.radius.full, alignItems: 'center', justifyContent: 'center' },
  avatarText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold },
  smallButton: {
    minHeight: 36, borderRadius: theme.base.radius.md, borderWidth: 1, alignItems: 'center', justifyContent: 'center',
    paddingHorizontal: theme.base.space[3],
  },
  smallButtonText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
  sheet: { paddingHorizontal: theme.base.space[4], paddingTop: theme.base.space[4], gap: theme.base.space[2] },
  sheetTitle: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold },
  option: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], minHeight: 48 },
  typed: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
}));
