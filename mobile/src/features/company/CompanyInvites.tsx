import { useEffect, useState } from 'react';
import { Platform, Pressable, Text, TextInput, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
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
  revokeLocalOrgSessionInvite,
  type OrgPairLevel,
  type OrgSessionInvite,
  type Server,
} from '@hangar/core';
import { useServers } from '../../stores/servers';
import { useSessions } from '../../stores/sessions';
import { Sheet } from '../../ui/Sheet';
import { LevelChoice } from '../pair/PairInviteSheet';
import { toast } from '../../ui/Toast';
import { haptic } from '../../ui/haptics';
import * as m from '../../paraglide/messages';
import { formatMemberLabel, isConnectUnlinkedError, orgErrorText } from './helpers';
import { CompanyInvitesBanner, CompanyInvitesButton, useCompanyInvites } from './CompanyInvitesBanner';

export { CompanyInvitesBanner, CompanyInvitesButton, useCompanyInvites };

const POLL_MS = 20_000;
const EMPTY_IDS: string[] = [];

let pollSeq = 0;
let currentPollKey = '';

function serverIdentity(server: Server | null | undefined): string {
  return server && !server.invite ? `${server.id}@${server.baseUrl}#${server.token ?? ''}` : '';
}

async function pollServer(server: Server, expectedKey: string) {
  const seq = ++pollSeq;
  try {
    const res = await listOrgSessionInvites(server);
    if (seq !== pollSeq || currentPollKey !== expectedKey) return;
    let received = res.received;
    const pendingIds = useCompanyInvites.getState().pendingCompleteByServer[expectedKey] ?? [];
    if (pendingIds.length > 0) {
      const stillPending = pendingIds.filter((id) => received.some((inv) => inv.id === id));
      for (const id of stillPending) {
        try {
          await completeOrgSessionInvite(server, id);
          useCompanyInvites.getState().clearPendingComplete(expectedKey, id);
          received = received.filter((inv) => inv.id !== id);
        } catch {
          // Mantém pendente para o botão "Finalizar no Connect" ou próximo ciclo.
        }
      }
      if (seq !== pollSeq || currentPollKey !== expectedKey) return;
    }
    useCompanyInvites.getState().setData(expectedKey, server, received, res.sent);
  } catch (err) {
    if (seq !== pollSeq || currentPollKey !== expectedKey) return;
    if (isConnectUnlinkedError(err)) {
      useCompanyInvites.getState().clear(expectedKey, true);
    }
    // Erro transitório fica silencioso (sem banner).
  }
}

export function useCompanyInvitesPolling() {
  const server = useServers((s) => s.active());
  const activeKey = serverIdentity(server);

  useEffect(() => {
    currentPollKey = activeKey;
    pollSeq += 1;
    if (!server || server.invite || !activeKey) {
      useCompanyInvites.getState().clear('');
      return;
    }
    useCompanyInvites.getState().clear(activeKey);
    void pollServer(server, activeKey);
    const id = setInterval(() => void pollServer(server, activeKey), POLL_MS);
    return () => clearInterval(id);
  }, [activeKey]);
}

function createdSessionFromError(err: unknown): string | null {
  if (!err || typeof err !== 'object') return null;
  const e = err as {
    params?: unknown;
    detail?: { params?: unknown };
    envelope?: { params?: unknown };
  };
  const params = e.params ?? e.detail?.params ?? e.envelope?.params;
  if (!params || typeof params !== 'object') return null;
  const created = (params as { created_session?: unknown }).created_session;
  return typeof created === 'string' && created.trim() ? created.trim() : null;
}

