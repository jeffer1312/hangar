import { useCallback, useEffect, useState } from 'react';
import { ActivityIndicator, Pressable, Text, TextInput, View } from 'react-native';
import { KeyboardAvoidingView } from 'react-native-keyboard-controller';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import {
  cancelOrgSessionInvite,
  getOrgProfile,
  listOrgMembers,
  listOrgs,
  sendOrgPairInvite,
  sendOrgShareInvite,
  type OrgMember,
  type OrgPairLevel,
  type OrgSummary,
  type Server,
} from '@hangar/core';
import { toast } from '../../ui/Toast';
import { haptic } from '../../ui/haptics';
import * as m from '@hangar/core/src/paraglide/messages';
import { formatMemberLabel, isConnectUnlinkedError, orgErrorText } from './helpers';
import { OrgPhoto } from './OrgPhoto';

interface Props {
  server: Server;
  sessionName: string;
  kind: 'share' | 'pair';
  level?: OrgPairLevel;
  onSentChange?: (active: boolean) => void;
}

type PickerLoad =
  | { kind: 'loading' }
  | { kind: 'hidden' }
  | { kind: 'error'; error: string }
  | {
      kind: 'ready';
      orgs: OrgSummary[];
      membersByOrg: Record<string, OrgMember[]>;
      memberErrorsByOrg: Record<string, string>;
      myAccount: string;
    };

/**
 * Seletor de colegas da empresa para enviar compartilhamento ou pedido de par direto sem copiar link.
 * Fica oculto apenas quando o Connect não está ligado ou a conta não faz parte de nenhuma empresa;
 * em erro de leitura exibe aviso e botão para tentar de novo.
 */
