import { Pressable, Text, type StyleProp, type ViewStyle } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { create } from 'zustand';
import type { OrgSessionInvite, Server } from '@hangar/core';
import { Icon } from '../../ui/Icon';
import { superficie } from '../../theme/superficie';
import * as m from '../../paraglide/messages';

interface InboxStore {
  serverKey: string;
  recoveryKey: string;
  sourceServer: Server | null;
  status: 'idle' | 'loading' | 'ready' | 'unlinked' | 'error';
  loadError: string | null;
  received: OrgSessionInvite[];
  sent: OrgSessionInvite[];
  /** Convites já aceitos localmente cujo `/complete` ainda aguarda confirmação no Connect, por identidade de máquina/conta (sem token). */
  pendingCompleteByServer: Record<string, string[]>;
  /** Convites concluídos localmente (id -> seq do poll no momento da conclusão) para que listagens iniciadas antes não os reexibam. */
  completedAtSeqByServer: Record<string, Record<string, number>>;
  /** Convites enviados cuja revogação local na 8766 já terminou, preservada entre tentativas por identidade de máquina/conta. */
  revokedLocalByServer: Record<string, string[]>;
  open: boolean;
  setOpen(open: boolean): void;
  setLoading(serverKey: string, recoveryKey: string): void;
  setUnlinked(serverKey: string, recoveryKey: string): void;
  setError(serverKey: string, recoveryKey: string, error: string): void;
  setData(
    serverKey: string,
    recoveryKey: string,
    sourceServer: Server,
    received: OrgSessionInvite[],
    sent: OrgSessionInvite[],
    requestStartedSeq: number,
  ): void;
  markPendingComplete(recoveryKey: string, id: string): void;
  clearPendingComplete(recoveryKey: string, id: string): void;
  markCompleted(recoveryKey: string, id: string, completedSeq: number): void;
  markRevokedLocal(recoveryKey: string, id: string): void;
  clearRevokedLocal(recoveryKey: string, id: string): void;
  clear(nextKey?: string, nextRecoveryKey?: string): void;
}

export const useCompanyInvites = create<InboxStore>((set) => ({
  serverKey: '',
  recoveryKey: '',
  sourceServer: null,
  status: 'idle',
  loadError: null,
  received: [],
  sent: [],
  pendingCompleteByServer: {},
  completedAtSeqByServer: {},
  revokedLocalByServer: {},
  open: false,
  setOpen: (open) => set({ open }),
  setLoading: (serverKey, recoveryKey) =>
    set((s) => ({
      serverKey,
      recoveryKey,
      status: s.status === 'ready' && s.serverKey === serverKey ? 'ready' : 'loading',
      loadError: null,
    })),
  setUnlinked: (serverKey, recoveryKey) =>
    set({
      serverKey,
      recoveryKey,
      sourceServer: null,
      status: 'unlinked',
      loadError: null,
      received: [],
      sent: [],
    }),
  setError: (serverKey, recoveryKey, error) =>
    set((s) => ({
      serverKey,
      recoveryKey,
      status: s.status === 'ready' && s.serverKey === serverKey ? 'ready' : 'error',
      loadError: s.status === 'ready' && s.serverKey === serverKey ? null : error,
    })),
  setData: (serverKey, recoveryKey, sourceServer, received, sent, requestStartedSeq) =>
    set((s) => {
      const completedMap = s.completedAtSeqByServer[recoveryKey];
      const filteredReceived = completedMap
        ? received.filter((inv) => {
            const doneAt = Object.hasOwn(completedMap, inv.id) ? completedMap[inv.id] : undefined;
            return doneAt === undefined || requestStartedSeq > doneAt;
          })
        : received;

      let completedAtSeqByServer = s.completedAtSeqByServer;
      if (completedMap) {
        const nextCompleted: Record<string, number> = {};
        for (const [id, doneAt] of Object.entries(completedMap)) {
          // Mantém a marca até chegar uma listagem iniciada depois da conclusão sem o item.
          if (requestStartedSeq <= doneAt || received.some((inv) => inv.id === id)) {
            nextCompleted[id] = doneAt;
          }
        }
        completedAtSeqByServer = { ...s.completedAtSeqByServer };
        if (Object.keys(nextCompleted).length > 0) completedAtSeqByServer[recoveryKey] = nextCompleted;
        else delete completedAtSeqByServer[recoveryKey];
      }

      const existingPending = s.pendingCompleteByServer[recoveryKey];
      const nextPending = existingPending
        ? existingPending.filter((id) => filteredReceived.some((inv) => inv.id === id))
        : [];
      const pendingCompleteByServer = { ...s.pendingCompleteByServer };
      if (nextPending.length > 0) {
        pendingCompleteByServer[recoveryKey] = nextPending;
      } else {
        delete pendingCompleteByServer[recoveryKey];
      }
      return {
        serverKey,
        recoveryKey,
        sourceServer,
        status: 'ready',
        loadError: null,
        received: filteredReceived,
        sent,
        pendingCompleteByServer,
        completedAtSeqByServer,
      };
    }),
  markPendingComplete: (recoveryKey, id) =>
    set((s) => {
      if (!recoveryKey) return s;
      const prev = s.pendingCompleteByServer[recoveryKey] ?? [];
      if (prev.includes(id)) return s;
      return {
        pendingCompleteByServer: { ...s.pendingCompleteByServer, [recoveryKey]: [...prev, id] },
      };
    }),
  clearPendingComplete: (recoveryKey, id) =>
    set((s) => {
      if (!recoveryKey) return s;
      const prev = s.pendingCompleteByServer[recoveryKey];
      if (!prev) return s;
      const next = prev.filter((item) => item !== id);
      const pendingCompleteByServer = { ...s.pendingCompleteByServer };
      if (next.length > 0) pendingCompleteByServer[recoveryKey] = next;
      else delete pendingCompleteByServer[recoveryKey];
      return { pendingCompleteByServer };
    }),
  markCompleted: (recoveryKey, id, completedSeq) =>
    set((s) => {
      if (!recoveryKey) return s;
      const prev = s.completedAtSeqByServer[recoveryKey] ?? {};
      const nextForKey = { ...prev, [id]: Math.max(prev[id] ?? 0, completedSeq) };
      const pendingPrev = s.pendingCompleteByServer[recoveryKey];
      const pendingCompleteByServer = { ...s.pendingCompleteByServer };
      if (pendingPrev) {
        const filtered = pendingPrev.filter((item) => item !== id);
        if (filtered.length > 0) pendingCompleteByServer[recoveryKey] = filtered;
        else delete pendingCompleteByServer[recoveryKey];
      }
      return {
        received: s.received.filter((inv) => inv.id !== id),
        pendingCompleteByServer,
        completedAtSeqByServer: { ...s.completedAtSeqByServer, [recoveryKey]: nextForKey },
      };
    }),
  markRevokedLocal: (recoveryKey, id) =>
    set((s) => {
      if (!recoveryKey) return s;
      const prev = s.revokedLocalByServer[recoveryKey] ?? [];
      if (prev.includes(id)) return s;
      return {
        revokedLocalByServer: { ...s.revokedLocalByServer, [recoveryKey]: [...prev, id] },
      };
    }),
  clearRevokedLocal: (recoveryKey, id) =>
    set((s) => {
      if (!recoveryKey) return s;
      const prev = s.revokedLocalByServer[recoveryKey];
      if (!prev) return s;
      const next = prev.filter((item) => item !== id);
      const revokedLocalByServer = { ...s.revokedLocalByServer };
      if (next.length > 0) revokedLocalByServer[recoveryKey] = next;
      else delete revokedLocalByServer[recoveryKey];
      return { revokedLocalByServer };
    }),
  clear: (nextKey = '', nextRecoveryKey = '') =>
    set({
      serverKey: nextKey,
      recoveryKey: nextRecoveryKey,
      sourceServer: null,
      status: 'idle',
      loadError: null,
      received: [],
      sent: [],
    }),
}));

