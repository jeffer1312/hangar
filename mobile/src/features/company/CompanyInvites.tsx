import { useEffect, useRef, useState } from 'react';
import { ActivityIndicator, Platform, Pressable, ScrollView, Text, TextInput, View } from 'react-native';
import { useRouter } from 'expo-router';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import {
  acceptOrgPairInvite,
  acceptPair,
  cancelOrgSessionInvite,
  completeOrgSessionInvite,
  declineOrgSessionInvite,
  getOrgSessionInviteLink,
  isReachRefusal,
  listOrgSessionInvites,
  newReceivedInviteIds,
  parseInviteLink,
  redeemInvite,
  registrarDiag,
  revokeLocalOrgSessionInvite,
  type OrgPairLevel,
  type OrgSessionInvite,
  type Server,
} from '@hangar/core';
import { useServers } from '../../stores/servers';
import { useSessions } from '../../stores/sessions';
import { listedRows } from '../bench/listedSessions';
import { Sheet } from '../../ui/Sheet';
import { LevelChoice } from '../pair/PairInviteSheet';
import { toast } from '../../ui/Toast';
import { haptic } from '../../ui/haptics';
import { notify } from '../../ui/notify';
import * as m from '@hangar/core/src/paraglide/messages';
import { formatMemberLabel, isConnectUnlinkedError, orgErrorText, pausesConnectInvitesPoll } from './helpers';
import { CompanyInvitesButton, useCompanyInvites } from './CompanyInvitesBanner';
import { OrgPhoto } from './OrgPhoto';
import { CreateSessionSheet, type PairOpenBody } from '../create/CreateSessionSheet';

export { CompanyInvitesButton, useCompanyInvites };

const POLL_MS = 20_000;
/** Sem o Connect ligado ou sem autorização da máquina, confere só de vez em quando (espelha o nativo). */
export const CONNECT_OFF_RECHECK_MS = 600_000;
const EMPTY_IDS: string[] = [];

let pollSeq = 0;
let manualSeq = 0;
let publishedSeq = 0;
let manualInFlightKey = '';
let manualInFlightCount = 0;
let currentPollKey = '';
let connectOffAt: number | null = null;
// Recebidos da última leitura boa do servidor ativo: só o que entra depois dela avisa.
let lastReceived: { key: string; ids: string[] } | null = null;

export function shouldPollCompanyInvites(connectOffForMs: number | null): boolean {
  return connectOffForMs === null || connectOffForMs >= CONNECT_OFF_RECHECK_MS;
}

function announceInvite(inv: OrgSessionInvite, serverKey: string): void {
  const who = formatMemberLabel(inv.from_account, inv.from_display_name);
  const body = inv.kind === 'pair'
    ? m.company_invite_toast_pair({ who, sessao: inv.session_name })
    : m.company_invite_toast_share({ who, sessao: inv.session_name });
  notify(m.company_invite_toast_title(), body, {
    label: m.company_invite_toast_open(),
    // A folha mostra a caixa do servidor ativo: trocado depois do aviso, o botão abriria convites de outra máquina.
    onPress: () => { if (currentPollKey === serverKey) useCompanyInvites.getState().setOpen(true); },
  });
}

function serverIdentity(server: Server | null | undefined): string {
  return server && !server.invite ? `${server.id}@${server.baseUrl}#${server.token ?? ''}` : '';
}

/** Identidade estável da máquina + conta sem o token: preserva marcadores de recuperação quando o token renova. */
function recoveryIdentity(server: Server | null | undefined): string {
  return server && !server.invite ? `${server.id}@${server.baseUrl}|${server.connectHost ?? ''}` : '';
}

