import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { ActivityIndicator, Keyboard, Pressable, ScrollView, Text, TextInput, View } from 'react-native';
import { LegendList } from '@legendapp/list/react-native';
import { KeyboardAvoidingView } from 'react-native-keyboard-controller';
import Animated, { useAnimatedStyle, useReducedMotion, useSharedValue, withSequence, withSpring, withTiming } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { hasOffers, modelFavoriteKey, PICKER_FAVORITES, pickerEntries, providerName, type PickerEntry, type PickerRow, type Provider } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { Empty, Failure, Notice, Skeleton } from '../../chat/SessionSettingsParts';
import { useModelFavorites } from '../../stores/modelFavorites';
import { haptic } from '../../ui/haptics';
import { Icon } from '../../ui/Icon';
import { EASE_OUT } from '../../ui/motion';
import { ProviderGlyph } from '../../ui/ProviderGlyph';
import { OfferRoutes, OpenCodeOffers } from './OpenCodeOffers';
import type { PillMenuItem } from './PillMenu';
import { modelItemKey } from './pills';

/** Aba que não é de agente: os provedores do Claude, com conteúdo próprio (`pane`). */
export const PICKER_PROVIDERS = 'providers';

/** `blocked`: por que o agente não pode ser usado; a aba abre mesmo assim, e quem monta o seletor diz o motivo no `pane`. */
export interface PickerTab { id: string; blocked?: string | null }

/** A linha do seletor de um modelo do agente. O id cru não aparece: o provedor vai embaixo do nome. */
export function pickerRow(agent: string, item: PillMenuItem): PickerRow {
  const id = modelItemKey(item);
  const group = item.provider ?? (agent === 'pi' || agent === 'omp' || agent === 'kimi' ? id.slice(0, Math.max(0, id.indexOf('/'))) || undefined : undefined);
  return { agent, id, label: item.label, hint: item.hint === id ? undefined : item.hint, group, free: item.free, offer: item.offer, selected: !!item.selected, disabled: !!item.unavailable };
}

const tabName = (id: string) => id === PICKER_FAVORITES ? m.native_picker_favorites()
  : id === PICKER_PROVIDERS ? m.native_claude_provider_picker() : providerName(id as Provider);

/** O seletor de modelos: agentes ao lado, busca, lista por provedor e o rodapé de quem o abre. A altura é de quem o contém.
 *  `rows` traz os modelos de todos os agentes e precisa ser estável entre os desenhos; a aba filtra. */
