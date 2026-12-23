import { useRef, useState, type ReactElement } from 'react';
import { ActionSheetIOS, Platform, Text, View } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import * as Haptics from 'expo-haptics';
import { MenuView, type NativeActionEvent } from '@react-native-menu/menu';
import { accountOrderMoves, orderedAccounts, saveAccountOrderForServer, type AccountOrderMove, type AccountOrderProvider, type Credencial, type Server } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';

const MOVES: AccountOrderMove[] = ['first', 'up', 'down', 'remove'];

export const accountOrderProvider = (credential: Credencial | null | undefined): AccountOrderProvider | null =>
  credential && ['claude', 'codex', 'antigravity'].includes(credential.tipo) ? credential.tipo as AccountOrderProvider : null;

/** O lugar da conta na ordem do dono (1 = primeira); 0 sem lugar. */
export const accountPlace = (credentials: Credencial[], credential: Credencial | null | undefined): number => {
  const provider = accountOrderProvider(credential);
  return provider ? orderedAccounts(credentials, provider).indexOf(credential!.id) + 1 : 0;
};

/** Grava a ordem de um agente, uma gravação por vez: a segunda partiria da ordem que a primeira está mudando. */
export function useSaveAccountOrder(server: Server | null | undefined, onSaved: (provider: AccountOrderProvider, order: string[]) => void,
  onError: (message: string) => void) {
  const saving = useRef(false);
  return (provider: AccountOrderProvider, order: string[]) => {
    if (!server || saving.current) return;
    saving.current = true;
    onError('');
    saveAccountOrderForServer(server, provider, order)
      .then((saved) => onSaved(provider, saved))
      .catch((cause: unknown) => onError(m.native_usage_card_order_failed({ reason: cause instanceof Error ? cause.message : String(cause) })))
      .finally(() => { saving.current = false; });
  };
}

/** Tocar e segurar a conta abre as opções da ordem dela. `children` recebe o toque longo do seu `Pressable`. */
export function AccountOrderMenu({ order, id, title, onSave, children }: {
  order: string[]; id: string; title: string; onSave: (order: string[]) => void; children: (onLongPress: () => void) => ReactElement;
}) {
  const label: Record<AccountOrderMove, string> = {
    first: m.native_usage_card_order_first(), up: m.mobile_session_move_up(), down: m.mobile_session_move_down(), remove: m.native_usage_card_order_remove(),
  };
  const moves = accountOrderMoves(order, id);
  // Menu aberto no Android não troca de ações: a lista relida não pode mudar o que o toque faz.
  const [open, setOpen] = useState(false);
  const frozen = useRef(moves);
  if (!open) frozen.current = moves;
  const run = (move: AccountOrderMove | undefined, from: typeof moves) => { const next = move && from[move]; if (next) onSave(next); };
  if (Platform.OS === 'ios') {
    return children(() => {
      void Haptics.impactAsync(Haptics.ImpactFeedbackStyle.Medium).catch(() => {});
      ActionSheetIOS.showActionSheetWithOptions({
        title, options: [...MOVES.map((move) => label[move]), m.comum_cancelar()], cancelButtonIndex: MOVES.length,
        disabledButtonIndices: MOVES.flatMap((move, i) => moves[move] ? [] : [i]),
      }, (i) => run(MOVES[i], moves));
    });
  }
  return (
    <MenuView shouldOpenOnLongPress
      actions={MOVES.map((move) => ({ id: move, title: label[move], attributes: { disabled: !frozen.current[move] } }))}
      onOpenMenu={() => setOpen(true)} onCloseMenu={() => setOpen(false)}
      onPressAction={({ nativeEvent }: NativeActionEvent) => { setOpen(false); run(MOVES.find((move) => move === nativeEvent.event), frozen.current); }}>
      {children(() => {})}
    </MenuView>
  );
}

/** O número da conta na ordem, no canto do ícone dela. */
export function AccountOrderBadge({ place }: { place: number }) {
  if (!place) return null;
  return (
    <View style={styles.badge} accessible accessibilityLabel={m.mobile_account_order_place({ n: place })}>
      <Text style={styles.number} maxFontSizeMultiplier={1}>{place}</Text>
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  badge: { position: 'absolute', right: -5, bottom: -5, minWidth: 18, height: 18, paddingHorizontal: theme.base.space[1], borderRadius: theme.base.radius.full,
    alignItems: 'center', justifyContent: 'center', backgroundColor: theme.tokens.accent.base },
  number: { fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.bold, color: theme.ink.onAccent },
}));
