import { Pressable, Text, type StyleProp, type ViewStyle } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { create } from 'zustand';
import type { OrgSessionInvite, Server } from '@hangar/core';
import { Icon } from '../../ui/Icon';
import { superficie } from '../../theme/superficie';
import * as m from '../../paraglide/messages';

interface InboxStore {
  serverKey: string;
  sourceServer: Server | null;
  received: OrgSessionInvite[];
  sent: OrgSessionInvite[];
  pendingComplete: string[];
  open: boolean;
  setOpen(open: boolean): void;
  setData(serverKey: string, sourceServer: Server, received: OrgSessionInvite[], sent: OrgSessionInvite[]): void;
  markPendingComplete(id: string): void;
  clearPendingComplete(id: string): void;
  clear(nextKey?: string): void;
}

export const useCompanyInvites = create<InboxStore>((set) => ({
  serverKey: '',
  sourceServer: null,
  received: [],
  sent: [],
  pendingComplete: [],
  open: false,
  setOpen: (open) => set({ open }),
  setData: (serverKey, sourceServer, received, sent) =>
    set((s) => ({
      serverKey,
      sourceServer,
      received,
      sent,
      pendingComplete:
        s.serverKey === serverKey
          ? s.pendingComplete.filter((id) => received.some((inv) => inv.id === id))
          : [],
    })),
  markPendingComplete: (id) =>
    set((s) => ({
      pendingComplete: s.pendingComplete.includes(id) ? s.pendingComplete : [...s.pendingComplete, id],
    })),
  clearPendingComplete: (id) =>
    set((s) => ({
      pendingComplete: s.pendingComplete.filter((item) => item !== id),
    })),
  clear: (nextKey = '') =>
    set({ serverKey: nextKey, sourceServer: null, received: [], sent: [], pendingComplete: [] }),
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
}));
