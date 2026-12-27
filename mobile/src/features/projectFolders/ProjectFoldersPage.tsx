import { useCallback, useEffect, useRef, useState, type ReactNode } from 'react';
import { ActivityIndicator, Pressable, Text, TextInput, View } from 'react-native';
import Animated, { FadeIn, FadeOut, LinearTransition, useAnimatedStyle, useReducedMotion, useSharedValue, withDelay, withTiming } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { addRootForServer, projectFoldersForServer, removeRootForServer, type ProjectFolder, type ProjectFolders, type Server } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { useServers } from '../../stores/servers';
import { superficie } from '../../theme/superficie';
import { haptic } from '../../ui/haptics';
import { Icon, type IconName } from '../../ui/Icon';
import { useSettingsColors, withAlpha } from '../config/colors';
import { InfoNotice } from '../config/InfoNotice';
import { keptGet, keptTurn, serverScope, useKept, useKeptPage } from '../config/keptState';
import { Pill } from '../config/PageHeader';
import { Pagina } from '../config/Pagina';
import { SETTINGS_PAGES, settingsListColor } from '../config/settingsPages';
import { addRootError } from '../create/addRootError';
import { loadErrorText } from '../create/loadError';
import { FolderBrowserSheet } from './FolderBrowserSheet';

/** O que há dentro da pasta: "4 pastas, 3 com git". */
function contents(folder: ProjectFolder): string {
  if (folder.own) return m.native_setup_folders_own();
  const count = folder.folders === 0 ? m.native_setup_folders_empty()
    : folder.folders === 1 ? m.native_setup_folders_one() : m.native_setup_folders_many({ n: folder.folders });
  return folder.repos ? count + m.native_setup_folders_git({ n: folder.repos }) : count;
}

// 404 e 405: o servidor de antes destas rotas.
function failureText(cause: unknown): string {
  const status = (cause as { status?: number } | null)?.status;
  return status === 404 || status === 405 ? m.native_create_add_root_old_server() : loadErrorText(cause, String(cause));
}

export default function ProjectFoldersPage() {
  const server = useServers((s) => s.active());
  return server ? <Folders key={server.id} server={server} /> : <Pagina><InfoNotice text={m.native_settings_offline()} /></Pagina>;
}

