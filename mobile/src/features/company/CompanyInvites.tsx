import { useEffect, useState } from 'react';
import { Platform, Pressable, Text, TextInput, View, type StyleProp, type ViewStyle } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { create } from 'zustand';
import {
  acceptOrgPairInvite,
  acceptPair,
  cancelOrgSessionInvite,
  completeOrgSessionInvite,
  declineOrgSessionInvite,
  getOrgSessionInviteLink,
  listOrgSessionInvites,
  parseInviteLink,
  redeemInvite,
  type OrgPairLevel,
  type OrgSessionInvite,
  type Server,
} from '@hangar/core';
import { useServers } from '../../stores/servers';
import { useSessions } from '../../stores/sessions';
import { Sheet } from '../../ui/Sheet';
import { Icon } from '../../ui/Icon';
import { LevelChoice } from '../pair/PairInviteSheet';
import { toast } from '../../ui/Toast';
import { haptic } from '../../ui/haptics';
import * as m from '../../paraglide/messages';
import { formatMemberLabel, isConnectUnlinkedError, orgErrorText } from './helpers';

const POLL_MS = 20_000;

interface InboxStore {
  received: OrgSessionInvite[];
  sent: OrgSessionInvite[];
  open: boolean;
  setOpen(open: boolean): void;
  setData(received: OrgSessionInvite[], sent: OrgSessionInvite[]): void;
  clear(): void;
}

export const useCompanyInvites = create<InboxStore>((set) => ({
  received: [],
  sent: [],
  open: false,
  setOpen: (open) => set({ open }),
  setData: (received, sent) => set({ received, sent }),
  clear: () => set({ received: [], sent: [] }),
}));

async function pollServer(server: Server) {
  try {
    const res = await listOrgSessionInvites(server);
    useCompanyInvites.getState().setData(res.received, res.sent);
  } catch (err) {
    if (isConnectUnlinkedError(err)) {
      useCompanyInvites.getState().clear();
    }
    // Erro transitório fica silencioso (sem banner).
  }
}

export function useCompanyInvitesPolling() {
  const server = useServers((s) => s.active());
  const activeKey = server && !server.invite ? `${server.id}@${server.baseUrl}` : '';

  useEffect(() => {
    if (!server || server.invite) {
      useCompanyInvites.getState().clear();
      return;
    }
    void pollServer(server);
    const id = setInterval(() => void pollServer(server), POLL_MS);
    return () => clearInterval(id);
  }, [activeKey]);
}

/** Faixa compacta exibida na lista de sessões do celular quando há convites da empresa pendentes. */
export function CompanyInvitesBanner() {
  useCompanyInvitesPolling();
  const { theme } = useUnistyles();
  const count = useCompanyInvites((s) => s.received.length);
  const setOpen = useCompanyInvites((s) => s.setOpen);
  if (count === 0) return null;

  return (
    <Pressable
      accessibilityRole="button"
      onPress={() => setOpen(true)}
      style={[styles.banner, { backgroundColor: theme.tokens.accent.dim, borderColor: theme.tokens.accent.base }]}
    >
      <Icon name="Users" size={16} color={theme.tokens.accent.base} />
      <Text style={[styles.bannerText, { color: theme.tokens.accent.base }]} numberOfLines={1}>
        {m.company_inbox_badge({ n: String(count) })}
      </Text>
    </Pressable>
  );
}

/** Botão compacto para a barra do tablet (`SessionsBar`). */
export function CompanyInvitesButton({ style }: { style?: StyleProp<ViewStyle> }) {
  useCompanyInvitesPolling();
  const { theme } = useUnistyles();
  const count = useCompanyInvites((s) => s.received.length);
  const setOpen = useCompanyInvites((s) => s.setOpen);
  if (count === 0) return null;

  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={m.company_inbox_badge({ n: String(count) })}
      onPress={() => setOpen(true)}
      style={[styles.tabletBtn, { backgroundColor: theme.tokens.accent.dim }, style]}
    >
      <Icon name="Users" size={16} color={theme.tokens.accent.base} />
      <Text style={[styles.tabletCount, { color: theme.tokens.accent.base }]}>{count}</Text>
    </Pressable>
  );
}

