import { useCallback, useEffect, useLayoutEffect, useMemo, useState } from 'react';
import { Pressable, Text, View } from 'react-native';
import Animated, { useAnimatedScrollHandler, useSharedValue } from 'react-native-reanimated';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { useIsFocused, useLocalSearchParams, useNavigation, useRouter } from 'expo-router';
import { useHeaderHeight } from 'expo-router/react-navigation';
import * as m from '@hangar/core/src/paraglide/messages';
import { Screen } from '../../../src/ui/Screen';
import { haptic } from '../../../src/ui/haptics';
import { useServers } from '../../../src/stores/servers';
import { useSessions } from '../../../src/stores/sessions';
import { useDocsEntry } from '../../../src/features/updates/docs';
import { useBenchAvailable } from '../../../src/features/bench/benchFeed';
import { useWhatsAppSeen } from '../../../src/features/config/whatsappSeen';
import { TourAnchor, TourHidden } from '../../../src/features/tour/TourAnchor';
import { useSettingsColors } from '../../../src/features/config/colors';
import {
  STATUS_ROUTE,
  UPDATES_ROUTE,
  WHATSAPP_ROUTE,
  availablePages,
  groupPages,
  headings,
  isGroupId,
  pageScopeSubtitle,
  type SettingsPageEntry,
} from '../../../src/features/config/settingsCatalog';
import { useSettingsRecents } from '../../../src/features/config/settingsRecents';
import { SettingsCard, SettingsPageRow } from '../../../src/features/config/SettingsMenu';
import { SettingsCompactHeaderTitle, SettingsViewingHeader } from '../../../src/features/config/SettingsViewingHeader';
import { SETTINGS_TOP_BAR_HEIGHT, SettingsTopBar, useActiveSettingsServer } from '../../../src/features/config/SettingsTopBar';
import { SettingsServerSheet } from '../../../src/features/config/SettingsServerSheet';
import { SettingsSearchLayer } from '../../../src/features/config/SettingsSearchLayer';