export function ModelPicker({ tabs, tab, onTab, rows, onPick, selectedKey, busyKey, disabled = false, loading, error, onRetry, othersError, onRetryOthers, notice, emptyText, header, pane, onRefresh, footer, avoidKeyboard = true }: {
  tabs: PickerTab[]; tab: string; onTab: (id: string) => void;
  rows: PickerRow[]; onPick: (row: PickerRow) => void;
  /** `modelFavoriteKey` da linha marcada no lugar da que está em uso, e da que está sendo aplicada. */
  selectedKey?: string | null; busyKey?: string | null; disabled?: boolean;
  loading?: boolean; error?: string | null; onRetry?: () => void;
  /** A leitura dos outros agentes falhou: aparece nos favoritos e na busca, que juntam todos. */
  othersError?: string | null; onRetryOthers?: () => void; notice?: string | null; emptyText?: string;
  header?: ReactNode; pane?: ReactNode; onRefresh?: () => void; footer?: ReactNode; avoidKeyboard?: boolean;
}) {
  const { theme } = useUnistyles();
  const input = useRef<TextInput>(null);
  const [query, setQuery] = useState('');
  // Com o teclado aberto o rodapé tomaria o lugar da lista.
  const [typing, setTyping] = useState(false);
  // O voltar do Android fecha o teclado sem tirar o foco do campo.
  useEffect(() => {
    const shown = Keyboard.addListener('keyboardDidShow', () => setTyping(!!input.current?.isFocused()));
    const hidden = Keyboard.addListener('keyboardDidHide', () => setTyping(false));
    return () => { shown.remove(); hidden.remove(); };
  }, []);
  // Pé que cabe inteiro não rola nem corta: a barra dele se arrasta sem disputar o gesto, e as faíscas dela sobem livres.
  const [footerScrolls, setFooterScrolls] = useState(false);
  const footerSize = useRef({ box: 0, content: 0 });
  const measureFooter = (part: Partial<typeof footerSize.current>) => {
    const { box, content } = Object.assign(footerSize.current, part);
    if (box && content) setFooterScrolls(content > box + 1);
  };
  const { ids: favorites, toggle } = useModelFavorites();
  const searching = !!query.trim();
  const onOpenCode = tab === 'opencode';
  const offered = useMemo(() => { const own = rows.filter((row) => row.agent === 'opencode' && !!row.id); return hasOffers(own) ? own : null; }, [rows]);
  const offers = onOpenCode || searching ? offered : null;
  const entries = useMemo(() => pickerEntries(offers ? rows.filter((row) => row.agent !== 'opencode' || !row.id) : rows, favorites, tab, query), [rows, offers, favorites, tab, query]);
  const locked = disabled || !!busyKey;
  // A lista só redesenha a linha que muda: o toque passa pela ref para nunca usar o `onPick` de um desenho antigo.
  const latestPick = useRef(onPick);
  latestPick.current = onPick;
  const pick = (row: PickerRow) => { input.current?.blur(); if (!row.selected) haptic.selection(); latestPick.current(row); };

  const inUse = (row: PickerRow) => (selectedKey ? selectedKey === modelFavoriteKey(row.agent, row.id) : !!row.selected);
  const chosen = onOpenCode && !searching ? offered?.find(inUse) : undefined;

  const renderEntry = ({ item: entry }: { item: PickerEntry }) => {
    const { key, row, favorite, first, last, place } = entry;
    const selected = selectedKey ? selectedKey === key : !!row.selected;
    const detail = place ?? [row.group, row.hint].filter(Boolean).join(' · ');
    return <View style={[styles.row, first && styles.first, last && styles.last, selected && styles.selected]}>
      {first || selected ? null : <View style={styles.hairline} />}
      <Pressable onPress={() => pick(row)} disabled={locked || row.disabled} accessibilityRole="radio"
        accessibilityLabel={[row.label, place ?? row.group, row.free ? m.model_picker_free() : null].filter(Boolean).join(', ')} accessibilityHint={row.hint}
        accessibilityState={{ selected, checked: selected, disabled: locked || !!row.disabled, busy: busyKey === key }}
        style={({ pressed }) => [styles.pick, pressed && styles.pressed, row.disabled && styles.off]}>
        {place ? <ProviderGlyph provider={row.agent} size={16} inline /> : null}
        <View style={styles.name}>
          <Text style={[styles.label, selected && styles.labelOn]} numberOfLines={2}>{row.label}</Text>
          {detail ? <Text style={styles.hint} numberOfLines={2}>{detail}</Text> : null}
        </View>
        {row.free ? <Text style={styles.free}>{m.model_picker_free()}</Text> : null}
        {busyKey === key ? <ActivityIndicator size="small" color={theme.tokens.accent.base} />
          : selected ? <Icon name="Check" size={18} color={theme.tokens.accent.base} /> : null}
      </Pressable>
      {row.id ? <FavoriteStar on={favorite} label={row.label} onPress={() => toggle(key)} /> : <View style={styles.noStar} />}
    </View>;
  };

  // Favoritos juntam vários agentes: o que já chegou aparece mesmo com outro lendo ou falho.
  const partial = tab === PICKER_FAVORITES && !!entries.length;
  const list = loading && !searching && !partial ? <Skeleton rows={5} />
    : error && !searching && !partial ? <Failure text={error} onRetry={() => onRetry?.()} />
      : offers ? <OpenCodeOffers rows={offers} query={query} filtered={onOpenCode} isOn={inUse} busyId={busyKey} locked={locked} onPick={pick}
          head={searching ? undefined : entries} tail={searching ? entries : undefined} renderExtra={(entry) => renderEntry({ item: entry })} />
      : entries.length ? <LegendList style={styles.list} contentContainerStyle={styles.listContent} data={entries} keyExtractor={(entry) => entry.key} renderItem={renderEntry}
        extraData={`${selectedKey ?? ''}|${busyKey ?? ''}|${locked}`}
        estimatedItemSize={54} recycleItems={false} nestedScrollEnabled keyboardShouldPersistTaps="handled" />
        : <Empty text={searching ? m.native_ctl_no_results() : tab === PICKER_FAVORITES && !favorites.size ? m.native_picker_no_favorites() : emptyText ?? m.comum_nenhum_modelo()} />;

  const body = <>
    <View style={styles.search}>
      <Icon name="Search" size={18} color={theme.tokens.text.muted} />
      <TextInput ref={input} editable={!disabled} value={query} onChangeText={setQuery} onFocus={() => setTyping(true)} onBlur={() => setTyping(false)}
        placeholder={m.model_picker_search()} accessibilityLabel={m.model_picker_search()} placeholderTextColor={theme.tokens.text.muted}
        autoCorrect={false} autoCapitalize="none" returnKeyType="search" clearButtonMode="while-editing" style={styles.searchInput} />
    </View>
    <View style={styles.main}>
      {searching ? null : <ScrollView style={styles.rail} contentContainerStyle={styles.railContent} nestedScrollEnabled showsVerticalScrollIndicator={false} keyboardShouldPersistTaps="handled">
        {tabs.map(({ id, blocked }) => {
          const on = id === tab;
          return <View key={id} style={styles.railItem}>
            {id === PICKER_PROVIDERS ? <View style={styles.railRule} /> : null}
            <Pressable disabled={disabled} onPress={() => { if (!on) haptic.selection(); onTab(id); }}
              accessibilityRole="button" accessibilityLabel={tabName(id)} accessibilityHint={blocked ?? undefined} accessibilityState={{ selected: on, disabled }}
              style={({ pressed }) => [styles.tab, on ? styles.tabOn : pressed && { backgroundColor: theme.tokens.fillSubtle }, blocked && styles.off]}>
              {id === PICKER_FAVORITES ? <Icon name="Star" size={20} filled color={theme.tokens.status.warning} />
                : id === PICKER_PROVIDERS ? <Icon name="Cpu" size={20} color={theme.tokens.text.secondary} /> : <ProviderGlyph provider={id} size={21} inline />}
            </Pressable>
            {id === PICKER_FAVORITES ? <View style={styles.railRule} /> : null}
          </View>;
        })}
      </ScrollView>}
      <View style={styles.pane}>
        <View style={styles.head}>
          <Text style={styles.title} accessibilityRole="header" numberOfLines={1}>{searching ? m.mobile_picker_results() : tabName(tab)}</Text>
          {onRefresh && !searching && !pane ? <RefreshButton disabled={loading || locked} onPress={onRefresh} /> : null}
        </View>
        <Notice text={notice} />
        {pane && !searching ? <ScrollView contentContainerStyle={styles.paneContent} nestedScrollEnabled keyboardShouldPersistTaps="handled">{pane}</ScrollView>
          : <>{searching ? null : header}
            {error && error !== othersError && (searching || partial) ? <Failure text={error} onRetry={() => onRetry?.()} /> : null}
            {othersError && (searching || tab === PICKER_FAVORITES) ? <Failure text={othersError} onRetry={() => onRetryOthers?.()} /> : null}{list}</>}
      </View>
    </View>
    {footer && !typing ? <ScrollView style={[styles.footer, !footerScrolls && styles.footerOpen]} contentContainerStyle={styles.footerContent} scrollEnabled={footerScrolls}
      onLayout={(e) => measureFooter({ box: e.nativeEvent.layout.height })} onContentSizeChange={(_w, content) => measureFooter({ content })}
      nestedScrollEnabled keyboardShouldPersistTaps="handled">
      {offered && chosen ? <OfferRoutes rows={offered} id={chosen.id} locked={locked} onPick={pick} /> : null}{footer}</ScrollView> : null}
  </>;
  return avoidKeyboard ? <KeyboardAvoidingView behavior="padding" automaticOffset style={styles.root}>{body}</KeyboardAvoidingView> : <View style={styles.root}>{body}</View>;
}

