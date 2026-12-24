import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { ActivityIndicator, Keyboard, Pressable, ScrollView, Text, TextInput, View } from 'react-native';
import { LegendList } from '@legendapp/list/react-native';
import { KeyboardAvoidingView } from 'react-native-keyboard-controller';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { modelFavoriteKey, PICKER_FAVORITES, pickerEntries, providerName, type PickerEntry, type PickerRow, type Provider } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { Empty, Failure, Notice, Skeleton } from '../../chat/SessionSettingsParts';
import { useModelFavorites } from '../../stores/modelFavorites';
import { haptic } from '../../ui/haptics';
import { Icon } from '../../ui/Icon';
import { ProviderGlyph } from '../../ui/ProviderGlyph';
import type { PillMenuItem } from './PillMenu';
import { modelItemKey } from './pills';

/** Aba que não é de agente: os provedores do Claude, com conteúdo próprio (`pane`). */
export const PICKER_PROVIDERS = 'providers';

/** `dimmed`: agente que não pode ser usado; a aba abre e quem monta o seletor diz o motivo no `pane`. */
export interface PickerTab { id: string; dimmed?: boolean }

/** A linha do seletor de um modelo do agente. O id cru não aparece: o provedor vira o título do cartão. */
export function pickerRow(agent: string, item: PillMenuItem): PickerRow {
  const id = modelItemKey(item);
  const group = item.provider ?? (agent === 'pi' || agent === 'omp' || agent === 'kimi' ? id.slice(0, Math.max(0, id.indexOf('/'))) || undefined : undefined);
  return { agent, id, label: item.label, hint: item.hint === id ? undefined : item.hint, group, free: item.free, selected: !!item.selected, disabled: !!item.unavailable };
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
  const { ids: favorites, toggle } = useModelFavorites();
  const entries = useMemo(() => pickerEntries(rows, favorites, tab, query), [rows, favorites, tab, query]);
  const searching = !!query.trim();
  const locked = disabled || !!busyKey;
  // A lista só redesenha a linha que muda: o toque passa pela ref para nunca usar o `onPick` de um desenho antigo.
  const latestPick = useRef(onPick);
  latestPick.current = onPick;
  const pick = (row: PickerRow) => { input.current?.blur(); if (!row.selected) haptic.selection(); latestPick.current(row); };

  const renderEntry = ({ item: entry }: { item: PickerEntry }) => {
    if (entry.kind === 'title') return <Text style={styles.group} accessibilityRole="header" numberOfLines={1}>{entry.title}</Text>;
    const { key, row, favorite, first, last, place } = entry;
    const selected = selectedKey ? selectedKey === key : !!row.selected;
    const detail = place ?? row.hint;
    return <View style={[styles.row, first && styles.first, last && styles.last, selected && styles.selected]}>
      {first ? null : <View style={styles.hairline} />}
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
      {row.id ? <Pressable onPress={() => { haptic.selection(); toggle(key); }} style={styles.star} accessibilityRole="button"
        accessibilityLabel={`${favorite ? m.native_picker_unfavorite() : m.native_picker_favorite()}: ${row.label}`}>
        <Icon name="Star" size={18} filled={favorite} color={favorite ? theme.tokens.status.warning : theme.tokens.text.muted} />
      </Pressable> : <View style={styles.noStar} />}
    </View>;
  };

  // Favoritos juntam vários agentes: o que já chegou aparece mesmo com outro lendo ou falho.
  const partial = tab === PICKER_FAVORITES && !!entries.length;
  const list = loading && !searching && !partial ? <Skeleton rows={5} />
    : error && !searching && !partial ? <Failure text={error} onRetry={() => onRetry?.()} />
      : entries.length ? <LegendList style={styles.list} contentContainerStyle={styles.listContent} data={entries} keyExtractor={(entry) => entry.key} renderItem={renderEntry}
        extraData={`${selectedKey ?? ''}|${busyKey ?? ''}|${locked}`} getItemType={(entry) => entry.kind}
        estimatedItemSize={52} recycleItems={false} nestedScrollEnabled keyboardShouldPersistTaps="handled" />
        : <Empty text={searching ? m.native_ctl_no_results() : tab === PICKER_FAVORITES && !favorites.size ? m.native_picker_no_favorites() : emptyText ?? m.comum_nenhum_modelo()} />;

  const body = <>
    <View style={styles.search}>
      <Icon name="Search" size={16} color={theme.tokens.text.muted} />
      <TextInput ref={input} editable={!disabled} value={query} onChangeText={setQuery} onFocus={() => setTyping(true)} onBlur={() => setTyping(false)}
        placeholder={m.model_picker_search()} accessibilityLabel={m.model_picker_search()} placeholderTextColor={theme.tokens.text.muted}
        autoCorrect={false} autoCapitalize="none" returnKeyType="search" clearButtonMode="while-editing" style={styles.searchInput} />
    </View>
    <View style={styles.main}>
      {searching ? null : <ScrollView style={styles.rail} contentContainerStyle={styles.railContent} nestedScrollEnabled showsVerticalScrollIndicator={false} keyboardShouldPersistTaps="handled">
        {tabs.map(({ id, dimmed }) => {
          const on = id === tab;
          return <View key={id} style={styles.railItem}>
            {id === PICKER_PROVIDERS ? <View style={styles.railRule} /> : null}
            <View><Pressable disabled={disabled} onPress={() => { if (!on) haptic.selection(); onTab(id); }}
              accessibilityRole="button" accessibilityLabel={tabName(id)} accessibilityState={{ selected: on, disabled }}
              style={({ pressed }) => [styles.tab, { backgroundColor: on ? theme.tokens.accent.dim : pressed ? theme.tokens.fillSubtle : 'transparent' }, dimmed && styles.off]}>
              {id === PICKER_FAVORITES ? <Icon name="Star" size={20} filled color={theme.tokens.status.warning} />
                : id === PICKER_PROVIDERS ? <Icon name="Cpu" size={20} color={theme.tokens.text.secondary} /> : <ProviderGlyph provider={id} size={21} inline />}
            </Pressable>
            {on ? <View style={styles.railMark} /> : null}</View>
            {id === PICKER_FAVORITES ? <View style={styles.railRule} /> : null}
          </View>;
        })}
      </ScrollView>}
      <View style={styles.pane}>
        <View style={styles.head}>
          <Text style={styles.title} accessibilityRole="header" numberOfLines={1}>{searching ? m.mobile_picker_results() : tabName(tab)}</Text>
          {onRefresh && !searching && !pane ? <Pressable onPress={onRefresh} disabled={loading || locked} accessibilityRole="button" accessibilityLabel={m.native_voice_models_refresh()}
            style={({ pressed }) => [styles.refresh, pressed && styles.pressed]}><Icon name="RefreshCw" size={18} color={theme.tokens.text.muted} /></Pressable> : null}
        </View>
        <Notice text={notice} />
        {pane && !searching ? <ScrollView contentContainerStyle={styles.paneContent} nestedScrollEnabled keyboardShouldPersistTaps="handled">{pane}</ScrollView>
          : <>{searching ? null : header}
            {error && error !== othersError && (searching || partial) ? <Failure text={error} onRetry={() => onRetry?.()} /> : null}
            {othersError && (searching || tab === PICKER_FAVORITES) ? <Failure text={othersError} onRetry={() => onRetryOthers?.()} /> : null}{list}</>}
      </View>
    </View>
    {footer && !typing ? <ScrollView style={styles.footer} contentContainerStyle={styles.footerContent} nestedScrollEnabled keyboardShouldPersistTaps="handled">{footer}</ScrollView> : null}
  </>;
  return avoidKeyboard ? <KeyboardAvoidingView behavior="padding" automaticOffset style={styles.root}>{body}</KeyboardAvoidingView> : <View style={styles.root}>{body}</View>;
}

