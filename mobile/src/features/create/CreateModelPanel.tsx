import { useMemo, useState, type ReactNode } from 'react';
import { Pressable, ScrollView, Text, View, useWindowDimensions } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import { agentPickerRows, CREATE_SESSION_PROVIDERS, PICKER_FAVORITES, type AgentAccount, type PickerRow, type Provider } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { FastControl, type EffortView, type FastView } from '../../chat/SessionSettings';
import { EffortSection } from '../../chat/SessionSettingsParts';
import { AnchoredPanel } from '../../ui/AnchoredPanel';
import { Icon } from '../../ui/Icon';
import { Sheet } from '../../ui/Sheet';
import { ModelPicker, pickerHeight } from '../pills/ModelPicker';
import { ProviderReasons, unavailable, type Probe } from './ProviderChoice';

/** O seletor de modelos da conversa nova: o mesmo da conversa aberta, com o padrão e as outras opções no pé. */
export function CreateModelPanel({ open, onClose, anchor, provider, onProvider, probe, disabled, rows, accounts, onPick, loading, error, modelLabel, effort, fast,
  engine, defaults, extras, extrasOpen, onExtras }: {
  open: boolean; onClose: () => void;
  /** No aceite de par a tela já é uma folha, e folha não abre sobre folha: ali o seletor se prende à pílula. */
  anchor?: View | null;
  provider: Provider; onProvider: (p: Provider) => void; probe: Probe | null; disabled: boolean;
  /** Os modelos do agente escolhido; os dos outros vêm de `accounts` e só entram nos favoritos e na busca. */
  rows: PickerRow[]; accounts: readonly AgentAccount[]; onPick: (row: PickerRow) => void;
  loading: boolean; error: string; modelLabel: string; effort: EffortView; fast: FastView;
  engine: ReactNode; defaults: ReactNode; extras: ReactNode; extrasOpen: boolean; onExtras: (open: boolean) => void;
}) {
  const { height } = useWindowDimensions();
  const [favorites, setFavorites] = useState(false);
  // A folha nasce na primeira abertura e fica montada: fechar é da animação dela.
  const [shown, setShown] = useState(open);
  if (open && !shown) setShown(true);
  const others = useMemo(() => CREATE_SESSION_PROVIDERS.filter((p) => p !== provider && !unavailable(probe, p)), [provider, probe]);
  const all = useMemo(() => [...rows, ...agentPickerRows(accounts, others)], [rows, accounts, others]);
  if (!shown) return null;

  const dismissed = () => { onExtras(false); setFavorites(false); onClose(); };
  // Na folha, voltar à primeira página só depois que ela some: antes disso o conteúdo piscaria na descida.
  const close = anchor === undefined ? onClose : dismissed;
  const footer = <>
    <EffortSection effort={effort} model={modelLabel} />
    <FastControl fast={fast} />
    {defaults}
    <Pressable accessibilityRole="button" accessibilityLabel={m.criar_mais_opcoes()} onPress={() => onExtras(true)} style={({ pressed }) => [styles.more, pressed && styles.pressed]}>
      <Text style={styles.moreText}>{m.criar_mais_opcoes()}</Text>
      <Icon name="ChevronRight" size={16} />
    </Pressable>
  </>;
  const content = <View testID="model-picker" style={[styles.frame, { height: pickerHeight(height) }]}>
    <View style={styles.header}>
      {extrasOpen ? <Pressable accessibilityRole="button" accessibilityLabel={m.comum_voltar()} onPress={() => onExtras(false)} style={({ pressed }) => [styles.action, pressed && styles.pressed]}>
        <Icon name="ChevronLeft" size={20} />
      </Pressable> : null}
      <Text style={styles.title} accessibilityRole="header" numberOfLines={1}>{extrasOpen ? m.criar_mais_opcoes() : m.composer_modelo()}</Text>
      <Pressable accessibilityRole="button" accessibilityLabel={m.native_close()} onPress={close} style={({ pressed }) => [styles.action, pressed && styles.pressed]}>
        <Icon name="X" size={20} />
      </Pressable>
    </View>
    {extrasOpen ? <ScrollView contentContainerStyle={styles.extras} nestedScrollEnabled keyboardShouldPersistTaps="handled">{extras}</ScrollView>
      : <ModelPicker tabs={[{ id: PICKER_FAVORITES }, ...CREATE_SESSION_PROVIDERS.map((id) => ({ id, disabled: unavailable(probe, id) }))]}
          tab={favorites ? PICKER_FAVORITES : provider} avoidKeyboard={anchor === undefined}
          onTab={(id) => { setFavorites(id === PICKER_FAVORITES); if (id !== PICKER_FAVORITES) onProvider(id as Provider); }}
          rows={all} onPick={onPick} disabled={disabled} loading={!favorites && loading} notice={error}
          header={<>{engine}<ProviderReasons probe={probe} /></>} footer={footer} />}
  </View>;
  return anchor === undefined ? <Sheet open={open} sizes={['auto']} onDismiss={dismissed} onPresentError={dismissed}>{content}</Sheet>
    : <AnchoredPanel open={open} anchor={anchor} onClose={dismissed} label={m.composer_session_settings()} closeLabel={m.native_close()} padding={0} maxHeightRatio={1}>{content}</AnchoredPanel>;
}

const styles = StyleSheet.create((theme) => ({
  frame: { flexShrink: 1, minHeight: 0 },
  header: { minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1], paddingLeft: theme.base.space[4], paddingRight: theme.base.space[2], paddingBottom: theme.base.space[1] },
  title: { flex: 1, minWidth: 0, fontSize: theme.base.text.lg, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  action: { width: 44, height: 44, alignItems: 'center', justifyContent: 'center' },
  more: { minHeight: 44, flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between' },
  moreText: { fontSize: theme.base.text.sm, color: theme.tokens.text.primary },
  pressed: { opacity: 0.6 },
  extras: { gap: theme.base.space[3], paddingHorizontal: theme.base.space[4], paddingBottom: theme.base.space[6] },
}));
