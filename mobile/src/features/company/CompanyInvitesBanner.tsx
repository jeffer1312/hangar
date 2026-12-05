import { Pressable, Text, type StyleProp, type ViewStyle } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { create } from 'zustand';
import type { OrgSessionInvite } from '@hangar/core';
import { Icon } from '../../ui/Icon';
import * as m from '../../paraglide/messages';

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

/** Faixa compacta exibida na lista de sessões do celular quando há convites da empresa pendentes. */
export function CompanyInvitesBanner() {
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