function FavoriteStar({ on, label, onPress }: { on: boolean; label: string; onPress: () => void }) {
  const { theme } = useUnistyles();
  const reduced = useReducedMotion();
  const scale = useSharedValue(1);
  const pop = useAnimatedStyle(() => ({ transform: [{ scale: scale.value }] }));
  return <Pressable style={styles.star} accessibilityRole="button" accessibilityLabel={`${on ? m.native_picker_unfavorite() : m.native_picker_favorite()}: ${label}`}
    onPress={() => {
      haptic.selection();
      if (!on && !reduced) scale.value = withSequence(withTiming(0.7, { duration: 80 }), withSpring(1, { duration: 320, dampingRatio: 0.5 }));
      onPress();
    }}>
    <Animated.View style={pop}><Icon name="Star" size={19} filled={on} color={on ? theme.tokens.status.warning : theme.tokens.text.muted} /></Animated.View>
  </Pressable>;
}

function RefreshButton({ disabled, onPress }: { disabled?: boolean; onPress: () => void }) {
  const { theme } = useUnistyles();
  const reduced = useReducedMotion();
  const turns = useSharedValue(0);
  const spin = useAnimatedStyle(() => ({ transform: [{ rotate: `${turns.value * 360}deg` }] }));
  return <Pressable disabled={disabled} accessibilityRole="button" accessibilityLabel={m.native_voice_models_refresh()} style={({ pressed }) => [styles.refresh, pressed && styles.pressed]}
    onPress={() => {
      if (!reduced) turns.value = withTiming(Math.ceil(turns.value) + 1, { duration: 600, easing: EASE_OUT });
      onPress();
    }}>
    <Animated.View style={spin}><Icon name="RefreshCw" size={18} color={theme.tokens.text.muted} /></Animated.View>
  </Pressable>;
}

