import { useRef, type ReactNode } from 'react';
import { FlatList, Pressable, ScrollView, Text, View } from 'react-native';
import Animated, { Easing, useAnimatedStyle, useReducedMotion, useSharedValue, withTiming, type EntryAnimationsValues, type ExitAnimationsValues } from 'react-native-reanimated';
import { useKeyboardState } from 'react-native-keyboard-controller';
import { LinearGradient } from 'expo-linear-gradient';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { relativeTime, type FsEntry, type FsRoot, type WorktreeRepo } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { haptic } from '../../ui/haptics';
import { Icon, type IconName } from '../../ui/Icon';
import { useSettingsColors, withAlpha } from '../config/colors';
import { MainButton } from '../mainMachine/Buttons';
import { OUT, useTo } from '../mainMachine/Stage';
import { ChoiceSearch, choiceText, ChoiceTitle, LinkButton, SearchMatch, useChoiceShape } from './ChoiceParts';
import { FolderStage, pathStops, type PathCrumb } from './ChoiceStage';
import { FormButton, FormInput } from './CwdPickerParts';
import { folderCrumbs, itemKey, type FolderItem, type FolderRow } from './folderGroups';

// O menu de pasta da conversa nova: o palco com o caminho, a busca e as raízes parados no alto, e a lista que entra pelo lado.
// Quem lê as pastas e guarda a escolha é o CwdPicker.

const SLIDE_MS = 450;
const DRAW = Easing.bezierFn(0.32, 0.72, 0, 1);
const FADE = 34;

export interface FolderMenuMachine { name: string; icon: IconName }

interface Props {
  machine: FolderMenuMachine;
  crumbs: readonly PathCrumb[];
  repos: readonly WorktreeRepo[];
  roots: { list: FsRoot[]; active: FsRoot | null; loading: boolean; error: string; onRetry: () => void; onPick: (root: FsRoot) => void };
  addRoot: { open: boolean; onToggle: () => void; form: ReactNode };
  query: string;
  onQuery: (query: string) => void;
  /** `key`: a pasta listada. `onRetry` só quando a leitura falhou; recusa do servidor é só o motivo. */
  list: { key: string; items: FolderItem[]; loading: boolean; error: string | null; onRetry?: () => void; searchErrors: string[]; onRetrySearch: () => void; searchingMore: boolean };
  selected?: string | null;
  rootFor: (entry: FsEntry) => FsRoot;
  onChoose: (path: string, root: string) => void;
  onOpen: (path: string, root?: FsRoot) => void;
  openName?: string;
  onUse: () => void;
  badge: (row: FolderRow) => ReactNode;
  /** As linhas de worktree e das já mescladas. */
  special: (item: FolderItem) => ReactNode;
  newFolder: { onToggle: () => void; form: ReactNode };
  typed: { open: boolean; onToggle: () => void; value: string; onChange: (path: string) => void; onUse: () => void };
}

