import type { ReactNode } from 'react';
import { Text } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import type { AntigravityAccount } from '@hangar/core';
import { antigravityAccountLabel, antigravityLoginText } from '../accounts/antigravity';
import type { PillAction } from './QuietPill';
import * as m from '@hangar/core/src/paraglide/messages';

/** As linhas do menu "Conta do Google": as mesmas na criação de sessão e na animação da novidade. */
export function antigravityAccountActions(accounts: readonly AntigravityAccount[], selected: string,
  leading?: (account: AntigravityAccount) => ReactNode): PillAction[] {
  return accounts.map((account) => ({
    id: account.id, title: antigravityAccountLabel(account), state: account.id === selected ? 'on' : 'off',
    leading: leading?.(account), subtitle: antigravityLoginText(account.logado),
  }));
}

/** A linha sob a escolha quando a conta adicional prende a sessão sem terminal. */
export function AgyExtraHint() {
  return <Text style={styles.hint}>{m.mobile_antigravity_extra_headless_only()}</Text>;
}

const styles = StyleSheet.create((theme) => ({
  hint: { fontSize: theme.base.text.sm, color: theme.tokens.text.secondary },
}));
