import { useEffect, useMemo, useRef, useState } from 'react';
import { Modal, Pressable, ScrollView, Text, TextInput, View } from 'react-native';
import Animated, { Easing, useAnimatedStyle, useReducedMotion, useSharedValue, withTiming } from 'react-native-reanimated';
import { KeyboardAvoidingView } from 'react-native-keyboard-controller';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import * as m from '@hangar/core/src/paraglide/messages';
import { haptic } from '../../ui/haptics';
import { Icon } from '../../ui/Icon';
import { superficie } from '../../theme/superficie';
import { useSettingsColors } from './colors';
import {
  QUICK_ACCESS_PAGES,
  groupOfPage,
  headings,
  searchSettings,
  type SettingsPageEntry,
} from './settingsCatalog';
import { SettingsCard, SettingsPageRow, SettingsSectionLabel } from './SettingsMenu';
import { SETTINGS_PAGES, settingsListColor, type SettingsPageId } from './settingsPages';
import { useSettingsRecents } from './settingsRecents';
import { SettingsGlyph } from './SettingsSeal';

const EASE_OUT = Easing.bezier(0.23, 1, 0.32, 1);
const EASE_ICON = Easing.bezier(0.2, 0, 0, 1);

/** Camada de busca ancorada no topo: acompanha a barra superior, mostra Acesso rápido + Recentes e filtra na digitação. */
export function SettingsSearchLayer({ open, available, onClose, onSelect }: {
  open: boolean;
  available: ReadonlyMap<SettingsPageId, SettingsPageEntry>;
  onClose: () => void;
  onSelect: (destination: SettingsPageEntry) => void;
}) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const insets = useSafeAreaInsets();
  const reduced = useReducedMotion();
  const inputRef = useRef<TextInput>(null);
  const [query, setQuery] = useState('');
  const recents = useSettingsRecents((s) => s.recents);

  const progress = useSharedValue(0);
  const clearVis = useSharedValue(0);

  useEffect(() => {
    if (open) {
      progress.value = reduced ? 1 : withTiming(1, { duration: 200, easing: EASE_OUT });
      const timer = setTimeout(() => inputRef.current?.focus(), 40);
      return () => clearTimeout(timer);
    }
    progress.value = 0;
    setQuery('');
  }, [open, progress, reduced]);

  const hasQuery = query.trim().length > 0;
  const hasText = query.length > 0;
  useEffect(() => {
    clearVis.value = reduced ? (hasText ? 1 : 0) : withTiming(hasText ? 1 : 0, { duration: 180, easing: EASE_ICON });
  }, [clearVis, hasText, reduced]);

  const layerAnim = useAnimatedStyle(() => {
    const p = progress.value;
    if (reduced) return { opacity: p };
    return {
      opacity: p,
      transform: [{ translateY: (1 - p) * 12 }, { scale: 0.985 + 0.015 * p }],
    };
  });

  const clearAnim = useAnimatedStyle(() => {
    const p = clearVis.value;
    if (reduced) return { opacity: p };
    return { opacity: p, transform: [{ scale: 0.25 + 0.75 * p }] };
  });

  const quickPages = useMemo(
    () => QUICK_ACCESS_PAGES.map((id) => available.get(id)).filter((p): p is SettingsPageEntry => !!p),
    [available],
  );
  const recentPages = useMemo(
    () => recents.map((id) => available.get(id)).filter((p): p is SettingsPageEntry => !!p),
    [available, recents],
  );
  const hits = useMemo(() => (hasQuery ? searchSettings(query, available) : []), [available, hasQuery, query]);

  if (!open) return null;

  function choose(destination: SettingsPageEntry, isQuick?: boolean) {
    if (isQuick) haptic.selection();
    setQuery('');
    onSelect(destination);
  }

  return (
    <Modal
      visible={open}
      transparent
      animationType="none"
      statusBarTranslucent
      navigationBarTranslucent
      onRequestClose={onClose}
    >
      <Animated.View
        style={[
          styles.root,
          { backgroundColor: theme.tokens.bg.base, paddingTop: insets.top, paddingLeft: insets.left, paddingRight: insets.right },
          layerAnim,
        ]}
      >
        <KeyboardAvoidingView behavior="padding" automaticOffset style={styles.flex}>
          <View style={[styles.header, { borderBottomColor: c.border }]}>
            <Text style={[styles.headerTitle, { color: c.text }]} accessibilityRole="header">
              {m.native_settings_search_title()}
            </Text>
            <Pressable
              onPress={onClose}
              hitSlop={8}
              accessibilityRole="button"
              accessibilityLabel={m.atualizar_fechar()}
              style={styles.closeBtn}
            >
              <Text style={[styles.closeLabel, { color: c.accentText }]}>{m.atualizar_fechar()}</Text>
            </Pressable>
          </View>

          <View style={[styles.inputDock, { borderBottomColor: c.border }]}>
            <View style={[styles.inputField, { backgroundColor: superficie(theme, 0.8), borderColor: c.accentText }]}>
              <Icon name="Search" size={16} color={c.muted} />
              <TextInput
                ref={inputRef}
                value={query}
                onChangeText={setQuery}
                placeholder={m.native_settings_search()}
                placeholderTextColor={c.faint}
                accessibilityLabel={m.native_settings_search()}
                autoCorrect={false}
                autoCapitalize="none"
                returnKeyType="search"
                style={[styles.input, { color: c.text }]}
              />
              <Animated.View
                style={clearAnim}
                pointerEvents={hasText ? 'auto' : 'none'}
                accessibilityElementsHidden={!hasText}
                importantForAccessibility={hasText ? 'auto' : 'no-hide-descendants'}
              >
                <Pressable
                  onPress={() => { setQuery(''); inputRef.current?.focus(); }}
                  hitSlop={8}
                  accessibilityRole="button"
                  accessibilityLabel={m.native_settings_search_clear()}
                  style={[styles.clearBtn, { backgroundColor: c.hover }]}
                >
                  <Icon name="X" size={14} color={c.text} />
                </Pressable>
              </Animated.View>
            </View>
          </View>

          <ScrollView
            style={styles.flex}
            contentContainerStyle={[styles.body, { paddingBottom: Math.max(theme.base.space[4], insets.bottom) }]}
            keyboardShouldPersistTaps="handled"
            keyboardDismissMode="on-drag"
          >
            {!hasQuery ? (
              <>
                {quickPages.length > 0 ? (
                  <>
                    <SettingsSectionLabel title={m.native_settings_search_quick()} />
                    <View style={styles.chips}>
                      {quickPages.map((p) => (
                        <Pressable
                          key={p.page}
                          onPress={() => choose(p, true)}
                          accessibilityRole="button"
                          accessibilityLabel={p.title()}
                          style={({ pressed }) => [
                            styles.chip,
                            { backgroundColor: superficie(theme, 0.8), borderColor: c.border },
                            pressed && { backgroundColor: c.hover },
                          ]}
                        >
                          <SettingsGlyph
                            glyph={SETTINGS_PAGES[p.page].glyph}
                            size={16}
                            color={settingsListColor(SETTINGS_PAGES[p.page].area, c.dark)}
                          />
                          <Text style={[styles.chipText, { color: c.text }]}>{p.title()}</Text>
                        </Pressable>
                      ))}
                    </View>
                  </>
                ) : null}

                {recentPages.length > 0 ? (
                  <>
                    <SettingsSectionLabel title={m.native_settings_search_recent()} spaced={quickPages.length > 0} />
                    <SettingsCard>
                      {recentPages.map((p, index) => (
                        <SettingsPageRow
                          key={p.page}
                          page={p.page}
                          title={p.title()}
                          subtitle={headings[groupOfPage(p.page)]()}
                          isFirst={index === 0}
                          onPress={() => choose(p)}
                        />
                      ))}
                    </SettingsCard>
                  </>
                ) : null}
              </>
            ) : hits.length === 0 ? (
              <Text style={[styles.empty, { color: c.muted }]}>{m.native_settings_search_none()}</Text>
            ) : (
              <>
                <SettingsSectionLabel title={m.native_settings_search_results({ n: String(hits.length) })} />
                <SettingsCard>
                  {hits.map((hit, index) => (
                    <SettingsPageRow
                      key={hit.key}
                      page={hit.destination.page}
                      title={hit.label}
                      subtitle={hit.groupTitle}
                      highlight={query}
                      isFirst={index === 0}
                      onPress={() => choose(hit.destination)}
                    />
                  ))}
                </SettingsCard>
              </>
            )}
          </ScrollView>
        </KeyboardAvoidingView>
      </Animated.View>
    </Modal>
  );
}

