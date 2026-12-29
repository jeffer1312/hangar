import { Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import type { AccountIcon, RowLook } from '@hangar/core';
import { Icon, type IconName } from '../../ui/Icon';
import { ProviderGlyph } from '../../ui/ProviderGlyph';
import { ACCOUNT_ICON_NAME } from '../tags/tagVisuals';
import { SPACE } from '../../theme/scale';
import * as m from '@hangar/core/src/paraglide/messages';

export type PlateMachine = { label: string; color: string; icon: IconName };
export type PlateAccount = { label: string; name: string; color: string; icon: AccountIcon | null };

// Ícone da etiqueta da conta na cor dela; sem ícone, um ponto. Placa e seletores de conta desenham este.
export function AccountGlyph({ icon, color, provider, size = SPACE[3] }: { icon: AccountIcon | null; color: string; provider: string; size?: number }) {
  return icon === 'provider' ? <ProviderGlyph provider={provider} size={size} inline color={color} />
    : icon ? <Icon name={ACCOUNT_ICON_NAME[icon]} size={size} color={color} />
    : <View style={[styles.accountDot, { backgroundColor: color }]} />;
}

// Placa da linha da sessão: [máquina] [conta]. A linha da lista e a animação da novidade desenham esta.
// Os jeitos vêm do editor das linhas; sem eles, o desenho de sempre.
export function SessionPlate({ machine, account, provider, machineLook = 'icon_and_name', accountLook = 'dot_and_name', accountFirst = false, flexible = false }: {
  flexible?: boolean;
  machine: PlateMachine | null; account: PlateAccount | null; provider: string; machineLook?: RowLook; accountLook?: RowLook;
  /** A pessoa pôs a conta antes da máquina na faixa. */
  accountFirst?: boolean;
}) {
  const { theme } = useUnistyles();
  const muted = theme.tokens.text.muted;
  const machineSeg = machine ? (
        <View key="machine" style={styles.plateSeg} accessibilityLabel={machineLook === 'icon_only' ? machine.label : undefined}>
          {/* Ícone apagado como o do ramo; a cor da etiqueta fica no nome. Só o ícone: ele leva a cor. */}
          {machineLook === 'name_only' ? null : <View style={styles.serverIcon} accessibilityElementsHidden importantForAccessibility="no">
            <Icon name={machine.icon} size={SPACE[3]} color={machineLook === 'icon_only' ? machine.color : muted} />
          </View>}
          {machineLook === 'icon_only' ? null
            : <Text style={[styles.meta, styles.metaRest, { color: machine.color }]} numberOfLines={1}>{machine.label}</Text>}
        </View>
      ) : null;
  const accountSeg = account ? (
        <View key="account" style={[styles.plateSeg, flexible ? styles.flexibleAccount : styles.account]} accessibilityLabel={m.sessao_conta({ n: account.name })}>
          <AccountGlyph icon={account.icon} color={account.color} provider={provider} />
          {accountLook === 'dot_only' ? null
            : <Text style={[styles.accountText, { color: theme.tokens.text.secondary }]} numberOfLines={1}>{account.label}</Text>}
        </View>
      ) : null;
  return <View style={[styles.plate, flexible && styles.flexiblePlate]}>{accountFirst ? [accountSeg, machineSeg] : [machineSeg, accountSeg]}</View>;
}

const styles = StyleSheet.create((theme) => ({
  // A placa ocupa no máximo 60% da linha; dentro dela a conta guarda o nome curto e a máquina encolhe.
  plate: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], minWidth: 0, maxWidth: '60%', flexShrink: 0, paddingLeft: theme.base.space[2] },
  flexiblePlate: { maxWidth: '100%', flexShrink: 1 },
  flexibleAccount: { flexShrink: 1 },
  plateSeg: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1], minWidth: 0, flexShrink: 1 },
  account: { maxWidth: 96, flexShrink: 0 },
  accountDot: { width: 5, height: 5, borderRadius: theme.base.radius.full, flexShrink: 0 },
  accountText: { fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.medium, minWidth: 0, flexShrink: 1 },
  serverIcon: { flexShrink: 0 },
  meta: { fontSize: theme.base.text.xs, lineHeight: 18 },
  metaRest: { flexShrink: 1 },
}));