const styles = StyleSheet.create((theme) => ({
  root: { flex: 1, minHeight: 0 },
  search: { height: 46, marginHorizontal: theme.base.space[4], marginBottom: theme.base.space[2], flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2],
    paddingHorizontal: theme.base.space[4], borderRadius: theme.base.radius.full, backgroundColor: theme.tokens.fillSubtle },
  searchInput: { flex: 1, height: 46, paddingVertical: 0, fontSize: theme.base.text.base, color: theme.tokens.text.primary },
  main: { flex: 1, minHeight: 0, flexDirection: 'row' },
  rail: { flexGrow: 0, width: 62 },
  railContent: { alignItems: 'center', gap: theme.base.space[1], paddingBottom: theme.base.space[2] },
  railItem: { alignItems: 'center', gap: theme.base.space[1.5] },
  railRule: { width: 22, height: 1, backgroundColor: theme.tokens.border.default },
  tab: { width: 46, height: 46, alignItems: 'center', justifyContent: 'center', borderWidth: 1.5, borderColor: 'transparent', borderRadius: theme.base.radius.full },
  tabOn: { borderColor: theme.tokens.accent.base, backgroundColor: theme.tokens.accent.dim },
  pane: { flex: 1, minWidth: 0, paddingLeft: theme.base.space[1.5], paddingRight: theme.base.space[4] },
  paneContent: { gap: theme.base.space[1], paddingBottom: theme.base.space[4] },
  head: { minHeight: 44, flexDirection: 'row', alignItems: 'center', paddingLeft: theme.base.space[1.5] },
  title: { flex: 1, fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  refresh: { width: 44, height: 44, alignItems: 'center', justifyContent: 'center' },
  list: { flex: 1, minHeight: 0 },
  listContent: { paddingBottom: theme.base.space[4] },
  row: { minHeight: 54, flexDirection: 'row', alignItems: 'center', overflow: 'hidden', backgroundColor: theme.tokens.fillSubtle },
  first: { borderTopLeftRadius: theme.base.radius.xl, borderTopRightRadius: theme.base.radius.xl },
  last: { borderBottomLeftRadius: theme.base.radius.xl, borderBottomRightRadius: theme.base.radius.xl },
  selected: { backgroundColor: theme.tokens.accent.dim },
  hairline: { position: 'absolute', top: 0, left: theme.base.space[4], right: 0, height: 1, backgroundColor: theme.tokens.border.subtle },
  pick: { flex: 1, minWidth: 0, minHeight: 54, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], paddingLeft: theme.base.space[4], paddingVertical: theme.base.space[2] },
  pressed: { opacity: 0.6 },
  off: { opacity: 0.4 },
  name: { flex: 1, minWidth: 0, gap: theme.base.space[0.5] },
  label: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium, color: theme.tokens.text.primary },
  labelOn: { fontWeight: theme.base.weight.semibold },
  hint: { fontSize: theme.base.text.xxs, color: theme.tokens.text.secondary },
  free: { paddingHorizontal: theme.base.space[1.5], borderRadius: theme.base.radius.sm, borderWidth: 1, borderColor: theme.tokens.border.default,
    fontSize: theme.base.text.xxs, color: theme.tokens.text.secondary },
  star: { width: 46, minHeight: 54, alignItems: 'center', justifyContent: 'center' },
  noStar: { width: theme.base.space[3] },
  footerOpen: { overflow: 'visible' },
  footer: { flexGrow: 0, flexShrink: 1, maxHeight: '50%' },
  footerContent: { gap: theme.base.space[3], paddingHorizontal: theme.base.space[4], paddingTop: theme.base.space[2], paddingBottom: theme.base.space[6] },
}));