async function pollServer(server: Server, expectedKey: string, recoveryKey: string, userInitiated = false) {
  if (!expectedKey || currentPollKey !== expectedKey) return;
  if (!userInitiated && manualInFlightCount > 0 && manualInFlightKey === expectedKey) return;
  const seq = ++pollSeq;
  const myManual = userInitiated ? ++manualSeq : manualSeq;
  const isStale = () =>
    currentPollKey !== expectedKey || (userInitiated ? myManual !== manualSeq : seq !== pollSeq || myManual !== manualSeq);
  if (userInitiated) {
    if (manualInFlightKey !== expectedKey) {
      manualInFlightKey = expectedKey;
      manualInFlightCount = 0;
    }
    manualInFlightCount += 1;
  }
  if (userInitiated || useCompanyInvites.getState().status === 'idle') {
    useCompanyInvites.getState().setLoading(expectedKey, recoveryKey, userInitiated);
  }
  try {
    const res = await listOrgSessionInvites(server);
    if (isStale()) return;
    connectOffAt = null;
    let received = res.received;
    const pendingIds = useCompanyInvites.getState().pendingCompleteByServer[recoveryKey] ?? [];
    if (pendingIds.length > 0) {
      const stillPending = pendingIds.filter((id) => received.some((inv) => inv.id === id));
      for (const id of stillPending) {
        try {
          await completeOrgSessionInvite(server, id);
          if (currentPollKey !== expectedKey) return;
          // Marca a conclusão no `pollSeq` atual: listagens iniciadas antes não republicam o convite.
          useCompanyInvites.getState().markCompleted(recoveryKey, id, pollSeq);
          received = received.filter((inv) => inv.id !== id);
        } catch {
          // Mantém pendente para o botão "Finalizar no Connect" ou próximo ciclo.
        }
      }
      if (isStale()) return;
    }
    if (seq < publishedSeq) return;
    publishedSeq = seq;
    const ids = received.map((inv) => inv.id);
    const fresh = new Set(newReceivedInviteIds(lastReceived?.key === expectedKey ? lastReceived.ids : null, ids));
    lastReceived = { key: expectedKey, ids };
    useCompanyInvites.getState().setData(expectedKey, recoveryKey, server, received, res.sent, seq);
    for (const inv of received) if (fresh.has(inv.id)) announceInvite(inv, expectedKey);
  } catch (err) {
    if (isStale()) return;
    if (pausesConnectInvitesPoll(err)) {
      connectOffAt = Date.now();
    }
    if (isConnectUnlinkedError(err)) {
      if (userInitiated) manualSeq += 1;
      useCompanyInvites.getState().setUnlinked(expectedKey, recoveryKey);
    } else if (userInitiated) {
      manualSeq += 1;
      useCompanyInvites.getState().setError(expectedKey, recoveryKey, orgErrorText(err), true);
    } else {
      const detail = orgErrorText(err);
      registrarDiag({ evento: 'company_inbox_poll_failed', nivel: 'aviso', local_only: true, codigo: 'company_inbox_poll_failed', detalhe: detail });
      console.warn('company_inbox_poll_failed', detail);
    }
  } finally {
    if (userInitiated && manualInFlightKey === expectedKey) {
      manualInFlightCount = Math.max(0, manualInFlightCount - 1);
    }
  }
}

