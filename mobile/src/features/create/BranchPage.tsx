import { useMemo, useState } from 'react';
import { Text, View } from 'react-native';
import { LegendList } from '@legendapp/list/react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { basename, branchChoices, type BranchChoice, type FolderBranches } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { haptic } from '../../ui/haptics';
import { Icon, type IconName } from '../../ui/Icon';
import { ChoiceSearch, PageHead, PickRow, SearchMatch } from './ChoiceParts';

const ICON: Record<BranchChoice['kind'], IconName> = { main: 'Shield', current: 'Folder', local: 'GitBranch', remote: 'Cloud' };

/** `updated`: o remoto foi lido nesta abertura, então a principal é a de agora. */
function branchHint({ kind, behind, elsewhere }: BranchChoice, updated: boolean): string {
  return [
    kind === 'main' ? (updated ? m.new_chat_base_main_fresh() : m.new_chat_base_main()) : kind === 'current' ? m.new_chat_base_current() : kind === 'remote' ? m.new_chat_base_remote() : '',
    elsewhere && kind !== 'current' ? m.new_chat_base_elsewhere({ pasta: basename(elsewhere) }) : '',
    behind ? m.native_folder_git_behind({ n: behind }) : '',
  ].filter(Boolean).join(' · ');
}

export function BranchRow({ choice, on, updated = false, search = '', onPress }: { choice: BranchChoice; on: boolean; updated?: boolean; search?: string; onPress: () => void }) {
  const { theme } = useUnistyles();
  return <PickRow label={choice.label} title={<SearchMatch label={choice.label} search={search} />} hint={branchHint(choice, updated)} on={on} onPress={onPress}
    leading={<View style={styles.tile}><Icon name={ICON[choice.kind]} size={17} color={theme.tokens.text.secondary} /></View>} />;
}

type Row = { key: string; head: string; choice?: undefined } | { key: string; head?: undefined; choice: BranchChoice };

/** "Começar de qual branch?": as sugeridas em cima, todas as outras embaixo, com a busca parada no topo. */
export function BranchPage({ info, base, updated, onPick, onBack }: { info: FolderBranches; base: string; updated: boolean; onPick: (base: string) => void; onBack: () => void }) {
  const [query, setQuery] = useState('');
  const search = query.trim();
  const rows = useMemo<Row[]>(() => {
    const { suggested, rest } = branchChoices(info, search);
    const group = (key: string, head: string, list: BranchChoice[]): Row[] =>
      list.length ? [{ key, head }, ...list.map((choice) => ({ key: `${choice.kind}:${choice.name}`, choice }))] : [];
    return search ? group('found', rest.length === 1 ? m.new_chat_base_found_one() : m.new_chat_base_found({ n: rest.length }), rest)
      : [...group('suggested', m.new_chat_base_suggested(), suggested), ...group('all', m.new_chat_base_all(), rest)];
  }, [info, search]);
  return <View style={styles.page}>
    <PageHead title={m.new_chat_base_title()} onBack={onBack} />
    <ChoiceSearch label={m.native_git_branch_search()} value={query} onChange={setQuery} />
    {rows.length ? <LegendList style={styles.list} contentContainerStyle={styles.content} data={rows} keyExtractor={(row) => row.key} extraData={`${base}|${updated}|${search}`}
      renderItem={({ item: { head, choice } }) => choice
        ? <BranchRow choice={choice} on={choice.name === base} updated={updated} search={search} onPress={() => { haptic.selection(); onPick(choice.name); }} />
        : <Text accessibilityRole="header" style={styles.head}>{head}</Text>}
      estimatedItemSize={58} recycleItems={false} nestedScrollEnabled keyboardShouldPersistTaps="handled" keyboardDismissMode="on-drag" />
      : <Text accessibilityLiveRegion="polite" style={styles.none}>{m.native_git_no_branch()}</Text>}
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  page: { flex: 1, minHeight: 0 },
  list: { flex: 1, minHeight: 0 },
  content: { paddingHorizontal: theme.base.space[3], paddingBottom: theme.base.space[6] },
  head: { paddingHorizontal: theme.base.space[2], paddingTop: theme.base.space[4], paddingBottom: theme.base.space[1.5], fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.muted },
  tile: { width: 36, height: 36, borderRadius: theme.base.radius.sm, borderCurve: 'continuous', alignItems: 'center', justifyContent: 'center', backgroundColor: theme.tokens.fillSubtle },
  none: { paddingHorizontal: theme.base.space[5], paddingTop: theme.base.space[4], fontSize: theme.base.text.sm, color: theme.tokens.text.secondary },
}));