/** Faixa compacta exibida na lista de sessões do celular quando há convites da empresa pendentes (recebidos ou enviados). */
export function CompanyInvitesBanner() {
  const { theme } = useUnistyles();
  const receivedCount = useCompanyInvites((s) => s.received.length);
  const sentCount = useCompanyInvites((s) => s.sent.length);
  const setOpen = useCompanyInvites((s) => s.setOpen);
  if (receivedCount === 0 && sentCount === 0) return null;

  const hasIncoming = receivedCount > 0;
  const label = hasIncoming
    ? m.company_inbox_badge({ n: String(receivedCount) })
    : m.company_inbox_sent_badge({ n: String(sentCount) });

  return (
    <Pressable
      accessibilityRole="button"
      onPress={() => setOpen(true)}
      style={[
        styles.banner,
        hasIncoming
          ? { backgroundColor: theme.tokens.accent.dim, borderColor: theme.tokens.accent.base }
          : { backgroundColor: superficie(theme, 0.8), borderColor: theme.tokens.border.default },
      ]}
    >
      <Icon name="Users" size={16} color={hasIncoming ? theme.tokens.accent.base : theme.tokens.text.secondary} />
      <Text
        style={[styles.bannerText, { color: hasIncoming ? theme.tokens.accent.base : theme.tokens.text.secondary }]}
        numberOfLines={1}
      >
        {label}
      </Text>
    </Pressable>
  );
}

/** Botão compacto para a barra do tablet (`SessionsBar` e topo recolhido do `TabletShell`). */
export function CompanyInvitesButton({ style }: { style?: StyleProp<ViewStyle> }) {
  const { theme } = useUnistyles();
  const receivedCount = useCompanyInvites((s) => s.received.length);
  const sentCount = useCompanyInvites((s) => s.sent.length);
  const setOpen = useCompanyInvites((s) => s.setOpen);
  if (receivedCount === 0 && sentCount === 0) return null;

  const hasIncoming = receivedCount > 0;
  const count = hasIncoming ? receivedCount : sentCount;
  const label = hasIncoming
    ? m.company_inbox_badge({ n: String(receivedCount) })
    : m.company_inbox_sent_badge({ n: String(sentCount) });

  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={label}
      onPress={() => setOpen(true)}
      style={[
        styles.tabletBtn,
        { backgroundColor: hasIncoming ? theme.tokens.accent.dim : superficie(theme, 0.8) },
        style,
      ]}
    >
      <Icon name="Users" size={16} color={hasIncoming ? theme.tokens.accent.base : theme.tokens.text.secondary} />
      <Text style={[styles.tabletCount, { color: hasIncoming ? theme.tokens.accent.base : theme.tokens.text.secondary }]}>
        {count}
      </Text>
    </Pressable>
  );
}

const styles = StyleSheet.create((theme) => ({
  banner: {
    marginHorizontal: theme.base.space[2],
    marginBottom: theme.base.space[2],
    minHeight: 44,
    borderWidth: 1,
    borderRadius: theme.base.radius.md,
    paddingHorizontal: theme.base.space[3],
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[2],
  },
  bannerText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold, flex: 1 },
  tabletBtn: {
    minHeight: 44,
    minWidth: 44,
    borderRadius: theme.base.radius.md,
    paddingHorizontal: theme.base.space[2],
    flexDirection: 'row',
    alignItems: 'center',
    justifyContent: 'center',
    gap: theme.base.space[1],
  },
  tabletCount: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold },
}));
