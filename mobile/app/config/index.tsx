import { useCallback, useEffect, useLayoutEffect, useMemo, useState } from 'react';
import { View } from 'react-native';
import Animated, { useAnimatedScrollHandler, useSharedValue } from 'react-native-reanimated';
import { scheduleOnRN } from 'react-native-worklets';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import Constants from 'expo-constants';
import { useIsFocused, useNavigation, useRouter } from 'expo-router';
import { useHeaderHeight } from 'expo-router/react-navigation';
import * as m from '@hangar/core/src/paraglide/messages';
import { Screen } from '../../src/ui/Screen';
import { haptic } from '../../src/ui/haptics';
import { useServers } from '../../src/stores/servers';
import { useSessions } from '../../src/stores/sessions';
import { useDocsEntry } from '../../src/features/updates/docs';
import { useBenchAvailable } from '../../src/features/bench/benchFeed';
import { useWhatsAppSeen } from '../../src/features/config/whatsappSeen';
import { TourAnchor, TourHidden } from '../../src/features/tour/TourAnchor';
import {
  GROUP_SEAL_PAGE,
  INFRA_GROUPS,
  PRIMARY_GROUPS,
  availablePages,
  groupPages,
  groupSubtitle,
  headings,
  type Group,
  type SettingsPageEntry,
} from '../../src/features/config/settingsCatalog';
import { useSettingsRecents } from '../../src/features/config/settingsRecents';
import { SettingsCard, SettingsCategoryRow, SettingsSectionLabel } from '../../src/features/config/SettingsMenu';
import { SettingsCompactHeaderTitle, SettingsViewingHeader } from '../../src/features/config/SettingsViewingHeader';
import { SETTINGS_TOP_BAR_HEIGHT, SettingsTopBar, useActiveSettingsServer } from '../../src/features/config/SettingsTopBar';
import { SettingsServerSheet } from '../../src/features/config/SettingsServerSheet';
import { SettingsSearchLayer } from '../../src/features/config/SettingsSearchLayer';

export default function ConfigIndex() {
  useEffect(() => useSessions.getState().retain(), []);
  const router = useRouter();
  const navigation = useNavigation();
  const focused = useIsFocused();
  const headerHeight = useHeaderHeight();
  const insets = useSafeAreaInsets();
  const { theme } = useUnistyles();

  const scrollY = useSharedValue(0);
  const atTopShared = useSharedValue(true);
  const [atTop, setAtTop] = useState(true);
  const [barHeight, setBarHeight] = useState(SETTINGS_TOP_BAR_HEIGHT);
  const [searchOpen, setSearchOpen] = useState(false);
  const [serverSheetOpen, setServerSheetOpen] = useState(false);

  const rootTitle = m.config_modal_titulo();
  const renderHeaderTitle = useCallback(
    () => <SettingsCompactHeaderTitle title={rootTitle} scrollY={scrollY} />,
    [rootTitle, scrollY],
  );

  useLayoutEffect(() => {
    navigation?.setOptions?.({ headerTitle: renderHeaderTitle });
  }, [navigation, renderHeaderTitle]);

  const onScroll = useAnimatedScrollHandler({
    onScroll: (event) => {
      const y = event.contentOffset.y;
      scrollY.value = y;
      const nextAtTop = y <= 0;
      if (nextAtTop !== atTopShared.value) {
        atTopShared.value = nextAtTop;
        scheduleOnRN(setAtTop, nextAtTop);
      }
    },
  });

  const activeServer = useServers((s) => s.active());
  const docs = useDocsEntry(activeServer);
  const bench = useBenchAvailable(activeServer?.id);
  const available = useMemo(() => availablePages(docs.visible, bench), [bench, docs.visible]);
  const about = available.get('about');

  const whatsappSeen = useWhatsAppSeen((s) => s.seen);
  const newBadge = docs.count === 1 ? m.updates_history_new_one() : docs.count > 1 ? m.updates_history_new_count({ n: String(docs.count) }) : undefined;
  const server = useActiveSettingsServer();
  useEffect(() => {
    if (!server?.canSwitch && serverSheetOpen) setServerSheetOpen(false);
  }, [server?.canSwitch, serverSheetOpen]);
  const statusDot = server?.offline ? { color: theme.tokens.status.error, label: m.status_dot_down() } : undefined;

  const totalText = m.native_settings_count_adjustments({ n: String(available.size) });
  const headerMeta = server
    ? (server.sessionsSummary ? `${server.label} · ${server.sessionsSummary} · ${totalText}` : `${server.label} · ${totalText}`)
    : totalText;

  const appVersion = Constants.expoConfig?.version ?? null;
  const aboutSubtitle = appVersion ? `v${appVersion} · ${m.native_tours_menu_title()}` : m.native_tours_menu_title();

  function openGroup(id: Group) {
    router.push(`/config/group/${id}` as never);
  }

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

  function renderGroupRow(id: Group, index: number) {
    const pages = groupPages(id, available);
    const badge = id === 'system' ? newBadge : id === 'integrations' && !whatsappSeen ? m.native_settings_nav_new() : undefined;
    const dot = id === 'system' ? statusDot : undefined;
    const row = (
      <SettingsCategoryRow
        key={id}
        sealPage={GROUP_SEAL_PAGE[id]}
        title={headings[id]()}
        subtitle={groupSubtitle(pages)}
        badge={badge}
        dot={dot}
        isFirst={index === 0}
        onPress={() => openGroup(id)}
      />
    );
    if (id === 'preferences') {
      return (
        <TourAnchor key={id} id={focused && atTop ? 'settings-groups' : null}>
          {row}
        </TourAnchor>
      );
    }
    return row;
  }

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
          <SettingsViewingHeader title={rootTitle} meta={headerMeta} dotColor={server?.color} scrollY={scrollY} />

          <SettingsSectionLabel title={m.native_settings_section_primary()} />
          <SettingsCard>
            {PRIMARY_GROUPS.map((id, index) => renderGroupRow(id, index))}
          </SettingsCard>

          <SettingsSectionLabel title={m.native_settings_section_infra()} spaced />
          <SettingsCard>
            {INFRA_GROUPS.map((id, index) => renderGroupRow(id, index))}
          </SettingsCard>

          {about ? (
            <View style={styles.aboutWrap}>
              <SettingsCard>
                <SettingsCategoryRow
                  sealPage="about"
                  title={about.title()}
                  subtitle={aboutSubtitle}
                  isFirst
                  onPress={() => openPage(about)}
                />
              </SettingsCard>
            </View>
          ) : null}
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
  aboutWrap: { marginTop: theme.base.space[4] },
}));