/** Folha global de convites da empresa, montada em `DeferredOverlays`. */
export function CompanyInvitesSheet() {
  useCompanyInvitesPolling();
  const { theme } = useUnistyles();
  const open = useCompanyInvites((s) => s.open);
  const setOpen = useCompanyInvites((s) => s.setOpen);
  const received = useCompanyInvites((s) => s.received);
  const sent = useCompanyInvites((s) => s.sent);
  const pendingComplete = useCompanyInvites((s) => s.pendingCompleteByServer[s.serverKey] ?? EMPTY_IDS);
  const sourceServer = useCompanyInvites((s) => s.sourceServer);
  const sourceKey = useCompanyInvites((s) => s.serverKey);
  const activeServer = useServers((s) => s.active());
  const servers = useServers((s) => s.servers);
  const rows = useSessions((s) => s.rows);

  const [responding, setResponding] = useState<OrgSessionInvite | null>(null);
  const [mode, setMode] = useState<'existing' | 'new'>('existing');
  const [chosenKey, setChosenKey] = useState<string | null>(null);
  const [createdFallback, setCreatedFallback] = useState<{ serverId: string; name: string } | null>(null);
  const [level, setLevel] = useState<OrgPairLevel>('view');
  const [newName, setNewName] = useState('');
  const [newCwd, setNewCwd] = useState('');
  const [busy, setBusy] = useState(false);

  // Limpa qualquer resposta em andamento quando o servidor de origem dos convites mudar.
  useEffect(() => {
    setResponding(null);
    setCreatedFallback(null);
  }, [sourceKey]);

  const originServer = sourceServer ?? (activeServer && !activeServer.invite ? activeServer : null);
  const originKey = sourceKey || serverIdentity(originServer);

  const baseOwnRows = rows.filter((r) => r.state !== 'dead' && !r.outside && servers.some((s) => s.id === r.serverId && !s.invite));
  const ownRows = createdFallback && !baseOwnRows.some((r) => r.serverId === createdFallback.serverId && r.name === createdFallback.name)
    ? [
        ...baseOwnRows,
        {
          serverId: createdFallback.serverId,
          serverLabel: servers.find((s) => s.id === createdFallback.serverId)?.label ?? createdFallback.serverId,
          name: createdFallback.name,
        },
      ]
    : baseOwnRows;

  const retryComplete = async (id: string) => {
    if (!originServer || busy) return;
    setBusy(true);
    try {
      await completeOrgSessionInvite(originServer, id);
      useCompanyInvites.getState().clearPendingComplete(originKey, id);
      await pollServer(originServer, originKey);
      haptic.success();
      toast.ok(m.company_inbox_accepted_pair());
    } catch (err) {
      toast.erro(orgErrorText(err));
    } finally {
      setBusy(false);
    }
  };

  const acceptShare = async (invite: OrgSessionInvite) => {
    if (!originServer || busy) return;
    setBusy(true);
    try {
      const fetched = await getOrgSessionInviteLink(originServer, invite.id);
      const parsed = parseInviteLink(fetched.link);
      if (!parsed) throw new Error(m.convite_link_invalido());
      const ownMatch = servers.some((s) => !s.invite && s.baseUrl.replace(/\/+$/, '') === parsed.address.replace(/\/+$/, ''));
      if (ownMatch) throw new Error(m.native_invite_own_server());
      const existing = servers.find((s) => s.invite && !s.ephemeral && s.baseUrl === parsed.address)?.token;
      const redeemed = await redeemInvite(fetched.link.trim(), Platform.OS, undefined, existing);
      useServers.getState().addInvite(redeemed, true);
      try {
        await completeOrgSessionInvite(originServer, invite.id);
        useCompanyInvites.getState().clearPendingComplete(originKey, invite.id);
        await pollServer(originServer, originKey);
        haptic.success();
        toast.ok(m.company_inbox_accepted_share());
        setOpen(false);
      } catch {
        useCompanyInvites.getState().markPendingComplete(originKey, invite.id);
        toast.erro(m.company_inbox_complete_pending());
      }
    } catch (err) {
      toast.erro(orgErrorText(err));
    } finally {
      setBusy(false);
    }
  };

  const confirmPair = async () => {
    if (!originServer || !responding || busy) return;
    setBusy(true);
    try {
      let completePending = false;
      if (mode === 'new') {
        const name = newName.trim();
        if (!name) throw new Error(m.company_inbox_new_name_placeholder());
        const newSession: Record<string, unknown> = { name };
        if (newCwd.trim()) newSession.cwd = newCwd.trim();
        const res = await acceptOrgPairInvite(originServer, responding.id, { new_session: newSession, level });
        completePending = Boolean(res.complete_pending);
      } else {
        const picked = ownRows.find((r) => `${r.serverId}::${r.name}` === chosenKey);
        if (!picked) throw new Error(m.native_par_escolha_sessao());
        if (picked.serverId === originServer.id) {
          const res = await acceptOrgPairInvite(originServer, responding.id, { session: picked.name, level });
          completePending = Boolean(res.complete_pending);
        } else {
          const targetServer = servers.find((s) => s.id === picked.serverId);
          if (!targetServer) throw new Error(m.native_connection_failed());
          const fetched = await getOrgSessionInviteLink(originServer, responding.id);
          await acceptPair(picked.name, fetched.link, level, targetServer);
          try {
            await completeOrgSessionInvite(originServer, responding.id);
          } catch {
            completePending = true;
          }
        }
      }
      if (completePending) {
        useCompanyInvites.getState().markPendingComplete(originKey, responding.id);
        setResponding(null);
        setCreatedFallback(null);
        toast.erro(m.company_inbox_complete_pending());
      } else {
        useCompanyInvites.getState().clearPendingComplete(originKey, responding.id);
        await pollServer(originServer, originKey);
        haptic.success();
        toast.ok(m.company_inbox_accepted_pair());
        setResponding(null);
        setCreatedFallback(null);
        setOpen(false);
      }
    } catch (err) {
      const created = mode === 'new' ? createdSessionFromError(err) : null;
      if (created && originServer) {
        setCreatedFallback({ serverId: originServer.id, name: created });
        setMode('existing');
        setChosenKey(`${originServer.id}::${created}`);
        toast.erro(`${orgErrorText(err)} — ${m.company_inbox_session_created_retry({ session: created })}`);
      } else {
        toast.erro(orgErrorText(err));
      }
    } finally {
      setBusy(false);
    }
  };

  const decline = async (id: string) => {
    if (!originServer || busy) return;
    setBusy(true);
    try {
      await declineOrgSessionInvite(originServer, id);
      useCompanyInvites.getState().clearPendingComplete(originKey, id);
      await pollServer(originServer, originKey);
      toast.ok(m.company_inbox_declined());
    } catch (err) {
      toast.erro(orgErrorText(err));
    } finally {
      setBusy(false);
    }
  };

  const cancelSent = async (id: string) => {
    if (!originServer || busy) return;
    setBusy(true);
    try {
      const alreadyRevoked = (useCompanyInvites.getState().revokedLocalByServer[originKey] ?? []).includes(id);
      if (!alreadyRevoked) {
        const localRes = await revokeLocalOrgSessionInvite(originServer, id);
        let revokedAnywhere = localRes.found;
        let unreachableOther = false;
        if (!revokedAnywhere) {
          for (const srv of servers.filter((s) => !s.invite && s.id !== originServer.id)) {
            try {
              const res = await revokeLocalOrgSessionInvite(srv, id);
              if (res.found) {
                revokedAnywhere = true;
                break;
              }
            } catch (err) {
              const status = (err as { status?: number } | null)?.status;
              if (typeof status === 'number' && status >= 400) {
                throw err;
              }
              unreachableOther = true;
            }
          }
        }
        if (!revokedAnywhere && unreachableOther) {
          throw new Error(m.company_inbox_cancel_origin_unreachable());
        }
        if (revokedAnywhere) {
          useCompanyInvites.getState().markRevokedLocal(originKey, id);
        }
      }
      await cancelOrgSessionInvite(originServer, id);
      useCompanyInvites.getState().clearRevokedLocal(originKey, id);
      await pollServer(originServer, originKey);
    } catch (err) {
      toast.erro(orgErrorText(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Sheet
      open={open}
      sizes={['auto', 'large']}
      dismissible={!busy}
      onDismiss={() => {
        setResponding(null);
        setOpen(false);
      }}
      scrollable
    >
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
                const isPendingComplete = pendingComplete.includes(inv.id);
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
                    {isPendingComplete ? (
                      <Text style={[styles.hint, { color: theme.tokens.status.warning }]}>{m.company_inbox_complete_pending()}</Text>
                    ) : null}
                    <View style={styles.rowBtns}>
                      {isPendingComplete ? (
                        <Pressable
                          accessibilityRole="button"
                          disabled={busy}
                          onPress={() => void retryComplete(inv.id)}
                          style={[styles.primaryBtn, { backgroundColor: theme.tokens.accent.base, opacity: busy ? 0.5 : 1 }]}
                        >
                          <Text style={[styles.primaryBtnText, { color: theme.tokens.text.inverse }]}>
                            {m.company_inbox_finish_connect()}
                          </Text>
                        </Pressable>
                      ) : (
                        <>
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
                        </>
                      )}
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
