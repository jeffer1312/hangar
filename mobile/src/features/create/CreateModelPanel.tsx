import { useMemo, useState, type ReactNode } from 'react';
import { Pressable, Text, View, useWindowDimensions } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import { agentPickerRows, CREATE_SESSION_PROVIDERS, PICKER_FAVORITES, type AgentAccount, type PickerRow, type Provider } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { FastControl, type FastView } from '../../chat/SessionSettings';
import { SessionSettingsContent, SessionSettingsFrame } from '../../chat/SessionSettingsFrame';
import { EffortSection, Empty, type EffortView } from '../../chat/SessionSettingsParts';
import { AnchoredPanel } from '../../ui/AnchoredPanel';
import { Icon } from '../../ui/Icon';
import { SettingsList, type SettingsItem } from '../../ui/SettingsList';
import { Sheet } from '../../ui/Sheet';
import { tallSheetHeight } from '../../ui/sheetHeight';
import { ModelPicker, PICKER_PROVIDERS } from '../pills/ModelPicker';
import { unavailable, unavailableReason, type Probe } from './ProviderChoice';

/** O seletor de modelos da conversa nova: o mesmo da conversa aberta, com o padrão e as outras opções no pé. */
export function CreateModelPanel({ open, onClose, anchor, provider, onProvider, probe, disabled, rows, accounts, othersLoading, othersError, onRetryOthers, onPick, onRefresh, loading, error, modelLabel, effort, fast,
  engines, onEngine, defaults, problems, extras, extrasOpen, onExtras }: {
  open: boolean; onClose: () => void;
  /** No aceite de par a tela já é uma folha, e folha não abre sobre folha: ali o seletor se prende à pílula. */
  anchor?: View | null;
  provider: Provider; onProvider: (p: Provider) => void; probe: Probe | null; disabled: boolean;
  /** Os modelos do agente escolhido; os dos outros vêm de `accounts` e só entram nos favoritos e na busca. */
  rows: PickerRow[]; accounts: readonly AgentAccount[]; othersLoading: boolean; othersError: string | null; onRetryOthers: () => void; onPick: (row: PickerRow) => void; onRefresh?: () => void;
  loading: boolean; error: string; modelLabel: string; effort: EffortView; fast: FastView;
  /** Os provedores do Claude, na aba deles; vazio quando não há o que escolher. */
  engines: SettingsItem[]; onEngine: (id: string) => void;
  /** `defaults` divide a linha com "Mais opções"; `problems` é o que falhou ao gravar. */
  defaults: ReactNode; problems: ReactNode; extras: ReactNode; extrasOpen: boolean; onExtras: (open: boolean) => void;
}) {
  const { height } = useWindowDimensions();
  // Aba aberta sem trocar o agente da conversa: favoritos, provedores ou agente que falta na máquina.
  const [aside, setAside] = useState<string | null>(null);
  const reason = aside ? unavailableReason(probe, aside as Provider) : null;
  const favorites = aside === PICKER_FAVORITES;
  const providers = aside === PICKER_PROVIDERS && !!engines.length;
  // A folha nasce na primeira abertura e fica montada: fechar é da animação dela.
  const [shown, setShown] = useState(open);
  if (open && !shown) setShown(true);
  const others = useMemo(() => CREATE_SESSION_PROVIDERS.filter((p) => p !== provider && !unavailable(probe, p)), [provider, probe]);
  const all = useMemo(() => [...rows, ...agentPickerRows(accounts, others)], [rows, accounts, others]);
  if (!shown) return null;

  const dismissed = () => { onExtras(false); setAside(null); onClose(); };
  // Na folha, voltar à primeira página só depois que ela some: antes disso o conteúdo piscaria na descida.
  const close = anchor === undefined ? onClose : dismissed;
  const footer = <>
    <EffortSection effort={effort} model={modelLabel} />
    <FastControl fast={fast} />
    {problems}
    <View style={styles.last}>
      <View style={styles.defaults}>{defaults}</View>
      <Pressable accessibilityRole="button" accessibilityLabel={m.criar_mais_opcoes()} onPress={() => onExtras(true)} style={({ pressed }) => [styles.more, pressed && styles.pressed]}>
        <Text style={styles.moreText}>{m.criar_mais_opcoes()}</Text>
        <Icon name="ChevronRight" size={16} />
      </Pressable>
    </View>
  </>;
  const content = <View testID="model-picker" style={anchor !== undefined && styles.shrink}><SessionSettingsFrame height={tallSheetHeight(height)} title={extrasOpen ? m.criar_mais_opcoes() : m.composer_modelo()}
    onBack={extrasOpen ? () => onExtras(false) : undefined} onClose={close}>
    {extrasOpen ? <SessionSettingsContent>{extras}</SessionSettingsContent>
      : <ModelPicker tabs={[{ id: PICKER_FAVORITES }, ...CREATE_SESSION_PROVIDERS.map((id) => ({ id, dimmed: unavailable(probe, id) })), ...(engines.length ? [{ id: PICKER_PROVIDERS }] : [])]}
          tab={aside && (favorites || providers || reason) ? aside : provider} avoidKeyboard={anchor === undefined}
          onTab={(id) => {
            const stay = id === PICKER_FAVORITES || id === PICKER_PROVIDERS || unavailable(probe, id);
            setAside(stay ? id : null);
            if (!stay) onProvider(id as Provider);
          }}
          rows={all} onPick={onPick} disabled={disabled} loading={loading || (favorites && othersLoading)} notice={error} othersError={othersError} onRetryOthers={onRetryOthers}
          onRefresh={aside ? undefined : onRefresh}
          pane={providers ? <SettingsList comfortable searchable={false} items={engines} onPick={(id) => { onEngine(id); setAside(null); }} />
            : reason ? <Empty text={reason} /> : null}
          footer={providers ? null : footer} />}
  </SessionSettingsFrame></View>;
  return anchor === undefined ? <Sheet open={open} sizes={['auto']} onDismiss={dismissed} onPresentError={dismissed}>{content}</Sheet>
    : <AnchoredPanel open={open} anchor={anchor} onClose={dismissed} label={m.composer_session_settings()} closeLabel={m.native_close()} padding={0} maxHeightRatio={1}>{content}</AnchoredPanel>;
}

const styles = StyleSheet.create((theme) => ({
  // Preso à pílula, o painel é mais baixo que a folha: a lista encolhe e o pé fica à vista.
  shrink: { flexShrink: 1, minHeight: 0 },
  last: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], marginBottom: -8 },
  defaults: { flex: 1, minWidth: 0 },
  more: { minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  moreText: { fontSize: theme.base.text.sm, color: theme.tokens.text.primary },
  pressed: { opacity: 0.6 },
}));