export function useCompanyInvitesPolling() {
  const server = useServers((s) => s.active());
  const activeKey = serverIdentity(server);
  const recKey = recoveryIdentity(server);

  useEffect(() => {
    currentPollKey = activeKey;
    pollSeq += 1;
    manualSeq += 1;
    publishedSeq = pollSeq;
    manualInFlightKey = '';
    manualInFlightCount = 0;
    connectOffAt = null;
    lastReceived = null;
    if (!server || server.invite || !activeKey) {
      useCompanyInvites.getState().clear('', '');
      return;
    }
    useCompanyInvites.getState().clear(activeKey, recKey);
    void pollServer(server, activeKey, recKey);
    const id = setInterval(() => {
      if (shouldPollCompanyInvites(connectOffAt === null ? null : Date.now() - connectOffAt)) {
        void pollServer(server, activeKey, recKey);
      }
    }, POLL_MS);
    return () => clearInterval(id);
  }, [activeKey, recKey]);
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
  const router = useRouter();
  const { theme } = useUnistyles();
  const open = useCompanyInvites((s) => s.open);
  const setOpen = useCompanyInvites((s) => s.setOpen);
  const status = useCompanyInvites((s) => s.status);
  const loadError = useCompanyInvites((s) => s.loadError);
  const received = useCompanyInvites((s) => s.received);
  const sent = useCompanyInvites((s) => s.sent);
  const pendingComplete = useCompanyInvites((s) => s.pendingCompleteByServer[s.recoveryKey] ?? EMPTY_IDS);
  const sourceServer = useCompanyInvites((s) => s.sourceServer);
  const sourceKey = useCompanyInvites((s) => s.serverKey);
  const sourceRecoveryKey = useCompanyInvites((s) => s.recoveryKey);
  const activeServer = useServers((s) => s.active());
  const servers = useServers((s) => s.servers);
  const rows = useSessions((s) => listedRows(s.rows));

  const [responding, setResponding] = useState<OrgSessionInvite | null>(null);
  const [mode, setMode] = useState<'existing' | 'new'>('existing');
  const [chosenKey, setChosenKey] = useState<string | null>(null);
  const [createdFallback, setCreatedFallback] = useState<{ serverId: string; name: string } | null>(null);
  const [pendingShareNav, setPendingShareNav] = useState<Record<string, { serverId: string; session: string }>>({});
  const [level, setLevel] = useState<OrgPairLevel>('view');
  const [newName, setNewName] = useState('');
  // O pedido de abertura montado pelas escolhas da nova sessão (pasta, agente, conta, modo); `null` enquanto carrega.
  const [pairBody, setPairBody] = useState<PairOpenBody | null>(null);
  const [busy, setBusy] = useState(false);
  // O endereço daqui não abriu de fora: fica na folha, junto do botão que tenta de novo com o mesmo convite.
  const [reachError, setReachError] = useState<string | null>(null);
  const lastPairInviteIdRef = useRef<string | null>(null);
  const scroll = useRef<ScrollView>(null);
  // Lista e resposta dividem a rolagem: cada uma começa do topo.
  useEffect(() => { scroll.current?.scrollTo({ y: 0, animated: false }); }, [responding?.id]);

  // Limpa qualquer resposta em andamento quando o servidor de origem dos convites mudar.
  useEffect(() => {
    setResponding(null);
    setCreatedFallback(null);
  }, [sourceKey]);

  const originServer = sourceServer ?? (activeServer && !activeServer.invite ? activeServer : null);
  const originKey = sourceKey || serverIdentity(originServer);
  const originRecoveryKey = sourceRecoveryKey || recoveryIdentity(originServer);

  // Ao abrir a folha manualmente, dispara consulta iniciada pelo usuário para mostrar erro com retry caso falhe.
  useEffect(() => {
    if (!open || !originServer || !originKey) return;
    void pollServer(originServer, originKey, originRecoveryKey, true);
  }, [open, originKey, originRecoveryKey]);

  const baseOwnRows = rows.filter((r) => r.state !== 'dead' && !r.outside && servers.some((s) => s.id === r.serverId && !s.invite));
  const ownRows = createdFallback && !baseOwnRows.some((r) => r.serverId === createdFallback.serverId && r.name === createdFallback.name)
    ? [
        ...baseOwnRows,
        {
          serverId: createdFallback.serverId,
          serverLabel: servers.find((s) => s.id === createdFallback.serverId)?.label ?? createdFallback.serverId,
          name: createdFallback.name,
          pair_peers: [] as string[],
        },
      ]
    : baseOwnRows;

  const pickedRow = mode === 'existing' ? ownRows.find((r) => `${r.serverId}::${r.name}` === chosenKey) : null;
  const pairOpens = mode === 'new'
    ? (newName.trim() ? [newName.trim()] : [])
    : pickedRow
      ? [pickedRow.name, ...(pickedRow.pair_peers ?? []).filter((p) => !p.includes('::'))]
      : [];

  // Sessão nova só sai com as escolhas lidas da máquina da caixa.
  // O aceite leva minutos: a folha pode fechar, e o resultado chega como aviso.
  const accepting = busy && responding !== null;
  const confirmDisabled = busy || (mode === 'new' && !pairBody);

  const retryComplete = async (id: string) => {
    if (!originServer || busy) return;
    setBusy(true);
    try {
      await completeOrgSessionInvite(originServer, id);
      useCompanyInvites.getState().markCompleted(originRecoveryKey, id, pollSeq);
      await pollServer(originServer, originKey, originRecoveryKey, true);
      const nav = Object.hasOwn(pendingShareNav, id) ? pendingShareNav[id] : undefined;
      if (nav) {
        setPendingShareNav((prev) => {
          const next = { ...prev };
          delete next[id];
          return next;
        });
      }
      haptic.success();
      toast.ok(nav ? m.company_inbox_accepted_share() : m.company_inbox_accepted_pair());
      if (nav) {
        setOpen(false);
        router.push(`/s/${encodeURIComponent(nav.serverId)}/${encodeURIComponent(nav.session)}` as never);
      }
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
      // Cadastra o acesso sem trocar a máquina ativa antes de `/complete` confirmar: se falhar, a caixa continua na origem.
      const saved = useServers.getState().addInvite(redeemed, false);
      try {
        await completeOrgSessionInvite(originServer, invite.id);
        useCompanyInvites.getState().markCompleted(originRecoveryKey, invite.id, pollSeq);
        await pollServer(originServer, originKey, originRecoveryKey, true);
        haptic.success();
        toast.ok(m.company_inbox_accepted_share());
        setOpen(false);
        router.push(`/s/${encodeURIComponent(saved.id)}/${encodeURIComponent(redeemed.session)}` as never);
      } catch {
        // Falha de `/complete` não exibe toast: mantém apenas a ação "Finalizar no Connect".
        useCompanyInvites.getState().markPendingComplete(originRecoveryKey, invite.id);
        setPendingShareNav((prev) => ({ ...prev, [invite.id]: { serverId: saved.id, session: redeemed.session } }));
      }
    } catch (err) {
      toast.erro(orgErrorText(err));
    } finally {
      setBusy(false);
    }
  };

  const confirmPair = async () => {
    if (!originServer || !responding || confirmDisabled) return;
    setBusy(true);
    setReachError(null);
    try {
      let completePending = false;
      if (mode === 'new') {
        const name = newName.trim();
        if (!name) throw new Error(m.company_inbox_new_name_placeholder());
        const res = await acceptOrgPairInvite(originServer, responding.id, { new_session: { ...pairBody, name }, level });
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
        // Falha de `/complete` com a folha aberta não exibe toast: mantém apenas a ação "Finalizar no Connect".
        useCompanyInvites.getState().markPendingComplete(originRecoveryKey, responding.id);
        if (!useCompanyInvites.getState().open) toast.ok(m.company_inbox_accepted_pair_pending());
        setResponding(null);
        setCreatedFallback(null);
      } else {
        useCompanyInvites.getState().markCompleted(originRecoveryKey, responding.id, pollSeq);
        await pollServer(originServer, originKey, originRecoveryKey, true);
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
      } else if (isReachRefusal(err)) {
        setReachError(err.message);
        if (!useCompanyInvites.getState().open) toast.erro(err.message);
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
      useCompanyInvites.getState().markCompleted(originRecoveryKey, id, pollSeq);
      await pollServer(originServer, originKey, originRecoveryKey, true);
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
      const alreadyRevoked = (useCompanyInvites.getState().revokedLocalByServer[originRecoveryKey] ?? []).includes(id);
      if (!alreadyRevoked) {
        const localRes = await revokeLocalOrgSessionInvite(originServer, id);
        let revokedAnywhere = localRes.found;
        let firstHttpErr: unknown = null;
        if (!revokedAnywhere) {
          for (const srv of servers.filter((s) => !s.invite && s.id !== originServer.id)) {
            if (srv.disabled) continue;
            try {
              const res = await revokeLocalOrgSessionInvite(srv, id);
              if (res.found) {
                revokedAnywhere = true;
                break;
              }
            } catch (err) {
              const status = (err as { status?: number } | null)?.status;
              if (typeof status === 'number' && status >= 400 && firstHttpErr === null) {
                firstHttpErr = err;
              }
            }
          }
        }
        if (!revokedAnywhere) {
          throw firstHttpErr ?? new Error(m.company_inbox_cancel_origin_unreachable());
        }
        useCompanyInvites.getState().markRevokedLocal(originRecoveryKey, id);
      }
      await cancelOrgSessionInvite(originServer, id);
      useCompanyInvites.getState().clearRevokedLocal(originRecoveryKey, id);
      await pollServer(originServer, originKey, originRecoveryKey, true);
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
      dismissible={!busy || accepting}
      onDismiss={() => {
        if (!accepting) setResponding(null);
        setOpen(false);
      }}
      scrollable
    >
      <ScrollView ref={scroll} keyboardShouldPersistTaps="handled" keyboardDismissMode="on-drag" contentContainerStyle={styles.sheetInner}>
        <Text style={[styles.sheetTitle, { color: theme.tokens.text.primary }]} accessibilityRole="header">
          {responding ? m.company_inbox_accept_title() : m.company_inbox_title()}
        </Text>

        {responding ? (
          <>
            <InviteFrom invite={responding} server={sourceServer} />
            {responding.note ? <Text style={[styles.body, { color: theme.tokens.text.primary }]}>{responding.note}</Text> : null}
            <View style={styles.rowBtns}>
              <Pressable
                accessibilityRole="button"
                onPress={() => { setMode('existing'); setPairBody(null); }}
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
                {/* As escolhas da nova sessão, na máquina da caixa: o aceite leva o mesmo pedido da criação. */}
                {/* Com o aceite em voo as escolhas travam: o pedido já saiu com as de antes. */}
                {originServer ? (
                  <View pointerEvents={busy ? 'none' : 'auto'} accessibilityState={{ disabled: busy }} style={busy ? styles.locked : undefined}>
                    <CreateSessionSheet key={responding.id} layout="pair" initial={{ server: originServer.id }} onPairBody={setPairBody} pairName={newName.trim()} />
                  </View>
                ) : null}
              </>
            )}

            <LevelChoice level={level} onChange={setLevel} opens={pairOpens} />
            {busy ? <Text style={[styles.hint, { color: theme.tokens.text.secondary }]}>{m.pair_accept_checking()}</Text> : null}
            {reachError ? <Text style={[styles.hint, { color: theme.tokens.status.error }]} accessibilityRole="alert" selectable>{reachError}</Text> : null}

            <View style={styles.rowBtns}>
              <Pressable accessibilityRole="button" disabled={busy} onPress={() => setResponding(null)} style={[styles.modeBtn, { borderColor: theme.tokens.border.default }]}>
                <Text style={[styles.modeBtnText, { color: theme.tokens.text.primary }]}>{m.comum_voltar()}</Text>
              </Pressable>
              <Pressable accessibilityRole="button" disabled={confirmDisabled} accessibilityState={{ disabled: confirmDisabled, busy }}
                onPress={() => void confirmPair()} style={[styles.primaryBtn, { backgroundColor: theme.tokens.accent.base, opacity: confirmDisabled ? 0.5 : 1 }]}>
                <Text style={[styles.primaryBtnText, { color: theme.tokens.text.inverse }]}>
                  {busy ? m.pair_accept_preparing() : reachError ? m.share_reach_retry() : m.company_inbox_confirm_pair()}
                </Text>
              </Pressable>
            </View>
          </>
        ) : (
          <>
            {status === 'unlinked' ? (
              <Text style={[styles.hint, { color: theme.tokens.text.muted }]}>{m.company_connect_off_body()}</Text>
            ) : status === 'loading' || status === 'idle' ? (
              <View style={styles.loadingRow}>
                <ActivityIndicator color={theme.tokens.accent.base} accessibilityLabel={m.company_loading()} />
                <Text style={[styles.hint, { color: theme.tokens.text.muted }]}>{m.company_loading()}</Text>
              </View>
            ) : status === 'error' ? (
              <View style={styles.card}>
                <Text style={[styles.hint, { color: theme.tokens.status.error }]}>
                  {loadError ?? m.company_load_failed({ error: '' })}
                </Text>
                {originServer ? (
                  <Pressable
                    accessibilityRole="button"
                    disabled={busy}
                    onPress={() => void pollServer(originServer, originKey, originRecoveryKey, true)}
                    style={[styles.modeBtn, { borderColor: theme.tokens.border.default }]}
                  >
                    <Text style={[styles.modeBtnText, { color: theme.tokens.text.primary }]}>{m.company_retry()}</Text>
                  </Pressable>
                ) : null}
              </View>
            ) : received.length === 0 ? (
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
                    <InviteFrom invite={inv} server={sourceServer} />
                    {inv.session_name ? <Text style={[styles.mono, { color: theme.tokens.text.primary }]}>{inv.session_name}</Text> : null}
                    {inv.note ? <Text style={[styles.body, { color: theme.tokens.text.primary }]}>{inv.note}</Text> : null}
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
                                if (lastPairInviteIdRef.current !== inv.id) {
                                  setNewName('');
                                  lastPairInviteIdRef.current = inv.id;
                                }
                                setResponding(inv);
                                setReachError(null);
                                setPairBody(null);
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
      </ScrollView>
    </Sheet>
  );
}

/** Quem mandou o convite: a foto e "de <pessoa> em <empresa>". */
function InviteFrom({ invite, server }: { invite: OrgSessionInvite; server: Server | null | undefined }) {
  const { theme } = useUnistyles();
  return (
    <View style={styles.fromRow}>
      <OrgPhoto
        server={server}
        slug={invite.org_slug}
        account={invite.from_account}
        displayName={invite.from_display_name}
        avatarUrl={invite.from_avatar_url}
        avatarVersion={invite.from_avatar_version}
        size={28}
      />
      <Text style={[styles.hint, styles.flex1, { color: theme.tokens.text.secondary }]}>
        {m.company_inbox_from({
          who: formatMemberLabel(invite.from_account, invite.from_display_name),
          org: invite.org_name || invite.org_slug,
        })}
      </Text>
    </View>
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
  locked: { opacity: 0.6 },
  fromRow: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  loadingRow: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  cancelTap: { minHeight: 44, justifyContent: 'center', paddingHorizontal: theme.base.space[1] },
}));