function Folders({ server }: { server: Server }) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const reduced = useReducedMotion();
  const current = useRef(server);
  current.current = server;
  // O pedido em voo, o resultado e o texto digitado valem também para quem sai da tela e volta.
  const k = useKeptPage('project-folders', serverScope(server));
  const [folders, setFolders] = useKept<ProjectFolders | null>(k('folders'), null);
  const [loadError, setLoadError] = useKept(k('loadError'), '');
  const [busy, setBusy] = useKept<string | null>(k('busy'), null);
  const [error, setError] = useKept(k('error'), '');
  const [typing, setTyping] = useKept(k('typing'), false);
  const [typed, setTyped] = useKept(k('typed'), '');
  const [entered, setEntered] = useState<string | null>(null);
  const [browsing, setBrowsing] = useState(false);

  const load = useCallback(async () => {
    const live = keptTurn(k('load'));
    try {
      const next = await projectFoldersForServer(current.current);
      if (!live()) return;
      setFolders(next);
      setLoadError('');
    } catch (cause) {
      if (!live()) return;
      // A lista de antes de uma mudança já não vale: melhor dizer que a releitura falhou.
      setFolders(null);
      setLoadError(failureText(cause));
    }
  }, [k, setFolders, setLoadError]);
  useEffect(() => { void load(); }, [load]);

  async function change(key: string, run: () => Promise<string | null>, refusal: (cause: unknown) => string) {
    if (keptGet<string | null>(k('busy'), null) !== null) return;
    const live = keptTurn(k('change'));
    setBusy(key);
    setError('');
    try {
      const added = await run();
      if (!live()) return;
      setEntered(added);
      haptic.success();
      if (added !== null) { setTyping(false); setTyped(''); }
      await load();
    } catch (cause) {
      if (!live()) return;
      setError(refusal(cause));
      haptic.error();
    } finally {
      if (live()) setBusy(null);
    }
  }
  const add = (path: string) => change(path, async () => (await addRootForServer(current.current, path)).path, addRootError);
  const remove = (entry: string) => change(entry, async () => { await removeRootForServer(current.current, entry); return null; }, failureText);
  const addTyped = () => { const path = typed.trim(); if (path) void add(path); };

  if (loadError) return (
    <Pagina>
      <Text accessibilityRole="alert" style={[styles.text, { color: theme.tokens.status.error }]}>{loadError}</Text>
      <View style={styles.start}><Pill icon="RefreshCw" label={m.native_server_retry()} onPress={() => { setLoadError(''); void load(); }} /></View>
    </Pagina>
  );
  if (!folders) return <Pagina><Text style={[styles.text, { color: c.muted }]}>{m.native_server_loading()}</Text></Pagina>;

  const sky = settingsListColor(SETTINGS_PAGES.project_folders.area, c.dark);
  const card = (folder: ProjectFolder, listed: boolean) => {
    const key = listed ? folder.entry : folder.path;
    const fresh = listed && entered === folder.path;
    return (
      <Animated.View key={folder.path} layout={reduced ? undefined : LinearTransition.duration(240)}
        entering={fresh && !reduced ? FadeIn.duration(220) : undefined} exiting={reduced ? undefined : FadeOut.duration(180)}>
        <FolderCard folder={folder} listed={listed} busy={busy === key} disabled={busy !== null}
          onPress={() => void (listed ? remove(key) : add(key))} />
        {fresh && !reduced ? <Glow color={sky} /> : null}
      </Animated.View>
    );
  };
  return (
    <>
      <Pagina>
        <Text style={[styles.text, { color: c.muted }]}>{m.native_project_folders_lead()}</Text>
        <Pressable onPress={() => { haptic.light(); setError(''); setBrowsing(true); }} disabled={busy !== null} accessibilityRole="button"
          accessibilityState={{ disabled: busy !== null }}
          style={({ pressed }) => [styles.add, { backgroundColor: c.text, opacity: busy !== null ? 0.6 : pressed ? 0.85 : 1 }]}>
          <Icon name="FolderPlus" size={20} color={theme.tokens.bg.base} />
          <Text style={[styles.addText, { color: theme.tokens.bg.base }]}>{m.native_project_folders_add()}</Text>
        </Pressable>
        {error ? <Text accessibilityRole="alert" style={[styles.text, { color: theme.tokens.status.error }]}>{error}</Text> : null}
        <Section title={m.native_project_folders_listed()}>
          {folders.listed.length ? folders.listed.map((folder) => card(folder, true))
            : <Text style={[styles.text, { color: c.muted }]}>{m.native_project_folders_none()}</Text>}
        </Section>
        {folders.found.length ? <Section title={m.native_project_folders_found()}>{folders.found.map((folder) => card(folder, false))}</Section> : null}
        {typing ? (
          <View style={styles.typeRow}>
            <TextInput value={typed} onChangeText={(text) => { setTyped(text); setError(''); }} onSubmitEditing={addTyped} editable={busy === null} autoFocus
              autoCapitalize="none" autoCorrect={false} spellCheck={false} returnKeyType="done" placeholder={m.native_server_root_placeholder()}
              placeholderTextColor={c.faint} accessibilityLabel={m.native_server_root_new()}
              style={[styles.input, { color: c.text, borderColor: c.border, backgroundColor: c.inset, fontFamily: theme.base.fontMono }]} />
            <OutlineButton label={m.native_server_root_add()} disabled={busy !== null || !typed.trim()} onPress={addTyped} />
          </View>
        ) : (
          <View style={styles.ask}>
            <Text style={[styles.text, { color: c.muted }]}>{m.native_project_folders_type_ask()}</Text>
            <Pressable onPress={() => setTyping(true)} accessibilityRole="button" hitSlop={{ top: 12, bottom: 12, left: 6, right: 12 }}>
              {({ pressed }) => <Text style={[styles.text, styles.link, { color: pressed ? c.muted : c.text }]}>{m.native_project_folders_type()}</Text>}
            </Pressable>
          </View>
        )}
      </Pagina>
      <FolderBrowserSheet server={server} open={browsing} onClose={() => setBrowsing(false)} onPick={(path) => { setBrowsing(false); void add(path); }} />
    </>
  );
}

function Section({ title, children }: { title: string; children: ReactNode }) {
  const c = useSettingsColors();
  return (
    <View style={styles.section}>
      <Text accessibilityRole="header" style={[styles.sectionTitle, { color: c.muted }]}>{title}</Text>
      {children}
    </View>
  );
}

