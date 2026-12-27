import { useEffect, useRef, useState } from 'react';
import { ActivityIndicator, Pressable, ScrollView, Text, View } from 'react-native';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { listFolderForServer, type FolderList, type Server } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { Icon } from '../../ui/Icon';
import { Sheet } from '../../ui/Sheet';
import { useSettingsColors } from '../config/colors';
import { loadErrorText } from '../create/loadError';

const baseName = (path: string) => path.replace(/[/\\]+$/, '').split(/[/\\]/).pop() || path;
function parentOf(path: string): string {
  const cut = path.replace(/[/\\]+$/, '').search(/[/\\][^/\\]*$/);
  return cut > 0 ? path.slice(0, cut) : path;
}

/** As pastas do servidor, a partir da home dele: o celular não tem seletor de pastas de outra máquina. */
export function FolderBrowserSheet({ server, open, onClose, onPick }: {
  server: Server; open: boolean; onClose: () => void; onPick: (path: string) => void;
}) {
  // Monta no mesmo render em que abre e só sai depois de a folha fechar.
  const [shown, setShown] = useState(open);
  if (open && !shown) setShown(true);
  const dismissed = () => { setShown(false); onClose(); };
  return (
    <Sheet open={open} sizes={['large']} scrollable onDismiss={dismissed} onPresentError={dismissed}>
      {shown ? <Browser server={server} onPick={onPick} /> : null}
    </Sheet>
  );
}

function Browser({ server, onPick }: { server: Server; onPick: (path: string) => void }) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const insets = useSafeAreaInsets();
  const current = useRef(server);
  current.current = server;
  const [path, setPath] = useState('~');
  const [home, setHome] = useState<string | null>(null);
  const [list, setList] = useState<FolderList | null>(null);
  const [error, setError] = useState('');
  const [attempt, setAttempt] = useState(0);

  useEffect(() => {
    const controller = new AbortController();
    setList(null);
    setError('');
    listFolderForServer(current.current, path, controller.signal).then((next) => {
      if (controller.signal.aborted) return;
      setList(next);
      if (path === '~') setHome(next.path);
    }).catch((cause: unknown) => { if (!controller.signal.aborted) setError(loadErrorText(cause, String(cause))); });
    return () => controller.abort();
  }, [path, attempt]);

  const here = path === '~' ? home : path;
  const up = here !== null && home !== null && here !== home ? parentOf(here) : null;
  const folders = list?.entries.filter((entry) => entry.is_dir) ?? [];
  return (
    <View style={[styles.body, { paddingBottom: insets.bottom + theme.base.space[3] }]}>
      <View style={styles.head}>
        {up !== null ? (
          <Pressable onPress={() => setPath(up)} accessibilityRole="button" accessibilityLabel={m.comum_voltar()} hitSlop={8}
            style={({ pressed }) => [styles.up, pressed && { backgroundColor: c.hover }]}><Icon name="ChevronLeft" size={22} color={c.text} /></Pressable>
        ) : null}
        <View style={styles.titles}>
          <Text accessibilityRole="header" style={[styles.title, { color: c.text }]} numberOfLines={1}>{here ? baseName(here) : m.native_project_folders_add()}</Text>
          {here ? <Text style={[styles.path, { color: c.muted, fontFamily: theme.base.fontMono }]} numberOfLines={1} ellipsizeMode="head">{here}</Text> : null}
        </View>
      </View>
      <ScrollView style={styles.scroll} contentContainerStyle={styles.list} nestedScrollEnabled>
        {error ? (
          <Pressable onPress={() => setAttempt((n) => n + 1)} accessibilityRole="button" style={styles.state}>
            <Text style={[styles.note, { color: theme.tokens.status.error }]}>{error}</Text>
            <Text style={[styles.note, { color: c.accentText }]}>{m.native_server_retry()}</Text>
          </Pressable>
        ) : !list ? <ActivityIndicator color={c.muted} style={styles.state} />
          : folders.length === 0 ? <Text style={[styles.note, styles.state, { color: c.muted }]}>{m.native_create_no_subfolders()}</Text>
          : folders.map((folder) => (
            <Pressable key={folder.path} onPress={() => setPath(folder.path)} accessibilityRole="button" accessibilityLabel={m.native_create_open({ nome: folder.name })}
              style={({ pressed }) => [styles.row, pressed && { backgroundColor: c.hover }]}>
              <Icon name="Folder" size={19} color={c.muted} />
              <Text style={[styles.rowName, { color: c.text }]} numberOfLines={1}>{folder.name}</Text>
              {folder.is_git ? <Text style={[styles.path, { color: c.faint }]}>git</Text> : null}
              <Icon name="ChevronRight" size={16} color={c.faint} />
            </Pressable>
          ))}
      </ScrollView>
      <Pressable onPress={() => { if (here && list) onPick(here); }} disabled={!here || !list} accessibilityRole="button" accessibilityState={{ disabled: !here || !list }}
        style={({ pressed }) => [styles.pick, { backgroundColor: c.text, opacity: !here || !list ? 0.5 : pressed ? 0.85 : 1 }]}>
        <Text style={[styles.pickText, { color: theme.tokens.bg.base }]} numberOfLines={1}>
          {here ? m.mobile_project_folders_add_named({ nome: baseName(here) }) : m.native_project_folders_add()}
        </Text>
      </Pressable>
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  body: { flex: 1, paddingHorizontal: theme.base.space[4], gap: theme.base.space[2] },
  head: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], minHeight: 44 },
  up: { width: 40, height: 40, borderRadius: theme.base.radius.md, alignItems: 'center', justifyContent: 'center' },
  titles: { flex: 1, minWidth: 0 },
  title: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold },
  path: { fontSize: theme.base.text.xxs },
  scroll: { flex: 1 },
  list: { paddingBottom: theme.base.space[3] },
  state: { paddingVertical: theme.base.space[6], gap: theme.base.space[2] },
  note: { fontSize: theme.base.text.sm, textAlign: 'center' },
  row: { minHeight: 48, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], paddingHorizontal: theme.base.space[2], borderRadius: theme.base.radius.sm },
  rowName: { flex: 1, minWidth: 0, fontSize: theme.base.text.sm },
  pick: { minHeight: 50, borderRadius: 14, alignItems: 'center', justifyContent: 'center', paddingHorizontal: theme.base.space[4] },
  pickText: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.medium },
}));