export function FolderMenu({ machine, crumbs, repos, roots, addRoot, query, onQuery, list, selected, rootFor, onChoose, onOpen, openName, onUse, badge, special, newFolder, typed }: Props) {
  useChoiceShape(true, true);
  const { theme } = useUnistyles();
  const still = useReducedMotion();
  const search = query.trim();
  const searching = !!search;
  // Com o teclado aberto só cabem a busca, a lista e o campo em uso.
  const typing = useKeyboardState((state) => state.isVisible);
  const around = useTo(typing ? 0 : 1, 250, 0, OUT, 1);
  const shown = useAnimatedStyle(() => ({ opacity: around.value }));
  const dim = useTo(searching ? 1 : 0, 350);
  const dimmed = useAnimatedStyle(() => ({ opacity: 1 - 0.55 * dim.value }));
  // O caminho não diz quais pastas têm Git: vale o que a lista já mostrou.
  const git = useRef(new Set<string>());
  const hasGit = (path: string) => git.current.has(path) || repos.some(({ repo, worktrees }) => repo === path || worktrees.some((copy) => copy.path === path));
  // 1: abriu uma pasta, a lista entra pela direita; -1: voltou; 0: trocou de raiz ou buscou, aparece no lugar.
  const side = useSharedValue(0);

  const note = (entry: FsEntry) => { if (entry.is_git) git.current.add(entry.path); };
  const open = (entry: FsEntry) => { haptic.selection(); note(entry); side.value = searching ? 0 : 1; onOpen(entry.path, rootFor(entry)); };
  const back = (path: string) => { haptic.selection(); side.value = searching ? 0 : -1; onOpen(path); };
  const choose = (entry: FsEntry) => { haptic.selection(); note(entry); onChoose(entry.path, rootFor(entry).path); };
  const pickRoot = (root: FsRoot) => { haptic.selection(); side.value = 0; onQuery(''); roots.onPick(root); };
  const typeSearch = (text: string) => { side.value = 0; onQuery(text); };

  const entering = (values: EntryAnimationsValues) => {
    'worklet';
    const config = { duration: SLIDE_MS, easing: DRAW };
    return {
      initialValues: { opacity: side.value ? 1 : 0, transform: [{ translateX: side.value * values.targetWidth }, { translateY: side.value ? 0 : 10 }] },
      animations: { opacity: withTiming(1, config), transform: [{ translateX: withTiming(0, config) }, { translateY: withTiming(0, config) }] },
    };
  };
  const exiting = (values: ExitAnimationsValues) => {
    'worklet';
    const config = { duration: SLIDE_MS, easing: DRAW };
    return {
      initialValues: { opacity: 1, transform: [{ translateX: 0 }] },
      animations: { opacity: withTiming(0, config), transform: [{ translateX: withTiming(-0.3 * side.value * values.currentWidth, config) }] },
    };
  };

  const detail = (entry: FsEntry) => {
    if (searching) {
      const way = folderCrumbs(rootFor(entry), entry.path);
      return m.new_chat_folder_in({ pasta: (way[way.length - 2] ?? way[0]).label });
    }
    return [[entry.is_git ? m.new_chat_folder_git() : '', relativeTime(entry.mtime)].filter(Boolean).join(', '), entry.has_claude_md ? 'CLAUDE.md' : ''].filter(Boolean).join(' · ');
  };
  const failure = (text: string, onRetry?: () => void) => <View style={styles.state}>
    <Text accessibilityRole="alert" style={onRetry ? choiceText.error : styles.none}>{text}</Text>
    {onRetry ? <LinkButton label={m.native_retry()} onPress={onRetry} /> : null}
  </View>;

  const body = list.loading ? <View style={styles.content}>{[0, 1, 2, 3].map((row) => <View key={row} style={[styles.card, styles.skeleton, { backgroundColor: theme.tokens.fillSubtle }]} />)}</View>
    : list.error ? failure(list.error, list.onRetry)
    : !list.items.length ? (searching && list.searchErrors.length ? null : <Text accessibilityLiveRegion="polite" style={[styles.none, styles.state]}>{searching ? m.native_create_no_results() : m.native_create_no_subfolders()}</Text>)
    : <FlatList data={list.items} keyExtractor={itemKey} style={styles.list} contentContainerStyle={styles.content} nestedScrollEnabled showsVerticalScrollIndicator={false}
        keyboardShouldPersistTaps="handled" keyboardDismissMode="on-drag"
        renderItem={({ item }) => item.kind !== 'folder' ? <View style={styles.special}>{special(item)}</View>
          : <FolderCard name={item.entry.name} search={search} detail={detail(item.entry)} git={item.entry.is_git} on={selected === item.entry.path} badge={item.group ? badge(item.group) : null}
              onPress={() => choose(item.entry)} onOpen={() => open(item.entry)} />} />;

  const [red, green, blue] = theme.tokens.glass.panelRgb;
  return <View style={styles.menu}>
    <Animated.View style={[typing && styles.hidden, shown]}>
      <FolderStage stops={pathStops(machine, crumbs.map((crumb) => ({ ...crumb, git: hasGit(crumb.path) })))} onBack={back} />
      <ChoiceTitle title={m.new_chat_folder_title()} body={m.new_chat_folder_body()} />
    </Animated.View>
    {roots.active || roots.loading ? <ChoiceSearch label={m.native_create_search()} value={query} onChange={typeSearch} /> : null}
    {roots.loading ? <View style={[styles.pills, styles.pillSkeletons]}>{[96, 84].map((width) => <View key={width} style={[styles.pill, { width, backgroundColor: theme.tokens.fillSubtle }]} />)}</View>
      : roots.error ? failure(`${m.native_create_roots_failed()} ${roots.error}`, roots.onRetry)
      : <Animated.View style={dimmed}>
          {roots.list.length ? null : <Text style={[styles.none, styles.state]}>{m.arquivo_sem_raizes()}</Text>}
          <ScrollView horizontal showsHorizontalScrollIndicator={false} style={styles.pillRow} contentContainerStyle={styles.pills} accessibilityLabel={m.native_create_roots()} keyboardShouldPersistTaps="handled">
            {roots.list.map((root) => <Pill key={root.path} label={root.name} on={roots.active?.path === root.path} onPress={() => pickRoot(root)} />)}
            <Pill label={m.native_create_add_root()} icon="Plus" expanded={addRoot.open} onPress={addRoot.onToggle} />
          </ScrollView>
        </Animated.View>}
    {addRoot.form ? <View style={styles.form}>{addRoot.form}</View> : null}

    {roots.active ? <View style={styles.box}>
      <Animated.View key={searching ? 'search' : list.key} entering={still ? undefined : entering} exiting={still ? undefined : exiting} style={StyleSheet.absoluteFill}>{body}</Animated.View>
      <LinearGradient pointerEvents="none" colors={[`rgba(${red},${green},${blue},0)`, `rgba(${red},${green},${blue},0.9)`]} style={styles.fade} />
    </View> : <View style={styles.box} />}
    {searching && list.searchErrors.length ? failure(list.searchErrors.join('\n'), list.onRetrySearch) : null}
    {list.searchingMore ? <Text style={[styles.none, styles.state]}>{m.comum_carregando()}</Text> : null}

    {newFolder.form ? <View style={styles.form}>{newFolder.form}</View>
      : typed.open ? <View style={[styles.form, styles.typed]}>
          <FormInput error={false} mono value={typed.value} onChangeText={typed.onChange} onSubmitEditing={typed.onUse} placeholder={m.native_create_path_placeholder()}
            accessibilityLabel={m.native_create_path_aria()} spellCheck={false} autoFocus returnKeyType="go" style={styles.typedField} />
          <FormButton label={m.comum_cancelar()} onPress={typed.onToggle} />
          <FormButton label={m.native_create_use()} primary disabled={!typed.value.trim()} onPress={typed.onUse} />
        </View>
      : <Animated.View style={[styles.foot, typing && styles.hidden, shown]}>
          {openName ? <View style={styles.use}><MainButton named label={m.native_create_use_named({ nome: openName })} look="accent" onPress={onUse} /></View> : null}
          <View style={styles.links}>
            {roots.active ? <LinkButton quiet icon="FolderPlus" label={m.arquivo_nova_pasta()} onPress={newFolder.onToggle} /> : null}
            <LinkButton quiet icon="Type" label={m.new_chat_folder_type()} onPress={typed.onToggle} />
          </View>
        </Animated.View>}
  </View>;
}

