import { Pressable, Text, View, type StyleProp, type ViewStyle } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { create } from 'zustand';
import type { OrgSessionInvite, Server } from '@hangar/core';
import { Icon } from '../../ui/Icon';
import { useTourAnchor } from '../tour/TourAnchor';
import * as m from '@hangar/core/src/paraglide/messages';

interface InboxStore {
  serverKey: string;
  recoveryKey: string;
  sourceServer: Server | null;
  status: 'idle' | 'loading' | 'ready' | 'unlinked' | 'error';
  loadError: string | null;
  received: OrgSessionInvite[];
  sent: OrgSessionInvite[];
  /** Evita reaceitar convite cujo `/complete` falhou no Connect. */
  pendingCompleteByServer: Record<string, string[]>;
  /** Impede listagens iniciadas antes da conclusão de reexibir o convite. */
  completedAtSeqByServer: Record<string, Record<string, number>>;
  /** Evita repetir `revoke-local` caso o DELETE remoto falhe e seja tentado de novo. */
  revokedLocalByServer: Record<string, string[]>;
  open: boolean;
  setOpen(open: boolean): void;
  setLoading(serverKey: string, recoveryKey: string, userInitiated?: boolean): void;
  setUnlinked(serverKey: string, recoveryKey: string): void;
  setError(serverKey: string, recoveryKey: string, error: string, userInitiated?: boolean): void;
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
  setLoading: (serverKey, recoveryKey, userInitiated = false) =>
    set((s) => ({
      serverKey,
      recoveryKey,
      status: !userInitiated && s.status === 'ready' && s.serverKey === serverKey ? 'ready' : 'loading',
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
  setError: (serverKey, recoveryKey, error, userInitiated = false) =>
    set((s) => {
      if (!userInitiated && s.status === 'ready' && s.serverKey === serverKey) {
        return s;
      }
      return {
        serverKey,
        recoveryKey,
        status: 'error',
        loadError: error,
      };
    }),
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

/** Botão dos convites da empresa no topo (celular e tablet). O número vermelho conta só os recebidos;
 * com só enviados o botão fica, sem número: é a única porta da folha onde eles se cancelam. */
export function CompanyInvitesButton({ style }: { style?: StyleProp<ViewStyle> }) {
  const receivedCount = useCompanyInvites((s) => s.received.length);
  const sentCount = useCompanyInvites((s) => s.sent.length);
  const setOpen = useCompanyInvites((s) => s.setOpen);
  // A dica fala dos convites recebidos: só com eles o número aparece.
  const anchor = useTourAnchor(receivedCount > 0 ? 'company-invites' : null);
  if (receivedCount === 0 && sentCount === 0) return null;

  const label = receivedCount > 0
    ? m.company_inbox_badge({ n: String(receivedCount) })
    : m.company_inbox_sent_badge({ n: String(sentCount) });

  return (
    <Pressable ref={anchor.ref} onLayout={anchor.onLayout} collapsable={false} accessibilityRole="button" accessibilityLabel={label}
      onPress={() => setOpen(true)} hitSlop={4} style={[styles.button, style]}>
      <CompanyInvitesGlyph count={receivedCount} />
    </Pressable>
  );
}

/** Ícone e número vermelho: o mesmo no topo e na animação da novidade. */
export function CompanyInvitesGlyph({ count }: { count: number }) {
  const { theme } = useUnistyles();
  return (
    <>
      <Icon name="Users" size={20} color={theme.tokens.text.secondary} />
      {count > 0 ? (
        <View style={styles.badge} testID="company-invites-count">
          <Text style={styles.badgeText} maxFontSizeMultiplier={1.3}>{count}</Text>
        </View>
      ) : null}
    </>
  );
}

const styles = StyleSheet.create((theme) => ({
  button: { minWidth: 44, minHeight: 44, alignItems: 'center', justifyContent: 'center' },
  badge: {
    position: 'absolute', top: 4, right: 2, minWidth: 18, height: 18, borderRadius: theme.base.radius.full,
    paddingHorizontal: theme.base.space[1], alignItems: 'center', justifyContent: 'center', backgroundColor: theme.tokens.status.error,
  },
  badgeText: { fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.bold, color: theme.tokens.text.inverse, fontVariant: ['tabular-nums'] },
}));