const styles = StyleSheet.create((theme) => ({
  root: { flex: 1 },
  flex: { flex: 1 },
  header: {
    minHeight: 48,
    paddingHorizontal: theme.base.space[4],
    flexDirection: 'row',
    alignItems: 'center',
    justifyContent: 'space-between',
    borderBottomWidth: 1,
  },
  headerTitle: { flex: 1, minWidth: 0, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  closeBtn: { flexShrink: 0, minHeight: 44, justifyContent: 'center', paddingLeft: theme.base.space[3] },
  closeLabel: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  body: { padding: theme.base.space[4] },
  chips: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[2] },
  chip: {
    maxWidth: '100%',
    minHeight: 44,
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[2],
    paddingHorizontal: theme.base.space[3],
    paddingVertical: theme.base.space[2],
    borderRadius: theme.base.radius.md,
    borderWidth: 1,
  },
  chipText: { flexShrink: 1, fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold },
  empty: { paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[4], fontSize: theme.base.text.sm },
  inputDock: {
    borderBottomWidth: 1,
    paddingVertical: theme.base.space[3],
    paddingHorizontal: theme.base.space[4],
  },
  inputField: {
    minHeight: 48,
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[2],
    paddingLeft: theme.base.space[4],
    paddingRight: theme.base.space[2],
    borderRadius: theme.base.radius.full,
    borderWidth: 1,
  },
  input: { flex: 1, minHeight: 44, fontSize: theme.base.text.sm, padding: 0 },
  clearBtn: { width: 28, height: 28, borderRadius: theme.base.radius.full, alignItems: 'center', justifyContent: 'center' },
}));