export function OrgColleaguePicker({ server, sessionName, kind, level = 'view', onSentChange }: Props) {
  const { theme } = useUnistyles();
  const [loadState, setLoadState] = useState<PickerLoad>({ kind: 'loading' });
  const [reloadTick, setReloadTick] = useState(0);
  const [selectedSlug, setSelectedSlug] = useState<string | null>(null);
  const [selectedMember, setSelectedMember] = useState<string | null>(null);
  const [note, setNote] = useState('');
  const [sending, setSending] = useState(false);
  const [sent, setSent] = useState<{ id: string; label: string; level?: OrgPairLevel } | null>(null);

  useEffect(() => {
    onSentChange?.(sending || sent !== null);
  }, [sending, sent, onSentChange]);

  useEffect(() => {
    let alive = true;
    setLoadState({ kind: 'loading' });
    void (async () => {
      try {
        const [profile, { orgs: list }] = await Promise.all([getOrgProfile(server), listOrgs(server)]);
        if (!alive) return;
        if (list.length === 0) {
          setLoadState({ kind: 'hidden' });
          return;
        }
        const memberErrorsByOrg: Record<string, string> = Object.create(null);
        const pairs = await Promise.all(
          list.map(async (org) => {
            try {
              const res = await listOrgMembers(server, org.slug);
              return [org.slug, res.members] as const;
            } catch {
              memberErrorsByOrg[org.slug] = m.company_members_load_failed();
              return [org.slug, [] as OrgMember[]] as const;
            }
          }),
        );
        if (!alive) return;
        const membersByOrg: Record<string, OrgMember[]> = Object.assign(Object.create(null), Object.fromEntries(pairs));
        setLoadState({
          kind: 'ready',
          orgs: list,
          membersByOrg,
          memberErrorsByOrg,
          myAccount: profile.account,
        });
        setSelectedSlug((prev) => (prev && list.some((o) => o.slug === prev) ? prev : list[0].slug));
      } catch (err) {
        if (!alive) return;
        if (isConnectUnlinkedError(err)) {
          setLoadState({ kind: 'hidden' });
        } else {
          setLoadState({ kind: 'error', error: orgErrorText(err) });
        }
      }
    })();
    return () => { alive = false; };
  }, [server, reloadTick]);

  const retry = useCallback(() => setReloadTick((t) => t + 1), []);

  if (loadState.kind === 'hidden') return null;
  if (loadState.kind === 'loading') {
    return (
      <View style={[styles.box, { borderColor: theme.tokens.border.default }]}>
        <Text style={[styles.title, { color: theme.tokens.text.primary }]}>{m.company_share_colleagues()}</Text>
        <View style={styles.loadingRow}>
          <ActivityIndicator color={theme.tokens.accent.base} accessibilityLabel={m.company_loading()} />
          <Text style={[styles.hint, { color: theme.tokens.text.muted }]}>{m.company_loading()}</Text>
        </View>
      </View>
    );
  }
  if (loadState.kind === 'error') {
    return (
      <View style={[styles.box, { borderColor: theme.tokens.border.default }]}>
        <Text style={[styles.title, { color: theme.tokens.text.primary }]}>{m.company_share_colleagues()}</Text>
        <Text style={[styles.hint, { color: theme.tokens.status.error }]}>
          {m.company_load_failed({ error: loadState.error })}
        </Text>
        <Pressable
          accessibilityRole="button"
          onPress={retry}
          style={[styles.retryBtn, { borderColor: theme.tokens.border.default }]}
        >
          <Text style={[styles.retryText, { color: theme.tokens.text.primary }]}>{m.company_retry()}</Text>
        </Pressable>
      </View>
    );
  }

  const { orgs, membersByOrg, memberErrorsByOrg, myAccount } = loadState;
  const activeOrg = orgs.find((o) => o.slug === selectedSlug) ?? orgs[0];
  const activeMembersError = Object.hasOwn(memberErrorsByOrg, activeOrg.slug) ? memberErrorsByOrg[activeOrg.slug] : null;
  const activeMembers = Object.hasOwn(membersByOrg, activeOrg.slug) ? membersByOrg[activeOrg.slug] : [];
  const colleagues = activeMembers.filter((member) => member.account !== myAccount);

  const send = async () => {
    if (sending || !selectedMember) return;
    setSending(true);
    try {
      const cleanNote = note.trim() || undefined;
      const created = kind === 'pair'
        ? await sendOrgPairInvite(server, sessionName, { org: activeOrg.slug, to_account: selectedMember, level, note: cleanNote })
        : await sendOrgShareInvite(server, sessionName, { org: activeOrg.slug, to_account: selectedMember, note: cleanNote });
      const chosen = colleagues.find((c) => c.account === selectedMember);
      const label = chosen ? formatMemberLabel(chosen.account, chosen.display_name) : `@${selectedMember}`;
      setSent({ id: created.id, label, level: kind === 'pair' ? level : undefined });
      haptic.success();
    } catch (err) {
      toast.erro(orgErrorText(err));
    } finally {
      setSending(false);
    }
  };

  const cancel = async () => {
    if (!sent || sending) return;
    setSending(true);
    try {
      await cancelOrgSessionInvite(server, sent.id);
      setSent(null);
    } catch (err) {
      toast.erro(orgErrorText(err));
    } finally {
      setSending(false);
    }
  };

  return (
    // No convite de par, a rolagem da folha já abre o espaço do teclado; aqui ele contaria duas vezes.
    <KeyboardAvoidingView behavior="padding" automaticOffset enabled={kind !== 'pair'}>
      <View style={[styles.box, { borderColor: theme.tokens.border.default }]}>
      <Text style={[styles.title, { color: theme.tokens.text.primary }]}>{m.company_share_colleagues()}</Text>
      {orgs.length > 1 ? (
        <View style={styles.rowWrap}>
          {orgs.map((org) => {
            const on = org.slug === activeOrg.slug;
            return (
              <Pressable
                key={org.slug}
                accessibilityRole="button"
                onPress={() => { setSelectedSlug(org.slug); setSelectedMember(null); }}
                style={[styles.chip, { borderColor: on ? theme.tokens.accent.base : theme.tokens.border.default }]}
              >
                <Text style={[styles.chipText, { color: on ? theme.tokens.accent.base : theme.tokens.text.secondary }]}>
                  {org.name}
                </Text>
              </Pressable>
            );
          })}
        </View>
      ) : null}

      {sent ? (
        <View style={styles.sentBox}>
          <Text style={[styles.sentText, { color: theme.tokens.status.success }]}>
            {m.company_share_sent({ who: sent.label })}
          </Text>
          {sent.level ? (
            <Text style={[styles.hint, { color: theme.tokens.text.secondary }]}>
              {sent.level === 'full' ? m.pair_level_full() : m.pair_level_view()}
            </Text>
          ) : null}
          <Pressable accessibilityRole="button" disabled={sending} onPress={() => void cancel()} style={styles.cancelBtn}>
            <Text style={[styles.cancelText, { color: theme.tokens.status.error }]}>{m.company_share_cancel_btn()}</Text>
          </Pressable>
        </View>
      ) : activeMembersError ? (
        <View style={styles.sentBox}>
          <Text style={[styles.hint, { color: theme.tokens.status.error }]}>{activeMembersError}</Text>
          <Pressable
            accessibilityRole="button"
            disabled={sending}
            onPress={retry}
            style={[styles.retryBtn, { borderColor: theme.tokens.border.default }]}
          >
            <Text style={[styles.retryText, { color: theme.tokens.text.primary }]}>{m.company_retry()}</Text>
          </Pressable>
        </View>
      ) : colleagues.length === 0 ? (
        <Text style={[styles.hint, { color: theme.tokens.text.muted }]}>{m.company_share_no_colleagues()}</Text>
      ) : (
        <>
          <View style={styles.rowWrap}>
            {colleagues.map((member) => {
              const on = selectedMember === member.account;
              return (
                <Pressable
                  key={member.account}
                  accessibilityRole="button"
                  disabled={sending}
                  onPress={() => setSelectedMember(member.account)}
                  style={[
                    styles.chip,
                    { borderColor: on ? theme.tokens.accent.base : theme.tokens.border.default },
                    on && { backgroundColor: theme.tokens.accent.dim },
                  ]}
                >
                  <View style={[styles.dot, { backgroundColor: member.online ? theme.tokens.status.success : theme.tokens.text.muted }]} />
                  <OrgPhoto
                    server={server}
                    slug={activeOrg.slug}
                    account={member.account}
                    displayName={member.display_name}
                    avatarUrl={member.avatar_url}
                    avatarVersion={member.avatar_version}
                    size={24}
                  />
                  <Text style={[styles.chipText, { color: on ? theme.tokens.accent.base : theme.tokens.text.primary }]}>
                    {formatMemberLabel(member.account, member.display_name)}
                  </Text>
                </Pressable>
              );
            })}
          </View>
          <TextInput
            value={note}
            onChangeText={setNote}
            placeholder={m.company_share_note_placeholder()}
            placeholderTextColor={theme.tokens.text.muted}
            editable={!sending}
            style={[styles.input, { color: theme.tokens.text.primary, borderColor: theme.tokens.border.default }]}
          />
          <Pressable
            accessibilityRole="button"
            disabled={sending || !selectedMember}
            onPress={() => void send()}
            style={[styles.sendBtn, { backgroundColor: theme.tokens.accent.base, opacity: sending || !selectedMember ? 0.5 : 1 }]}
          >
            <Text style={[styles.sendBtnText, { color: theme.tokens.text.inverse }]}>
              {sending ? m.company_share_sending() : m.company_share_send_btn()}
            </Text>
          </Pressable>
        </>
      )}
      </View>
    </KeyboardAvoidingView>
  );
}