const styles = StyleSheet.create((theme) => ({
  root: { flex: 1, minHeight: 0 },
  search: { height: 44, marginHorizontal: theme.base.space[4], marginBottom: theme.base.space[2], flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2],
    paddingHorizontal: theme.base.space[3], borderRadius: theme.base.radius.md, backgroundColor: theme.tokens.fillSubtle },
  searchInput: { flex: 1, height: 44, paddingVertical: 0, fontSize: theme.base.text.base, color: theme.tokens.text.primary },
  main: { flex: 1, minHeight: 0, flexDirection: 'row' },
  rail: { flexGrow: 0, width: 60, borderRightWidth: 1, borderColor: theme.tokens.border.default },
  railContent: { alignItems: 'center', gap: theme.base.space[1], paddingBottom: theme.base.space[2] },
  railItem: { alignItems: 'center', gap: theme.base.space[1.5] },
  railRule: { width: 26, height: 1, backgroundColor: theme.tokens.border.default },
  railMark: { position: 'absolute', right: -7, top: 12, width: 3, height: 22, borderRadius: theme.base.radius.full, backgroundColor: theme.tokens.accent.base },
  tab: { width: 46, height: 46, alignItems: 'center', justifyContent: 'center', borderRadius: theme.base.radius.md },
  pane: { flex: 1, minWidth: 0, paddingHorizontal: theme.base.space[3] },
  paneContent: { gap: theme.base.space[1], paddingBottom: theme.base.space[4] },
  head: { minHeight: 44, flexDirection: 'row', alignItems: 'center', paddingLeft: theme.base.space[1] },
  title: { flex: 1, fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  refresh: { width: 44, height: 44, alignItems: 'center', justifyContent: 'center' },
  list: { flex: 1, minHeight: 0 },
  listContent: { paddingBottom: theme.base.space[4] },
  group: { paddingHorizontal: theme.base.space[1], paddingTop: theme.base.space[3], paddingBottom: theme.base.space[1.5], fontSize: theme.base.text.xs, color: theme.tokens.text.secondary },
  row: { minHeight: 52, flexDirection: 'row', alignItems: 'center', overflow: 'hidden', backgroundColor: theme.tokens.fillSubtle },
  first: { borderTopLeftRadius: theme.base.radius.md, borderTopRightRadius: theme.base.radius.md },
  last: { borderBottomLeftRadius: theme.base.radius.md, borderBottomRightRadius: theme.base.radius.md },
  selected: { backgroundColor: theme.tokens.accent.dim },
  hairline: { position: 'absolute', top: 0, left: theme.base.space[3], right: 0, height: 1, backgroundColor: theme.tokens.border.subtle },
  pick: { flex: 1, minWidth: 0, minHeight: 52, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], paddingLeft: theme.base.space[3], paddingVertical: theme.base.space[2] },
  pressed: { opacity: 0.6 },
  off: { opacity: 0.4 },
  name: { flex: 1, minWidth: 0, gap: theme.base.space[0.5] },
  label: { fontSize: theme.base.text.sm, color: theme.tokens.text.primary },
  labelOn: { fontWeight: theme.base.weight.semibold },
  hint: { fontSize: theme.base.text.xxs, color: theme.tokens.text.secondary },
  free: { paddingHorizontal: theme.base.space[1.5], borderRadius: theme.base.radius.sm, borderWidth: 1, borderColor: theme.tokens.border.default,
    fontSize: theme.base.text.xxs, color: theme.tokens.text.secondary },
  star: { width: 44, minHeight: 52, alignItems: 'center', justifyContent: 'center' },
  noStar: { width: theme.base.space[3] },
  footer: { flexGrow: 0, flexShrink: 1, maxHeight: '50%', borderTopWidth: 1, borderColor: theme.tokens.border.default },
  footerContent: { gap: theme.base.space[2], paddingHorizontal: theme.base.space[4], paddingTop: theme.base.space[2], paddingBottom: theme.base.space[6] },
}));
