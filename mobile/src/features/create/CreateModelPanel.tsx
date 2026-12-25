import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { Pressable, Text, View, useWindowDimensions } from 'react-native';
import Animated, { FadeInRight, useReducedMotion } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { agentPickerRows, CREATE_SESSION_PROVIDERS, PICKER_FAVORITES, type AgentAccount, type PickerRow, type Provider } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { FastControl, type FastView } from '../../chat/SessionSettings';
import { SessionSettingsContent, SessionSettingsFrame } from '../../chat/SessionSettingsFrame';
import type { ModeTile } from '../../chat/ModeTiles';
import { EffortSection, Empty, type EffortView } from '../../chat/SessionSettingsParts';
import { AnchoredPanel } from '../../ui/AnchoredPanel';
import { haptic } from '../../ui/haptics';
import { Icon, type IconName } from '../../ui/Icon';
import { SettingsList, type SettingsItem } from '../../ui/SettingsList';
import { EASE_OUT } from '../../ui/motion';
import { Sheet } from '../../ui/Sheet';
import { tallSheetHeight } from '../../ui/sheetHeight';
import { ModelPicker, PICKER_PROVIDERS } from '../pills/ModelPicker';
import { unavailable, unavailableReason, type Probe } from './ProviderChoice';

export interface PermissionChoice { value: string; /** O que o bloco do pé mostra. */ current: string; modes: ModeTile[]; onPick: (id: string) => void }

// Tempo de ver a marca chegar no modo escolhido antes de a página voltar.
const BACK_MS = 260;