function Pill({ label, icon, on, expanded, onPress }: { label: string; icon?: IconName; on?: boolean; expanded?: boolean; onPress: () => void }) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  return <Pressable onPress={onPress} accessibilityRole="button" accessibilityLabel={label} accessibilityState={{ selected: on, expanded }} hitSlop={{ top: 5, bottom: 5 }}
    style={({ pressed }) => [styles.pill, { borderColor: c.border }, on && { borderWidth: 1.5, borderColor: theme.tokens.accent.base, backgroundColor: c.accentDim }, (pressed || expanded) && !on && { backgroundColor: c.hover }]}>
    {icon ? <Icon name={icon} size={16} color={theme.tokens.text.secondary} /> : <Text numberOfLines={1} style={[styles.pillText, on && { color: theme.tokens.text.primary }]}>{label}</Text>}
  </Pressable>;
}

/** Tocar na linha escolhe a pasta; o botão da direita entra nela. */
function FolderCard({ name, search, detail, git, on, badge, onPress, onOpen }: {
  name: string; search: string; detail: string; git: boolean; on: boolean; badge: ReactNode; onPress: () => void; onOpen: () => void;
}) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const mark = useTo(on ? 1 : 0, 300, 0, OUT, on ? 1 : 0);
  const marked = useAnimatedStyle(() => ({ opacity: mark.value }));
  const color = git ? theme.tokens.status.success : theme.tokens.accent.base;
  return <View style={[styles.card, { borderColor: c.border, backgroundColor: theme.tokens.fillSubtle }]}>
    <Animated.View pointerEvents="none" style={[styles.cardOn, { borderColor: theme.tokens.accent.base, backgroundColor: c.accentDim }, marked]} />
    <Pressable onPress={onPress} accessibilityRole="button" accessibilityLabel={name} accessibilityHint={detail || undefined} accessibilityState={{ selected: on }}
      style={({ pressed }) => [styles.main, pressed && styles.pressed]}>
      <View style={[styles.tile, { backgroundColor: withAlpha(color, 0.14, theme.tokens.fillSubtle) }]}><Icon name={git ? 'GitBranch' : 'Folder'} size={17} color={color} /></View>
      <View style={styles.texts}>
        <Text numberOfLines={1} style={styles.name}><SearchMatch label={name} search={search} /></Text>
        {detail ? <Text numberOfLines={1} style={styles.detail}>{detail}</Text> : null}
      </View>
    </Pressable>
    {badge}
    <Pressable onPress={onOpen} accessibilityRole="button" accessibilityLabel={m.native_create_open({ nome: name })} hitSlop={{ top: 8, bottom: 8, right: 6 }}
      style={({ pressed }) => [styles.open, { backgroundColor: theme.tokens.fillSubtle }, pressed && styles.pressed]}>
      <Text style={styles.openText}>{m.new_chat_folder_open()}</Text>
      <Icon name="ChevronRight" size={14} color={theme.tokens.text.secondary} />
    </Pressable>
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  menu: { flex: 1, minHeight: 0, paddingBottom: theme.base.space[5] },
  hidden: { display: 'none' },
  pressed: { opacity: 0.6 },
  pillRow: { flexGrow: 0, flexShrink: 0 },
  pills: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], paddingHorizontal: theme.base.space[4], paddingVertical: theme.base.space[3] },
  pillSkeletons: { flexGrow: 0 },
  pill: { height: 34, maxWidth: 220, paddingHorizontal: theme.base.space[3], borderRadius: theme.base.radius.full, borderWidth: 1, borderColor: 'transparent', alignItems: 'center', justifyContent: 'center' },
  pillText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium, color: theme.tokens.text.secondary },
  box: { flex: 1, minHeight: 0, overflow: 'hidden' },
  list: { flex: 1 },
  content: { paddingHorizontal: theme.base.space[4], paddingBottom: theme.base.space[8] },
  fade: { position: 'absolute', left: 0, right: 0, bottom: 0, height: FADE },
  card: { height: 54, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5], marginBottom: theme.base.space[1.5], paddingRight: theme.base.space[2], borderWidth: 1, borderRadius: theme.base.radius.md, borderCurve: 'continuous' },
  skeleton: { borderColor: 'transparent' },
  cardOn: { position: 'absolute', top: -1, right: -1, bottom: -1, left: -1, borderWidth: 1.5, borderRadius: theme.base.radius.md, borderCurve: 'continuous' },
  main: { flex: 1, minWidth: 0, height: '100%', flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], paddingLeft: theme.base.space[2] },
  tile: { width: 34, height: 34, borderRadius: theme.base.radius.sm, borderCurve: 'continuous', alignItems: 'center', justifyContent: 'center' },
  texts: { flex: 1, minWidth: 0 },
  name: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  detail: { fontSize: theme.base.text.xs, color: theme.tokens.text.muted },
  open: { height: 38, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[0.5], paddingHorizontal: theme.base.space[2], borderRadius: theme.base.radius.sm, borderCurve: 'continuous' },
  openText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium, color: theme.tokens.text.secondary },
  special: { marginBottom: theme.base.space[1.5] },
  state: { paddingHorizontal: theme.base.space[4], paddingVertical: theme.base.space[2] },
  none: { fontSize: theme.base.text.sm, color: theme.tokens.text.secondary },
  form: { paddingHorizontal: theme.base.space[4], paddingVertical: theme.base.space[2] },
  typed: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1] },
  typedField: { flex: 1 },
  foot: { paddingHorizontal: theme.base.space[4], paddingTop: theme.base.space[3] },
  use: { flexDirection: 'row' },
  links: { flexDirection: 'row', justifyContent: 'center', gap: theme.base.space[6] },
}));