const styles = StyleSheet.create((theme) => ({
  box: { borderWidth: 1, borderRadius: theme.base.radius.md, padding: theme.base.space[3], gap: theme.base.space[2] },
  title: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  hint: { fontSize: theme.base.text.xs },
  loadingRow: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  retryBtn: {
    minHeight: 44,
    alignSelf: 'flex-start',
    borderWidth: 1,
    borderRadius: theme.base.radius.md,
    paddingHorizontal: theme.base.space[3],
    justifyContent: 'center',
  },
  retryText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium },
  rowWrap: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[2] },
  chip: {
    minHeight: 44,
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[1.5],
    borderWidth: 1,
    borderRadius: theme.base.radius.full,
    paddingHorizontal: theme.base.space[3],
  },
  dot: { width: 7, height: 7, borderRadius: theme.base.radius.full },
  chipText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium },
  input: {
    minHeight: 44,
    borderWidth: 1,
    borderRadius: theme.base.radius.md,
    paddingHorizontal: theme.base.space[3],
    fontSize: theme.base.text.sm,
  },
  sendBtn: { minHeight: 44, borderRadius: theme.base.radius.md, alignItems: 'center', justifyContent: 'center' },
  sendBtnText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  sentBox: { gap: theme.base.space[1.5] },
  sentText: { fontSize: theme.base.text.sm },
  cancelBtn: { minHeight: 44, justifyContent: 'center', alignSelf: 'flex-start' },
  cancelText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium },
}));