/** Folha global de convites da empresa, montada em `DeferredOverlays`. */
export function CompanyInvitesSheet() {
  const { theme } = useUnistyles();
  const open = useCompanyInvites((s) => s.open);
  const setOpen = useCompanyInvites((s) => s.setOpen);
  const received = useCompanyInvites((s) => s.received);
  const sent = useCompanyInvites((s) => s.sent);
  const activeServer = useServers((s) => s.active());
  const servers = useServers((s) => s.servers);
  const rows = useSessions((s) => s.rows);

  const [responding, setResponding] = useState<OrgSessionInvite | null>(null);
  const [mode, setMode] = useState<'existing' | 'new'>('existing');
  const [chosenKey, setChosenKey] = useState<string | null>(null);
  const [level, setLevel] = useState<OrgPairLevel>('view');
  const [newName, setNewName] = useState('');
  const [newCwd, setNewCwd] = useState('');
  const [busy, setBusy] = useState(false);

  const ownRows = rows.filter((r) => r.state !== 'dead' && !r.outside && servers.some((s) => s.id === r.serverId && !s.invite));

  const acceptShare = async (invite: OrgSessionInvite) => {
    if (!activeServer || busy) return;
    setBusy(true);
    try {
      const fetched = await getOrgSessionInviteLink(activeServer, invite.id);
      const parsed = parseInviteLink(fetched.link);
      if (!parsed) throw new Error(m.convite_link_invalido());
      const existing = servers.find((s) => s.invite && !s.ephemeral && s.baseUrl === parsed.address)?.token;
      const redeemed = await redeemInvite(fetched.link.trim(), Platform.OS, undefined, existing);
      useServers.getState().addInvite(redeemed, true);
      await completeOrgSessionInvite(activeServer, invite.id).catch(() => {});
      await pollServer(activeServer);
      haptic.success();
      toast.ok(m.company_inbox_accepted_share());
      setOpen(false);
    } catch (err) {
      toast.erro(orgErrorText(err));
    } finally {
      setBusy(false);
    }
  };

  const confirmPair = async () => {
    if (!activeServer || !responding || busy) return;
    setBusy(true);
    try {
      if (mode === 'new') {
        const name = newName.trim();
        if (!name) throw new Error(m.company_inbox_new_name_placeholder());
        const newSession: Record<string, unknown> = { name };
        if (newCwd.trim()) newSession.cwd = newCwd.trim();
        await acceptOrgPairInvite(activeServer, responding.id, { new_session: newSession, level });
      } else {
        const picked = ownRows.find((r) => `${r.serverId}::${r.name}` === chosenKey);
        if (!picked) throw new Error(m.native_par_escolha_sessao());
        if (picked.serverId === activeServer.id) {
          await acceptOrgPairInvite(activeServer, responding.id, { session: picked.name, level });
        } else {
          const targetServer = servers.find((s) => s.id === picked.serverId);
          if (!targetServer) throw new Error(m.native_connection_failed());
          const fetched = await getOrgSessionInviteLink(activeServer, responding.id);
          await acceptPair(picked.name, fetched.link, level, targetServer);
          await completeOrgSessionInvite(activeServer, responding.id).catch(() => {});
        }
      }
      await pollServer(activeServer);
      haptic.success();
      toast.ok(m.company_inbox_accepted_pair());
      setResponding(null);
      setOpen(false);
    } catch (err) {
      toast.erro(orgErrorText(err));
    } finally {
      setBusy(false);
    }
  };

  const decline = async (id: string) => {
    if (!activeServer || busy) return;
    setBusy(true);
    try {
      await declineOrgSessionInvite(activeServer, id);
      await pollServer(activeServer);
      toast.ok(m.company_inbox_declined());
    } catch (err) {
      toast.erro(orgErrorText(err));
    } finally {
      setBusy(false);
    }
  };

  const cancelSent = async (id: string) => {
    if (!activeServer || busy) return;
    setBusy(true);
    try {
      await cancelOrgSessionInvite(activeServer, id);
      await pollServer(activeServer);
    } catch (err) {
      toast.erro(orgErrorText(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Sheet open={open} sizes={['auto', 'large']} onDismiss={() => { setResponding(null); setOpen(false); }} scrollable>
      <View style={styles.sheetInner}>
        <Text style={[styles.sheetTitle, { color: theme.tokens.text.primary }]} accessibilityRole="header">
          {responding ? m.company_inbox_accept_title() : m.company_inbox_title()}
        </Text>

        {responding ? (
          <>
            <Text style={[styles.hint, { color: theme.tokens.text.secondary }]}>
              {m.company_inbox_from({
                who: formatMemberLabel(responding.from_account, responding.from_display_name),
                org: responding.org_name || responding.org_slug,
              })}
            </Text>
            {responding.note ? <Text style={[styles.body, { color: theme.tokens.text.primary }]}>{responding.note}</Text> : null}
            <View style={styles.rowBtns}>
              <Pressable
                accessibilityRole="button"
                onPress={() => setMode('existing')}
                style={[styles.modeBtn, { borderColor: mode === 'existing' ? theme.tokens.accent.base : theme.tokens.border.default }]}
              >
                <Text style={[styles.modeBtnText, { color: mode === 'existing' ? theme.tokens.accent.base : theme.tokens.text.primary }]}>
                  {m.company_inbox_pick_existing()}
                </Text>
              </Pressable>
              <Pressable
                accessibilityRole="button"
                onPress={() => setMode('new')}
                style={[styles.modeBtn, { borderColor: mode === 'new' ? theme.tokens.accent.base : theme.tokens.border.default }]}
              >
                <Text style={[styles.modeBtnText, { color: mode === 'new' ? theme.tokens.accent.base : theme.tokens.text.primary }]}>
                  {m.company_inbox_open_new()}
                </Text>
              </Pressable>
            </View>

            {mode === 'existing' ? (
              ownRows.length === 0 ? (
                <Text style={[styles.hint, { color: theme.tokens.text.muted }]}>{m.company_inbox_no_sessions()}</Text>
              ) : (
                <View style={styles.sessionChoices}>
                  {ownRows.map((row) => {
                    const key = `${row.serverId}::${row.name}`;
                    const picked = chosenKey === key;
                    return (
                      <Pressable
                        key={key}
                        accessibilityRole="button"
                        onPress={() => setChosenKey(key)}
                        style={[
                          styles.sessionBtn,
                          { borderColor: picked ? theme.tokens.accent.base : theme.tokens.border.default },
                          picked && { backgroundColor: theme.tokens.accent.dim },
                        ]}
                      >
                        <Text style={[styles.body, { color: picked ? theme.tokens.accent.base : theme.tokens.text.primary }]} numberOfLines={1}>
                          {servers.filter((s) => !s.invite).length > 1 ? `${row.serverLabel} · ${row.name}` : row.name}
                        </Text>
                      </Pressable>
                    );
                  })}
                </View>
              )
            ) : (
              <>
                <TextInput
                  value={newName}
                  onChangeText={setNewName}
                  placeholder={m.company_inbox_new_name_placeholder()}
                  placeholderTextColor={theme.tokens.text.muted}
                  style={[styles.input, { color: theme.tokens.text.primary, borderColor: theme.tokens.border.default }]}
                />
                <TextInput
                  value={newCwd}
                  onChangeText={setNewCwd}
                  placeholder={m.company_inbox_new_cwd_placeholder()}
                  placeholderTextColor={theme.tokens.text.muted}
                  style={[styles.input, { color: theme.tokens.text.primary, borderColor: theme.tokens.border.default }]}
                />
              </>
            )}

            <LevelChoice level={level} onChange={setLevel} opens={[]} />

            <View style={styles.rowBtns}>
              <Pressable accessibilityRole="button" disabled={busy} onPress={() => setResponding(null)} style={[styles.modeBtn, { borderColor: theme.tokens.border.default }]}>
                <Text style={[styles.modeBtnText, { color: theme.tokens.text.primary }]}>{m.comum_voltar()}</Text>
              </Pressable>
              <Pressable accessibilityRole="button" disabled={busy} onPress={() => void confirmPair()} style={[styles.primaryBtn, { backgroundColor: theme.tokens.accent.base, opacity: busy ? 0.5 : 1 }]}>
                <Text style={[styles.primaryBtnText, { color: theme.tokens.text.inverse }]}>
                  {busy ? m.company_inbox_working() : m.company_inbox_confirm_pair()}
                </Text>
              </Pressable>
            </View>
          </>
        ) : (
          <>
            {received.length === 0 ? (
              <Text style={[styles.hint, { color: theme.tokens.text.muted }]}>{m.company_inbox_empty()}</Text>
            ) : (
              received.map((inv) => {
                const isPair = inv.kind === 'pair';
                return (
                  <View key={inv.id} style={[styles.card, { borderColor: theme.tokens.border.default }]}>
                    <Text style={[styles.cardTitle, { color: theme.tokens.text.primary }]}>
                      {isPair ? m.company_inbox_kind_pair() : m.company_inbox_kind_share()}
                    </Text>
                    <Text style={[styles.hint, { color: theme.tokens.text.secondary }]}>
                      {m.company_inbox_from({
                        who: formatMemberLabel(inv.from_account, inv.from_display_name),
                        org: inv.org_name || inv.org_slug,
                      })}
                    </Text>
                    {inv.session_name ? <Text style={[styles.mono, { color: theme.tokens.text.primary }]}>{inv.session_name}</Text> : null}
                    {inv.note ? <Text style={[styles.body, { color: theme.tokens.text.primary }]}>{inv.note}</Text> : null}
                    <View style={styles.rowBtns}>
                      <Pressable
                        accessibilityRole="button"
                        disabled={busy}
                        onPress={() => {
                          if (isPair) {
                            setResponding(inv);
                            setMode(ownRows.length > 0 ? 'existing' : 'new');
                            setChosenKey(ownRows[0] ? `${ownRows[0].serverId}::${ownRows[0].name}` : null);
                            setLevel('view');
                          } else {
                            void acceptShare(inv);
                          }
                        }}
                        style={[styles.primaryBtn, { backgroundColor: theme.tokens.accent.base, opacity: busy ? 0.5 : 1 }]}
                      >
                        <Text style={[styles.primaryBtnText, { color: theme.tokens.text.inverse }]}>
                          {isPair ? m.company_inbox_respond_pair() : m.company_inbox_open_share()}
                        </Text>
                      </Pressable>
                      <Pressable
                        accessibilityRole="button"
                        disabled={busy}
                        onPress={() => void decline(inv.id)}
                        style={[styles.modeBtn, { borderColor: theme.tokens.border.default }]}
                      >
                        <Text style={[styles.modeBtnText, { color: theme.tokens.text.secondary }]}>{m.company_inbox_decline()}</Text>
                      </Pressable>
                    </View>
                  </View>
                );
              })
            )}

            {sent.length > 0 ? (
              <>
                <Text style={[styles.hint, { color: theme.tokens.text.muted }]}>{m.company_inbox_pending_sent()}</Text>
                {sent.map((inv) => (
                  <View key={inv.id} style={[styles.sentRow, { borderColor: theme.tokens.border.subtle }]}>
                    <Text style={[styles.hint, styles.flex1, { color: theme.tokens.text.primary }]} numberOfLines={1}>
                      {`${inv.kind === 'pair' ? m.company_inbox_kind_pair() : m.company_inbox_kind_share()} → ${formatMemberLabel(inv.to_account, inv.to_display_name)} (${inv.session_name})`}
                    </Text>
                    <Pressable accessibilityRole="button" disabled={busy} onPress={() => void cancelSent(inv.id)} style={styles.cancelTap}>
                      <Text style={[styles.hint, { color: theme.tokens.status.error }]}>{m.company_share_cancel_btn()}</Text>
                    </Pressable>
                  </View>
                ))}
              </>
            ) : null}
          </>
        )}
      </View>
    </Sheet>
  );
}

const styles = StyleSheet.create((theme) => ({
  banner: {
    marginHorizontal: theme.base.space[2],
    marginBottom: theme.base.space[2],
    minHeight: 40,
    borderWidth: 1,
    borderRadius: theme.base.radius.md,
    paddingHorizontal: theme.base.space[3],
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[2],
  },
  bannerText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold, flex: 1 },
  tabletBtn: {
    minHeight: 36,
    minWidth: 40,
    borderRadius: theme.base.radius.md,
    paddingHorizontal: theme.base.space[2],
    flexDirection: 'row',
    alignItems: 'center',
    justifyContent: 'center',
    gap: theme.base.space[1],
  },
  tabletCount: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold },
  sheetInner: { padding: theme.base.space[4], gap: theme.base.space[3] },
  sheetTitle: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold },
  card: { borderWidth: 1, borderRadius: theme.base.radius.md, padding: theme.base.space[3], gap: theme.base.space[2] },
  cardTitle: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  body: { fontSize: theme.base.text.sm },
  hint: { fontSize: theme.base.text.xs },
  mono: { fontSize: theme.base.text.xs, fontFamily: theme.base.fontMono },
  rowBtns: { flexDirection: 'row', gap: theme.base.space[2] },
  primaryBtn: { flex: 1, minHeight: 44, borderRadius: theme.base.radius.md, alignItems: 'center', justifyContent: 'center', paddingHorizontal: theme.base.space[3] },
  primaryBtnText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  modeBtn: { flex: 1, minHeight: 44, borderWidth: 1, borderRadius: theme.base.radius.md, alignItems: 'center', justifyContent: 'center', paddingHorizontal: theme.base.space[2] },
  modeBtnText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium },
  sessionChoices: { gap: theme.base.space[1.5] },
  sessionBtn: { minHeight: 44, borderWidth: 1, borderRadius: theme.base.radius.md, justifyContent: 'center', paddingHorizontal: theme.base.space[3] },
  input: { minHeight: 44, borderWidth: 1, borderRadius: theme.base.radius.md, paddingHorizontal: theme.base.space[3], fontSize: theme.base.text.sm },
  sentRow: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], paddingVertical: theme.base.space[1.5], borderBottomWidth: StyleSheet.hairlineWidth },
  flex1: { flex: 1 },
  cancelTap: { minHeight: 36, justifyContent: 'center', paddingHorizontal: theme.base.space[1] },
}));