function FolderCard({ folder, listed, busy, disabled, onPress }: {
  folder: ProjectFolder; listed: boolean; busy: boolean; disabled: boolean; onPress: () => void;
}) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const warning = theme.tokens.status.warning;
  const missing = !folder.exists;
  const icon: IconName = missing ? 'TriangleAlert' : listed ? 'Folder' : 'FolderPlus';
  const removeLabel = m.native_server_root_remove({ p: folder.name });
  return (
    <View style={[styles.card, missing ? { backgroundColor: withAlpha(warning, 0.1), borderColor: withAlpha(warning, 0.35) }
      : { backgroundColor: superficie(theme, 0.6), borderColor: c.border }]}>
      <View style={[styles.tile, { backgroundColor: missing ? withAlpha(warning, 0.16) : c.hover }]}><Icon name={icon} size={21} color={missing ? warning : c.text} /></View>
      <View style={styles.cardText}>
        <Text style={[styles.name, { color: c.text }]} numberOfLines={1}>{folder.name}</Text>
        <Text style={[styles.detail, { color: missing ? warning : c.muted }]}>{`${folder.shown} · ${missing ? m.mobile_project_folders_missing() : contents(folder)}`}</Text>
      </View>
      {busy ? <ActivityIndicator color={c.muted} />
        : !listed ? <OutlineButton icon="Plus" label={m.native_server_root_add()} a11y={`${m.native_server_root_add()}: ${folder.name}`} disabled={disabled} onPress={onPress} />
        : missing ? <OutlineButton label={m.native_server_remove()} a11y={removeLabel} disabled={disabled} onPress={onPress} />
        : (
          <Pressable onPress={onPress} disabled={disabled} accessibilityRole="button" accessibilityLabel={removeLabel} accessibilityState={{ disabled }} hitSlop={8}
            style={({ pressed }) => [styles.remove, pressed && { backgroundColor: c.hover }]}>
            <Icon name="X" size={20} color={c.muted} />
          </Pressable>
        )}
    </View>
  );
}

function OutlineButton({ label, a11y = label, icon, disabled, onPress }: { label: string; a11y?: string; icon?: IconName; disabled: boolean; onPress: () => void }) {
  const c = useSettingsColors();
  return (
    <Pressable onPress={onPress} disabled={disabled} accessibilityRole="button" accessibilityLabel={a11y} accessibilityState={{ disabled }} hitSlop={{ top: 6, bottom: 6 }}
      style={({ pressed }) => [styles.outline, { borderColor: c.borderStrong, opacity: disabled ? 0.5 : 1 }, pressed && { backgroundColor: c.hover }]}>
      {icon ? <Icon name={icon} size={16} color={c.text} /> : null}
      <Text style={[styles.outlineText, { color: c.text }]}>{label}</Text>
    </Pressable>
  );
}

/** A borda acesa da pasta que acabou de entrar; some sozinha. */
function Glow({ color }: { color: string }) {
  const opacity = useSharedValue(0.8);
  useEffect(() => { opacity.value = withDelay(800, withTiming(0, { duration: 1200 })); }, [opacity]);
  const style = useAnimatedStyle(() => ({ opacity: opacity.value }));
  return <Animated.View pointerEvents="none" style={[styles.glow, { borderColor: color }, style]} />;
}

const styles = StyleSheet.create((theme) => ({
  text: { fontSize: theme.base.text.sm, lineHeight: 21 },
  start: { flexDirection: 'row' },
  add: { minHeight: 50, borderRadius: 14, flexDirection: 'row', alignItems: 'center', justifyContent: 'center', gap: theme.base.space[2] },
  addText: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.medium },
  section: { gap: theme.base.space[2], marginTop: theme.base.space[2] },
  sectionTitle: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold, paddingLeft: 3 },
  card: { minHeight: 76, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[3], borderRadius: 15, borderWidth: 1 },
  glow: { position: 'absolute', top: 0, right: 0, bottom: 0, left: 0, borderRadius: 15, borderWidth: 1 },
  tile: { width: 42, height: 42, borderRadius: theme.base.radius.md, alignItems: 'center', justifyContent: 'center' },
  cardText: { flex: 1, minWidth: 0 },
  name: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold },
  detail: { fontSize: theme.base.text.xs, lineHeight: 18 },
  remove: { width: 40, height: 40, borderRadius: theme.base.radius.md, alignItems: 'center', justifyContent: 'center' },
  outline: { minHeight: 36, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5], paddingHorizontal: theme.base.space[3], borderRadius: 10, borderWidth: 1 },
  outlineText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
  ask: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[1], marginTop: theme.base.space[3], paddingLeft: 3 },
  link: { textDecorationLine: 'underline' },
  typeRow: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], marginTop: theme.base.space[3] },
  input: { flex: 1, minWidth: 0, minHeight: 44, borderWidth: 1, borderRadius: 10, paddingHorizontal: theme.base.space[3], fontSize: theme.base.text.xs },
}));