export default function ConfigGroupScreen() {
  useEffect(() => useSessions.getState().retain(), []);
  const { id } = useLocalSearchParams<{ id?: string }>();
  const router = useRouter();
  const navigation = useNavigation();
  const focused = useIsFocused();
  const headerHeight = useHeaderHeight();
  const insets = useSafeAreaInsets();
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const scrollY = useSharedValue(0);

  const [barHeight, setBarHeight] = useState(SETTINGS_TOP_BAR_HEIGHT);
  const [searchOpen, setSearchOpen] = useState(false);
  const [serverSheetOpen, setServerSheetOpen] = useState(false);

  const groupId = isGroupId(id) ? id : null;
  const title = groupId ? headings[groupId]() : m.config_modal_titulo();

  const renderHeaderTitle = useCallback(
    () => <SettingsCompactHeaderTitle title={title} scrollY={scrollY} />,
    [scrollY, title],
  );

  useLayoutEffect(() => {
    navigation?.setOptions?.({ title, headerTitle: groupId ? renderHeaderTitle : undefined });
  }, [groupId, navigation, renderHeaderTitle, title]);

  const activeServer = useServers((s) => s.active());
  const docs = useDocsEntry(activeServer);
  const bench = useBenchAvailable(activeServer?.id);
  const available = useMemo(() => availablePages(docs.visible, bench), [bench, docs.visible]);
  const pages = useMemo(() => (groupId ? groupPages(groupId, available) : []), [available, groupId]);

  const whatsappSeen = useWhatsAppSeen((s) => s.seen);
  const newBadge = docs.count === 1 ? m.updates_history_new_one() : docs.count > 1 ? m.updates_history_new_count({ n: String(docs.count) }) : undefined;
  const server = useActiveSettingsServer();
  useEffect(() => {
    if (!server?.canSwitch && serverSheetOpen) setServerSheetOpen(false);
  }, [server?.canSwitch, serverSheetOpen]);
  const statusDot = server?.offline ? { color: theme.tokens.status.error, label: m.status_dot_down() } : undefined;

  const onScroll = useAnimatedScrollHandler({
    onScroll: (event) => {
      scrollY.value = event.contentOffset.y;
    },
  });

  function openPage(entry: SettingsPageEntry) {
    useSettingsRecents.getState().record(entry.page);
    router.push(entry.route as never);
  }

  function openFromSearch(entry: SettingsPageEntry) {
    setSearchOpen(false);
    openPage(entry);
  }

  function openSearch() {
    haptic.light();
    setSearchOpen(true);
  }

  function openServerSheet() {
    haptic.light();
    setServerSheetOpen(true);
  }

  if (!groupId) {
    return (
      <Screen edges={['left', 'right', 'bottom']}>
        <View style={[styles.missing, { paddingTop: headerHeight + theme.base.space[6] }]}>
          <Text style={[styles.missingText, { color: c.muted }]}>{m.native_settings_search_none()}</Text>
          <Pressable onPress={() => router.back()} accessibilityRole="button" style={styles.missingBtn}>
            <Text style={[styles.missingBtnText, { color: c.accentText }]}>{m.comum_voltar()}</Text>
          </Pressable>
        </View>
      </Screen>
    );
  }

  const countText = m.native_settings_count_pages({ n: String(pages.length) });
  const headerMeta = server ? `${server.label} · ${countText}` : countText;

  return (
    <Screen edges={['left', 'right']}>
      <TourHidden.Provider value={searchOpen || serverSheetOpen}>
        <Animated.ScrollView
          style={styles.scroll}
          contentContainerStyle={[
            styles.content,
            { paddingTop: headerHeight + barHeight, paddingBottom: insets.bottom + theme.base.space[6] },
          ]}
          contentInsetAdjustmentBehavior="never"
          onScroll={onScroll}
          scrollEventThrottle={16}
          keyboardShouldPersistTaps="handled"
        >
          <SettingsViewingHeader title={title} meta={headerMeta} dotColor={server?.color} scrollY={scrollY} />
          <SettingsCard>
            {pages.map((entry, index) => {
              const subtitle = pageScopeSubtitle(entry.scope, server?.label);
              const row = (
                <SettingsPageRow
                  key={entry.route}
                  page={entry.page}
                  title={entry.title()}
                  subtitle={subtitle}
                  dot={entry.route === STATUS_ROUTE ? statusDot : undefined}
                  badge={
                    entry.route === UPDATES_ROUTE
                      ? newBadge
                      : entry.route === WHATSAPP_ROUTE && !whatsappSeen
                        ? m.native_settings_nav_new()
                        : undefined
                  }
                  isFirst={index === 0}
                  index={index}
                  stagger
                  onPress={() => openPage(entry)}
                />
              );
              return entry.anchor
                ? <TourAnchor key={entry.route} id={focused ? entry.anchor : null}>{row}</TourAnchor>
                : row;
            })}
          </SettingsCard>
        </Animated.ScrollView>
      </TourHidden.Provider>

      <SettingsTopBar
        server={server}
        topOffset={headerHeight}
        onHeightChange={(h) => setBarHeight((prev) => (prev === h ? prev : h))}
        onOpenSearch={openSearch}
        onOpenServer={openServerSheet}
      />
      <SettingsServerSheet open={serverSheetOpen && Boolean(server?.canSwitch)} onClose={() => setServerSheetOpen(false)} />
      <SettingsSearchLayer open={searchOpen} available={available} onClose={() => setSearchOpen(false)} onSelect={openFromSearch} />
    </Screen>
  );
}

const styles = StyleSheet.create((theme) => ({
  scroll: { flex: 1 },
  content: { paddingHorizontal: theme.base.space[4] },
  missing: { flex: 1, paddingHorizontal: theme.base.space[4], gap: theme.base.space[3] },
  missingText: { fontSize: theme.base.text.sm },
  missingBtn: { minHeight: 44, justifyContent: 'center', alignSelf: 'flex-start' },
  missingBtnText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
}));
