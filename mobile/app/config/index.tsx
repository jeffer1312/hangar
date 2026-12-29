import { useContext, useEffect, useMemo, useRef, useState } from 'react';
import { ScrollView, View } from 'react-native';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import Constants from 'expo-constants';
import { Stack, useIsFocused, useRouter } from 'expo-router';
import { useHeaderHeight } from 'expo-router/react-navigation';
import * as m from '@hangar/core/src/paraglide/messages';
import { Screen } from '../../src/ui/Screen';
import { haptic } from '../../src/ui/haptics';
import { useServers } from '../../src/stores/servers';
import { useSessions } from '../../src/stores/sessions';
import { useDocsEntry } from '../../src/features/updates/docs';
import { useBenchAvailable } from '../../src/features/bench/benchFeed';
import { useWhatsAppSeen } from '../../src/features/config/whatsappSeen';
import { useUnequal, useMainMachineFollow } from '../../src/features/mainMachine/store';
import { WorkingMarkPaused } from '../../src/ui/WorkingMark';
import { TourAnchor, TourHidden } from '../../src/features/tour/TourAnchor';
import { usePageScroll } from '../../src/features/tour/usePageScroll';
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
import { SettingsHeaderAction, SettingsHeaderTitle, useActiveSettingsServer } from '../../src/features/config/SettingsHeader';
import { SettingsServerSheet } from '../../src/features/config/SettingsServerSheet';
import { SettingsSearchLayer } from '../../src/features/config/SettingsSearchLayer';

export default function ConfigIndex() {
  useEffect(() => useSessions.getState().retain(), []);
  const router = useRouter();
  const focused = useIsFocused();
  const headerHeight = useHeaderHeight();
  const insets = useSafeAreaInsets();
  const { theme } = useUnistyles();

  const scroll = useRef<ScrollView>(null);
  const page = usePageScroll({ focused, header: headerHeight, scrollTo: (y, animated) => scroll.current?.scrollTo({ y, animated }) });
  const [searchOpen, setSearchOpen] = useState(false);
  const [serverSheetOpen, setServerSheetOpen] = useState(false);

  const activeServer = useServers((s) => s.active());
  const docs = useDocsEntry(activeServer);
  const bench = useBenchAvailable(activeServer?.id);
  const available = useMemo(() => availablePages(docs.visible, bench), [bench, docs.visible]);
  const about = available.get('about');

  const whatsappSeen = useWhatsAppSeen((s) => s.seen);
  const newBadge = docs.count === 1 ? m.updates_history_new_one() : docs.count > 1 ? m.updates_history_new_count({ n: String(docs.count) }) : undefined;
  const away = useContext(WorkingMarkPaused);
  useMainMachineFollow(focused && !away, 60_000);
  const unequal = useUnequal();
  const server = useActiveSettingsServer();
  useEffect(() => {
    if (!server?.canSwitch && serverSheetOpen) setServerSheetOpen(false);
  }, [server?.canSwitch, serverSheetOpen]);
  const statusDot = server?.offline ? { color: theme.tokens.status.error, label: m.status_dot_down() } : undefined;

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
    const badge = id === 'system' ? newBadge : id === 'integrations' && !whatsappSeen ? m.native_settings_nav_new()
      : id === 'machines' && unequal ? m.main_machine_decide_pending() : undefined;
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
        <TourAnchor key={id} id={focused ? 'settings-groups' : null}>
          {row}
        </TourAnchor>
      );
    }
    return row;
  }

  return (
    <Screen edges={['left', 'right']}>
      <Stack.Screen options={{
        headerLeft: () => <SettingsHeaderAction icon="ChevronLeft" label={m.comum_voltar()} onPress={() => router.back()} />,
        headerTitle: () => <SettingsHeaderTitle title={m.config_modal_titulo()} server={server} onOpenServer={openServerSheet} />,
        headerRight: () => <SettingsHeaderAction icon="Search" label={m.native_settings_search()} onPress={openSearch} />,
      }} />
      <TourHidden.Provider value={searchOpen || serverSheetOpen}>
        <ScrollView
          ref={scroll}
          style={styles.scroll}
          contentContainerStyle={[
            styles.content,
            { paddingTop: headerHeight + theme.base.space[3], paddingBottom: insets.bottom + theme.base.space[6] },
          ]}
          contentInsetAdjustmentBehavior="never"
          onScroll={page.onScroll}
          onContentSizeChange={page.onContentSizeChange}
          scrollEventThrottle={100}
          keyboardShouldPersistTaps="handled"
        >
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
        </ScrollView>
      </TourHidden.Provider>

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