/** O seletor de modelos da conversa nova: o mesmo da conversa aberta, com o padrão e as outras opções no pé. */
export function CreateModelPanel({ open, onClose, anchor, provider, onProvider, probe, disabled, rows, accounts, othersLoading, othersError, onRetryOthers, onPick, onRefresh, loading, error, effort, fast,
  engines, onEngine, permission, defaults, extras, extrasNote, extrasOpen, onExtras }: {
  open: boolean; onClose: () => void;
  /** No aceite de par a tela já é uma folha, e folha não abre sobre folha: ali o seletor se prende à pílula. */
  anchor?: View | null;
  provider: Provider; onProvider: (p: Provider) => void; probe: Probe | null; disabled: boolean;
  /** Os modelos do agente escolhido; os dos outros vêm de `accounts` e só entram nos favoritos e na busca. */
  rows: PickerRow[]; accounts: readonly AgentAccount[]; othersLoading: boolean; othersError: string | null; onRetryOthers: () => void; onPick: (row: PickerRow) => void; onRefresh?: () => void;
  loading: boolean; error: string; effort: EffortView; fast: FastView;
  /** Os provedores do Claude, na aba deles; vazio quando não há o que escolher. */
  engines: SettingsItem[]; onEngine: (id: string) => void;
  /** `null`: agente que não abre com um modo escolhido. */
  permission: PermissionChoice | null;
  /** `extrasNote`: o que "Mais opções" guarda de mais procurado. */
  defaults: ReactNode; extras: ReactNode; extrasNote?: string; extrasOpen: boolean; onExtras: (open: boolean) => void;
}) {
  const { height } = useWindowDimensions();
  // Aba aberta sem trocar o agente da conversa: favoritos, provedores ou agente que falta na máquina.
  const [aside, setAside] = useState<string | null>(null);
  const reason = aside ? unavailableReason(probe, aside as Provider) : null;
  const favorites = aside === PICKER_FAVORITES;
  const providers = aside === PICKER_PROVIDERS && !!engines.length;
  const [choosingMode, setChoosingMode] = useState(false);
  const back = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const leaveModes = () => { clearTimeout(back.current); setChoosingMode(false); };
  useEffect(() => () => clearTimeout(back.current), []);
  // A folha nasce na primeira abertura e fica montada: fechar é da animação dela.
  const [shown, setShown] = useState(open);
  if (open && !shown) setShown(true);
  const others = useMemo(() => CREATE_SESSION_PROVIDERS.filter((p) => p !== provider && !unavailable(probe, p)), [provider, probe]);
  const all = useMemo(() => [...rows, ...agentPickerRows(accounts, others)], [rows, accounts, others]);
  if (!shown) return null;

  const mode = permission?.modes.find((it) => it.id === permission.value);

  const dismissed = () => { leaveModes(); onExtras(false); setAside(null); onClose(); };
  // Na folha, voltar à primeira página só depois que ela some: antes disso o conteúdo piscaria na descida.
  const close = anchor === undefined ? onClose : dismissed;
  const footer = <>
    {/* Na aba de um agente que falta, a barra seria a do agente escolhido antes. */}
    {reason ? null : <EffortSection effort={effort} />}
    <View style={styles.tiles}>
      {permission ? <FootTile icon={mode?.icon ?? 'CircleUser'} small={m.criar_permissao()} label={permission.current} spoken={m.criar_permissao()} onPress={() => setChoosingMode(true)} /> : null}
      <FootTile icon="SlidersHorizontal" small={extrasNote ?? (fast.hidden ? undefined : m.native_ctl_speed())} label={m.criar_mais_opcoes()} spoken={m.criar_mais_opcoes()} onPress={() => onExtras(true)} />
    </View>
    {defaults}
  </>;
  const page = choosingMode && permission ? { title: m.criar_permissao(), onBack: leaveModes, body: <ModeList choice={permission} onPick={(id) => {
    haptic.selection();
    permission.onPick(id);
    clearTimeout(back.current);
    back.current = setTimeout(leaveModes, BACK_MS);
  }} /> } : extrasOpen ? { title: m.criar_mais_opcoes(), onBack: () => onExtras(false), body: <><FastControl fast={fast} />{extras}</> } : null;
  const content = <View testID="model-picker" style={anchor !== undefined && styles.shrink}><SessionSettingsFrame height={tallSheetHeight(height)} title={page?.title ?? m.composer_modelo()}
    onBack={page?.onBack} onClose={close}>
    {page ? <SessionSettingsContent cards><SlideIn key={page.title}>{page.body}</SlideIn></SessionSettingsContent>
      : <ModelPicker tabs={[{ id: PICKER_FAVORITES }, ...CREATE_SESSION_PROVIDERS.map((id) => ({ id, blocked: unavailableReason(probe, id) })), ...(engines.length ? [{ id: PICKER_PROVIDERS }] : [])]}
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

function SlideIn({ children }: { children: ReactNode }) {
  const reduced = useReducedMotion();
  return <Animated.View entering={reduced ? undefined : FadeInRight.duration(260).easing(EASE_OUT).withInitialValues({ transform: [{ translateX: 28 }] })}><View style={styles.page}>{children}</View></Animated.View>;
}

function FootTile({ icon, small, label, spoken, onPress }: { icon: IconName; small?: string; label: string; spoken: string; onPress: () => void }) {
  return <Pressable accessibilityRole="button" accessibilityLabel={spoken} accessibilityValue={label === spoken ? undefined : { text: label }} onPress={onPress}
    style={({ pressed }) => [styles.tile, pressed && styles.tilePressed]}>
    <Icon name={icon} size={19} />
    <View style={styles.tileText}>
      {small ? <Text style={styles.tileSmall} numberOfLines={1}>{small}</Text> : null}
      <Text style={styles.tileLabel} numberOfLines={1}>{label}</Text>
    </View>
  </Pressable>;
}

function ModeList({ choice, onPick }: { choice: PermissionChoice; onPick: (id: string) => void }) {
  const { theme } = useUnistyles();
  return <View style={styles.modes} accessibilityRole="radiogroup" accessibilityLabel={m.criar_permissao()}>
    {choice.modes.map((it, i) => {
      const on = it.id === choice.value;
      return <Pressable key={it.id} accessibilityRole="radio" accessibilityLabel={it.label} accessibilityHint={it.hint} accessibilityState={{ selected: on, checked: on }}
        onPress={() => onPick(it.id)} style={({ pressed }) => [styles.mode, on && styles.modeOn, pressed && styles.pressed]}>
        {i && !on && choice.modes[i - 1].id !== choice.value ? <View style={styles.hairline} /> : null}
        <Icon name={it.icon ?? 'Circle'} size={20} color={it.risky ? theme.tokens.status.warning : undefined} />
        <View style={styles.tileText}>
          <Text style={[styles.modeName, on && styles.modeNameOn]}>{it.label}</Text>
          {it.hint ? <Text style={styles.modeHint}>{it.hint}</Text> : null}
        </View>
        <View style={styles.check}>{on ? <Icon name="Check" size={19} color={theme.tokens.accent.base} /> : null}</View>
      </Pressable>;
    })}
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  // Preso à pílula, o painel é mais baixo que a folha: a lista encolhe e o pé fica à vista.
  shrink: { flexShrink: 1, minHeight: 0 },
  page: { gap: theme.base.space[3] },
  tiles: { flexDirection: 'row', gap: theme.base.space[2] },
  tile: { flex: 1, minWidth: 0, minHeight: 54, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[2],
    borderRadius: theme.base.radius.lg, borderCurve: 'continuous', backgroundColor: theme.tokens.fillSubtle },
  tilePressed: { transform: [{ scale: 0.97 }] },
  tileText: { flex: 1, minWidth: 0 },
  tileSmall: { fontSize: theme.base.text.xxs, color: theme.tokens.text.secondary },
  tileLabel: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  modes: { overflow: 'hidden', borderRadius: theme.base.radius.xl, borderCurve: 'continuous', backgroundColor: theme.tokens.fillSubtle },
  mode: { minHeight: 54, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], paddingHorizontal: theme.base.space[4], paddingVertical: theme.base.space[2] },
  modeOn: { backgroundColor: theme.tokens.accent.dim },
  modeName: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium, color: theme.tokens.text.primary },
  modeNameOn: { fontWeight: theme.base.weight.semibold },
  modeHint: { marginTop: theme.base.space[0.5], fontSize: theme.base.text.xxs, lineHeight: 17, color: theme.tokens.text.secondary },
  hairline: { position: 'absolute', top: 0, left: theme.base.space[4], right: 0, height: 1, backgroundColor: theme.tokens.border.subtle },
  check: { width: 19 },
  pressed: { opacity: 0.6 },
}));
