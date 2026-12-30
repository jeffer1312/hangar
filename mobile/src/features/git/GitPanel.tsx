import { useCallback, useEffect, useRef, useState } from 'react';
import { ActivityIndicator, Alert, BackHandler, FlatList, Platform, Pressable, ScrollView, Text, TextInput, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { basename, checkoutBranch, commitFiles, discardFile, getBranches, getChangedFiles, getCommitDiff, getFileDiff, getGitLog, getSessions, gitAction, gitCreateBranch, gitPush, relativeTime, type BranchInfo, type ChangedFile, type GitCommit, type Server, type SessionInfo } from '@hangar/core';
import { Icon, type IconName } from '../../ui/Icon';
import { MultilineInput } from '../../ui/MultilineInput';
import { SegmentedPill } from '../../ui/SegmentedPill';
import { haptic } from '../../ui/haptics';
import { BranchCard } from './BranchCard';
import { PatchLine } from './patch-line';
import { LinkButton, SolidButton } from './SolidButton';
import { useServers } from '../../stores/servers';
import * as m from '@hangar/core/src/paraglide/messages';

type LocalBranches = BranchInfo & { elsewhere?: Record<string, { path: string; main: boolean }> };
type Identity = { cwd: string; jsonl: string | null; provider: SessionInfo['provider']; headless: boolean };
type Target = { identity: Identity; branches: LocalBranches };
type Repo = Target & { files: ChangedFile[]; ahead: number | null; behind: number | null; countersError: Error | null };
type Write = <T>(call: () => Promise<T>) => Promise<T>;
const elsewhereFor = (branches: LocalBranches, branch: string) => branches.elsewhere && Object.hasOwn(branches.elsewhere, branch) ? branches.elsewhere[branch] : undefined;
const sameTarget = (a: Target, b: Target) => a.identity.cwd === b.identity.cwd && a.identity.jsonl === b.identity.jsonl && a.identity.provider === b.identity.provider && a.identity.headless === b.identity.headless && a.branches.current === b.branches.current;
const reason = (error: unknown) => error instanceof Error ? error.message : m.erro_desconhecido();
class LocalGitError extends Error {}
const failure = (error: unknown) => error instanceof Error ? error : new LocalGitError(m.erro_desconhecido());
function GitFailure({ error }: { error: Error }) {
  const detail = error instanceof LocalGitError && error.cause ? reason(error.cause) : error.message;
  const summary = error instanceof LocalGitError ? error.message : /not a git repository/i.test(detail) ? m.native_git_not_repo() : m.mobile_git_operation_failed();
  return <View>
    <Text selectable accessibilityRole="alert" style={styles.error}>{summary}</Text>
    {detail !== summary ? <Text selectable style={styles.errorDetail}>{detail}</Text> : null}
  </View>;
}
function check(result: { ok: boolean; output?: string }) {
  if (result.ok !== true) throw new Error(result.output || m.mobile_git_operation_failed());
  return result;
}
function useDeadline() {
  const pending = useRef(new Set<() => void>());
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; for (const cancel of [...pending.current]) cancel(); };
  }, []);
  return useCallback(<T,>(call: () => Promise<T>, write = false): Promise<T> => new Promise<T>((resolve, reject) => {
    if (!mounted.current) { reject(new LocalGitError(m.mobile_git_context_changed())); return; }
    let finished = false;
    const finish = (settle: () => void) => {
      if (finished) return;
      finished = true; clearTimeout(timer); pending.current.delete(cancel); settle();
    };
    const cancel = () => finish(() => reject(new LocalGitError(m.mobile_git_context_changed())));
    // O prazo solta a interface; não cancela a operação HTTP que já foi enviada.
    const timer = setTimeout(() => finish(() => reject(new LocalGitError(write ? m.mobile_git_write_timeout() : m.mobile_git_read_timeout()))), write ? 60000 : 20000);
    pending.current.add(cancel);
    try { void call().then((value) => finish(() => resolve(value)), (error) => finish(() => reject(error))); }
    catch (error) { finish(() => reject(error)); }
  }), []);
}
function GitButton({ label, icon, onPress, disabled = false }: { label: string; icon?: IconName; onPress: () => void; disabled?: boolean }) {
  return <Pressable accessibilityRole="button" accessibilityLabel={label} accessibilityState={{ disabled }} disabled={disabled} onPress={onPress} style={[styles.button, disabled && styles.disabled]}>
    {icon ? <Icon name={icon} /> : null}<Text numberOfLines={2} ellipsizeMode="tail" style={[styles.text, styles.shrink]}>{label}</Text>
  </Pressable>;
}

function fileStatus(code: string): { label: string; tone: 'success' | 'warning' | 'error' } {
  const status = code.trim();
  if (status === '??' || status.startsWith('A')) return { label: m.git_tag_novo(), tone: 'success' };
  if (status.includes('D')) return { label: m.mobile_git_tag_deleted(), tone: 'error' };
  if (status.startsWith('R')) return { label: m.mobile_git_tag_renamed(), tone: 'warning' };
  if (status.includes('U')) return { label: m.git_tag_conflito(), tone: 'error' };
  return { label: m.mobile_git_tag_changed(), tone: 'warning' };
}

function GitDiff({ server, name, target, kind, revision }: { server: Server; name: string; target: string; kind: 'file' | 'commit'; revision: number }) {
  const deadline = useDeadline();
  const [content, setContent] = useState<{ diff: string; truncated: boolean } | null>(null);
  const [error, setError] = useState<Error | null>(null);
  useEffect(() => {
    let active = true;
    setContent(null); setError(null);
    const read = deadline<{ diff: string; truncated: boolean }>(() => kind === 'file' ? getFileDiff(name, target, server) : getCommitDiff(name, target, server));
    void read.then((value) => { if (active) setContent(value); }, (error) => { if (active) setError(failure(error)); });
    return () => { active = false; };
  }, [server, name, target, kind, revision, deadline]);
  return <View style={styles.diff}>
    <Text selectable numberOfLines={2} ellipsizeMode="middle" style={[styles.meta, styles.shrink]}>{target}</Text>
    {error ? <ScrollView style={styles.output} nestedScrollEnabled><GitFailure error={error} /></ScrollView>
      : !content ? <Text style={styles.meta}>{m.native_git_diff_loading()}</Text>
      : <>
        {content.truncated ? <Text style={styles.meta}>{m.git_diff_cortado()}</Text> : null}
        <FlatList data={content.diff ? content.diff.split('\n') : []} keyExtractor={(_, index) => String(index)}
          ListEmptyComponent={<Text style={styles.meta}>{m.native_git_diff_empty()}</Text>}
          renderItem={({ item }) => <PatchLine line={item} />} />
      </>}
  </View>;
}

function GitHistory({ server, name, revision }: { server: Server; name: string; revision: number }) {
  const deadline = useDeadline();
  const [commits, setCommits] = useState<GitCommit[]>([]);
  const [limit, setLimit] = useState(30);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<Error | null>(null);
  const [selected, setSelected] = useState<GitCommit | null>(null);
  const pending = useRef(false);
  useEffect(() => {
    let active = true;
    pending.current = true; setLoading(true); setError(null);
    void deadline(() => getGitLog(name, undefined, limit, server)).then((value) => {
      if (active) setCommits(value.commits);
    }, (error) => { if (active) setError(failure(error)); }).finally(() => {
      if (active) { pending.current = false; setLoading(false); }
    });
    return () => { active = false; };
  }, [server, name, limit, revision, deadline]);
  return <View style={styles.root}>
    {loading ? <Text style={styles.meta}>{m.native_git_loading()}</Text> : null}
    {error ? <ScrollView style={styles.output} nestedScrollEnabled><GitFailure error={error} /></ScrollView> : null}
    {selected ? <>
      <GitButton label={m.native_git_commit_close()} icon="X" onPress={() => setSelected(null)} />
      <ScrollView style={styles.output} contentContainerStyle={styles.commitContent} nestedScrollEnabled>
        <Text selectable style={styles.text}>{selected.subject || m.native_git_no_subject()}</Text>
        <Text selectable style={styles.meta}>{[selected.short, selected.author, relativeTime(selected.ts), selected.refs].filter(Boolean).join(' · ')}</Text>
        {selected.body ? <Text selectable style={styles.meta}>{selected.body}</Text> : null}
      </ScrollView>
      <GitDiff key={selected.hash} server={server} name={name} target={selected.hash} kind="commit" revision={revision} />
    </> : <>
      <FlatList style={styles.list} data={commits} keyExtractor={(item) => item.hash}
        ListEmptyComponent={!loading && !error ? <Text style={styles.meta}>{m.native_git_no_commits()}</Text> : null}
        renderItem={({ item, index }) => <Pressable accessibilityRole="button" accessibilityLabel={m.git_titulo_commit({ short: item.short, subject: item.subject || m.native_git_no_subject() })} accessibilityValue={item.local ? { text: m.native_git_commit_local() } : undefined}
          onPress={() => { haptic.selection(); setSelected(item); }} style={({ pressed }) => [styles.commitRow, pressed && styles.pressed]}>
          {index ? <View style={styles.hairline} /> : null}
          <View style={[styles.dot, item.local && styles.dotLocal]} />
          <View style={styles.grow}>
            <Text numberOfLines={2} style={styles.text}>{item.subject || m.native_git_no_subject()}</Text>
            <Text numberOfLines={1} style={styles.sub}>{item.short} · {relativeTime(item.ts)}</Text>
          </View>
          {item.local ? <Text style={styles.tag}>{m.native_git_commit_local()}</Text> : null}
        </Pressable>} />
      {commits.length >= limit ? <GitButton label={m.native_git_more()} disabled={loading || !!error} onPress={() => {
        if (pending.current) return;
        pending.current = true; setLimit((value) => value * 2);
      }} /> : null}
    </>}
  </View>;
}

type MenuItem = { label: string; icon: IconName; disabled: boolean; run: () => void };
// Dentro do painel, e não num Modal preso ao botão: na folha do iPhone a posição medida é a da folha, não a da janela.
function GitMenuCard({ items, onClose }: { items: MenuItem[]; onClose: () => void }) {
  useEffect(() => {
    const back = BackHandler.addEventListener('hardwareBackPress', () => { onClose(); return true; });
    return () => back.remove();
  }, [onClose]);
  return <>
    <Pressable accessibilityRole="button" accessibilityLabel={m.native_close()} onPress={onClose} style={styles.menuBackdrop} />
    <View accessibilityViewIsModal onAccessibilityEscape={onClose} style={styles.menuCard}>
      {items.map((item) => <Pressable key={item.icon} accessibilityRole="button" accessibilityLabel={item.label} accessibilityState={{ disabled: item.disabled }} disabled={item.disabled}
        onPress={() => { onClose(); item.run(); }} style={({ pressed }) => [styles.menuRow, pressed && styles.pressed, item.disabled && styles.disabled]}>
        <Icon name={item.icon} size={18} /><Text style={styles.text}>{item.label}</Text>
      </Pressable>)}
    </View>
  </>;
}

type GitTab = 'changes' | 'history' | 'branches';
type GitMenu = { open: boolean; onClose: () => void };
export function GitPanel({ server, name, initialTab = 'changes', menu }: { server: Server; name: string; initialTab?: GitTab; menu?: GitMenu }) {
  const deadline = useDeadline();
  const { theme } = useUnistyles();
  const alive = useRef(true);
  const generation = useRef(0);
  const [repo, setRepo] = useState<Repo | null>(null);
  const [loading, setLoading] = useState(true);
  const [readError, setReadError] = useState<Error | null>(null);
  const [selection, setSelection] = useState<Record<string, boolean>>({});
  const [message, setMessage] = useState('');
  const [busy, setBusy] = useState(false);
  const [operationError, setOperationError] = useState<Error | null>(null);
  const [result, setResult] = useState('');
  const [tab, setTab] = useState<GitTab>(initialTab);
  const [branchFilter, setBranchFilter] = useState('');
  const [filePath, setFilePath] = useState<string | null>(null);
  const [revision, setRevision] = useState(0);
  const operation = useRef<{ started: boolean } | null>(null);
  const current = () => {
    const state = useServers.getState();
    const saved = state.servers.find((s) => s.id === server.id);
    return alive.current && state.ready && !!saved && !saved.removed && !saved.invite && !saved.inviteEnded && saved.baseUrl === server.baseUrl && saved.token === server.token;
  };
  const readTarget = useCallback(async (): Promise<Target> => {
    const [sessions, branches] = await Promise.all([deadline(() => getSessions(server)), deadline(() => getBranches(name, server))]);
    const session = sessions.find((item) => item.name === name);
    const cwd = session?.git_cwd ?? session?.cwd;
    if (!session || !cwd || session.worktree_gone) throw new LocalGitError(m.mobile_git_context_changed());
    return { identity: { cwd, jsonl: session.jsonl ?? null, provider: session.provider, headless: session.headless ?? false }, branches };
  }, [name, server, deadline]);
  const reload = useCallback(async () => {
    const turn = ++generation.current;
    setLoading(true); setReadError(null); setRevision((value) => value + 1);
    try {
      const target = await readTarget();
      // Os contadores à frente e atrás são só informação: a falha deles não segura arquivos, commit nem branches.
      const [files, log] = await Promise.all([deadline(() => getChangedFiles(name, server)),
        deadline(() => getGitLog(name, undefined, 1, server)).then(({ ahead, behind }) => ({ ahead, behind, countersError: null }),
          (error) => ({ ahead: null, behind: null, countersError: failure(error) }))]);
      const confirmed = await readTarget();
      if (!alive.current || turn !== generation.current) return;
      if (!sameTarget(target, confirmed)) throw new LocalGitError(m.mobile_git_context_changed());
      setRepo({ ...target, files: files.files, ...log });
      setFilePath((path) => files.files.some((file) => file.path === path) ? path : null);
      setSelection((previous) => Object.fromEntries(files.files.map((file) => [file.path, Object.hasOwn(previous, file.path) ? previous[file.path] : true])));
    } catch (error) {
      if (alive.current && turn === generation.current) setReadError(failure(error));
    } finally {
      if (alive.current && turn === generation.current) setLoading(false);
    }
  }, [name, server, readTarget, deadline]);
  useEffect(() => {
    alive.current = true;
    void reload();
    return () => { alive.current = false; generation.current++; operation.current = null; };
  }, [reload]);
  const request = (work: (write: Write) => Promise<string>, confirmation?: { title: string; body: string; destructive?: boolean }, notify = true) => {
    if (!current() || operation.current || loading || readError || !repo) return;
    const ticket = { started: false };
    operation.current = ticket; setBusy(true);
    const cancel = () => {
      if (!alive.current || operation.current !== ticket || ticket.started) return;
      operation.current = null; setBusy(false);
    };
    const run = async () => {
      if (!current() || operation.current !== ticket || ticket.started) return;
      ticket.started = true; generation.current++;
      setOperationError(null); setResult('');
      try {
        const write: Write = async (call) => {
          const target = await readTarget();
          if (!current() || operation.current !== ticket || !sameTarget(repo, target)) throw new LocalGitError(m.mobile_git_context_changed());
          return deadline(call, true);
        };
        const output = await work(write);
        if (current()) { setResult(output); if (notify) haptic.success(); }
      } catch (error) {
        if (current()) { setOperationError(failure(error)); if (notify) haptic.error(); }
      } finally {
        // Uma escrita recusada ainda pode ter alterado o stage ou criado uma branch.
        if (current()) await reload();
        if (alive.current && operation.current === ticket) { operation.current = null; setBusy(false); }
      }
    };
    if (confirmation) Alert.alert(confirmation.title, confirmation.body, [
      { text: m.comum_cancelar(), style: 'cancel', onPress: cancel },
      { text: m.comum_confirmar(), style: confirmation.destructive ? 'destructive' : 'default', onPress: () => { void run(); } },
    ], { cancelable: true, onDismiss: cancel });
    else void run();
  };
  const isSelected = (path: string) => Object.hasOwn(selection, path) && selection[path] === true;
  const selectedPaths = repo?.files.filter((file) => isSelected(file.path)).map((file) => file.path) ?? [];
  const publishConfirmation = () => ({ title: m.mobile_git_publish_title(), body: m.mobile_git_publish_body() });
  const sync = (action: 'fetch' | 'pull' | 'status') => request(async (write) => {
    const response = check(await write(() => gitAction(name, action, server)));
    return response.output || (action === 'fetch' ? m.mobile_git_fetched() : action === 'pull' ? m.mobile_git_pulled() : m.mobile_git_status());
  }, undefined, action !== 'status');
  const send = () => request(async (write) => { check(await write(() => gitPush(name, server))); return m.mobile_git_sent(); }, publishConfirmation());
  const commit = (publish: boolean) => {
    const text = message.trim();
    if (!text || !selectedPaths.length) return;
    request(async (write) => {
      check(await write(() => commitFiles(name, text, selectedPaths, undefined, server)));
      if (current()) setMessage('');
      if (publish && current()) {
        try { check(await write(() => gitPush(name, server))); }
        catch (error) { throw new LocalGitError(m.mobile_git_send_failed(), { cause: error }); }
        return `${m.native_git_committed()} ${m.mobile_git_sent()}`;
      }
      return m.native_git_committed();
    }, publish ? publishConfirmation() : undefined);
  };
  const branchProblem = (branches: LocalBranches, files: ChangedFile[], branch?: string) => {
    if (branches.dirty || files.length) return m.mobile_git_branch_dirty();
    const elsewhere = branch ? elsewhereFor(branches, branch) : undefined;
    return elsewhere ? `${m.native_git_elsewhere_title({ branch: branch! })}\n${m.native_git_elsewhere_body({ branch: branch! })}\n${elsewhere.path}` : '';
  };
  const changeBranch = (branch: string, create: boolean) => {
    if (!repo || !branch || operation.current) return;
    const problem = branchProblem(repo.branches, repo.files, create ? undefined : branch);
    if (problem) { setOperationError(new LocalGitError(problem)); haptic.error(); return; }
    request(async (write) => {
      const [freshBranches, freshFiles] = await Promise.all([deadline(() => getBranches(name, server)), deadline(() => getChangedFiles(name, server))]);
      if (!current()) return '';
      const problem = branchProblem(freshBranches, freshFiles.files, create ? undefined : branch);
      if (problem) throw new LocalGitError(problem);
      if (create) {
        check(await write(() => gitCreateBranch(name, { name: branch, switch_after: true }, server)));
        if (current()) setBranchFilter('');
        return m.native_git_branch_created({ n: branch });
      }
      const response = await write(() => checkoutBranch(name, branch, server));
      if ((response as { ok?: boolean }).ok === false) throw new Error(response.output || m.mobile_git_operation_failed());
      return response.output || branch;
    }, { title: m.mobile_git_checkout_title({ branch }), body: m.mobile_git_branch_body() });
  };
  const unavailable = busy || loading || !!readError || !repo;
  const commitDisabled = unavailable || !message.trim() || !selectedPaths.length;
  const pickTab = (next: GitTab) => { if (tab !== next) { haptic.selection(); setTab(next); } };
  const typed = branchFilter.trim();
  const matches = (branch: string) => branch.toLowerCase().includes(typed.toLowerCase());
  const branchRows = (list: string[], remote: boolean) => list.map((branch, index) => ({ branch, remote, first: index === 0, last: index === list.length - 1 }));
  const branches = repo?.branches;
  const locals = branches?.branches.filter(matches).sort((a, b) => Number(b === branches.current) - Number(a === branches.current)) ?? [];
  const creatable = !!typed && !branches?.branches.includes(typed) && !branches?.remotes?.includes(typed);
  const everyPicked = !!repo && selectedPaths.length === repo.files.length;
  const menuItems: MenuItem[] = [
    { label: m.mobile_git_fetch(), icon: 'CloudDownload', disabled: unavailable, run: () => sync('fetch') },
    { label: m.mobile_git_pull(), icon: 'ArrowDown', disabled: unavailable, run: () => sync('pull') },
    { label: m.mobile_git_status(), icon: 'Info', disabled: unavailable, run: () => sync('status') },
    { label: m.native_git_reload(), icon: 'RefreshCw', disabled: busy, run: () => { void reload(); } },
  ];
  return <View style={styles.panel}>
    {repo ? <BranchCard branch={repo.branches.current} ahead={repo.ahead} behind={repo.behind} busy={busy || loading} disabled={unavailable}
      onBranches={() => pickTab('branches')} onPull={() => sync('pull')} onSend={send} onFetch={() => sync('fetch')} /> : null}
    {repo?.countersError && !readError ? <Text selectable accessibilityRole="alert" style={styles.meta}>{m.mobile_git_counters_error({ error: repo.countersError.message })}</Text> : null}
    <SegmentedPill role="tab" tone="neutral" onPick={(id) => pickTab(id as GitTab)} items={[
      { id: 'changes', label: m.native_git_changes(), count: repo?.files.length || undefined, selected: tab === 'changes' },
      { id: 'history', label: m.native_git_history(), selected: tab === 'history' },
      { id: 'branches', label: m.git_aba_branches(), selected: tab === 'branches' },
    ]} />
    {loading && !repo ? <View style={styles.bar}><ActivityIndicator color={theme.tokens.text.muted} /><Text style={styles.text}>{m.native_git_loading()}</Text></View> : null}
    {readError || operationError || result ? <ScrollView style={styles.output} nestedScrollEnabled>
      {readError ? <GitFailure error={readError} /> : null}
      {operationError ? <GitFailure error={operationError} /> : null}
      {result ? <Text selectable style={styles.meta}>{result}</Text> : null}
    </ScrollView> : null}
    {readError ? <SolidButton icon="RefreshCw" label={m.native_git_reload()} disabled={busy} onPress={() => void reload()} /> : null}
    {repo && !readError && tab === 'history' ? <GitHistory server={server} name={name} revision={revision} /> : null}
    {repo && !readError && tab === 'branches' ? <>
      {repo.files.length ? <Text style={styles.warning}>{repo.files.length === 1 ? m.mobile_git_dirty_one() : m.mobile_git_dirty_n({ n: repo.files.length })}</Text> : null}
      <View style={styles.search}>
        <Icon name="Search" size={16} color={theme.tokens.text.muted} />
        <TextInput accessibilityLabel={m.mobile_git_branch_find()} placeholder={m.mobile_git_branch_find()} placeholderTextColor={theme.tokens.text.muted} value={branchFilter} onChangeText={setBranchFilter}
          editable={!busy} autoCapitalize="none" autoCorrect={false} style={styles.searchInput} />
      </View>
      {creatable ? <SolidButton icon="Plus" label={m.native_git_branch_create({ n: typed })} disabled={unavailable} onPress={() => changeBranch(typed, true)} /> : null}
      <FlatList style={styles.root} data={[...branchRows(locals, false), ...branchRows((repo.branches.remotes ?? []).filter(matches), true)]}
        keyExtractor={(item) => `${item.remote}:${item.branch}`} keyboardShouldPersistTaps="handled" keyboardDismissMode="on-drag"
        ListEmptyComponent={<Text style={styles.meta}>{m.native_git_no_branch()}</Text>}
        renderItem={({ item }) => {
          const selected = item.branch === repo.branches.current;
          const elsewhere = elsewhereFor(repo.branches, item.branch);
          const note = selected ? m.native_git_current() : item.remote ? m.mobile_git_remote_hint() : elsewhere ? m.mobile_git_elsewhere({ pasta: basename(elsewhere.path) }) : '';
          return <>
            {item.remote && item.first ? <Text accessibilityRole="header" style={styles.section}>{m.mobile_git_only_remote()}</Text> : null}
            <Pressable accessibilityRole="button" accessibilityLabel={item.branch} accessibilityHint={note || undefined} accessibilityState={{ disabled: unavailable || selected, selected }} disabled={unavailable || selected}
              onPress={() => changeBranch(item.branch, false)}
              style={({ pressed }) => [styles.branchRow, item.first && styles.first, item.last && styles.last, selected && styles.currentRow, pressed && styles.branchPressed, unavailable && !selected && styles.disabled]}>
              {item.first ? null : <View style={styles.hairline} />}
              <Icon name="GitBranch" size={16} color={selected ? theme.tokens.accent.base : theme.tokens.text.muted} />
              <View style={styles.grow}>
                <Text numberOfLines={1} ellipsizeMode="middle" style={[styles.text, styles.shrink, styles.filename]}>{item.branch}</Text>
                {note ? <Text numberOfLines={1} ellipsizeMode="middle" style={[styles.sub, styles.shrink]}>{note}</Text> : null}
              </View>
              {selected ? <Icon name="Check" size={18} color={theme.tokens.accent.base} /> : null}
            </Pressable>
          </>;
        }} />
    </> : null}
    {repo && !readError && tab === 'changes' ? filePath ? <>
      <View style={styles.bar}>
        <GitButton label={m.arq_aba()} icon="ChevronLeft" onPress={() => setFilePath(null)} />
        <GitButton label={m.native_git_discard_hint()} icon="Trash2" disabled={unavailable} onPress={() => request(async (write) => {
          check(await write(() => discardFile(name, filePath, server)));
          return m.native_git_discarded({ path: filePath });
        }, { title: m.native_git_discard_title({ path: filePath }), body: m.native_git_discard_body({ path: filePath }), destructive: true })} />
      </View>
      <GitDiff server={server} name={name} target={filePath} kind="file" revision={revision} />
    </> : !repo.files.length ? <View style={styles.empty}>
      <View style={styles.emptyMark}><Icon name="Check" size={28} color={theme.tokens.status.success} /></View>
      <Text style={styles.emptyTitle}>{m.mobile_git_empty_title()}</Text>
      <Text style={styles.emptyBody}>{m.mobile_git_empty_body()}</Text>
    </View> : <>
      <View style={styles.pickBar}>
        <Text style={[styles.sub, styles.grow]}>{m.mobile_git_picked({ n: selectedPaths.length, total: repo.files.length })}</Text>
        <LinkButton disabled={busy} label={everyPicked ? m.mobile_git_select_none() : m.mobile_git_select_all()}
          onPress={() => { haptic.selection(); setSelection(Object.fromEntries(repo.files.map((file) => [file.path, !everyPicked]))); }} />
      </View>
      <View style={styles.root}>
      <FlatList style={styles.list} data={repo.files} keyExtractor={(file) => file.path} extraData={selection}
        renderItem={({ item, index }) => {
          const path = item.path.replace(/\/+$/, '');
          const directory = path.slice(0, path.lastIndexOf('/') + 1);
          const status = fileStatus(item.code);
          const picked = isSelected(item.path);
          const added = item.added === null ? '' : `+${item.added}`;
          const removed = item.removed === null ? '' : `−${item.removed}`;
          return <View style={styles.fileRow}>
            {index ? <View style={styles.hairline} /> : null}
            <Pressable disabled={busy} accessibilityRole="checkbox" accessibilityLabel={m.native_git_include({ path: item.path })} accessibilityState={{ checked: picked }}
              onPress={() => { haptic.selection(); setSelection((previous) => ({ ...previous, [item.path]: !(Object.hasOwn(previous, item.path) && previous[item.path]) })); }} style={styles.checkbox}>
              <View style={[styles.box, picked && styles.boxOn]}>{picked ? <Icon name="Check" size={13} color={theme.ink.onAction} /> : null}</View>
            </Pressable>
            <Pressable accessibilityRole="button" accessibilityLabel={item.path} accessibilityHint={m.git_ver_diff()} accessibilityValue={{ text: [status.label, added, removed].filter(Boolean).join(', ') }}
              onPress={() => { if (filePath !== item.path) { haptic.selection(); setFilePath(item.path); } }} style={({ pressed }) => [styles.fileEntry, styles.grow, pressed && styles.pressed]}>
              <View style={styles.grow}>
                <Text numberOfLines={1} ellipsizeMode="tail" style={[styles.text, styles.shrink, styles.filename]}>{basename(item.path)}</Text>
                {directory ? <Text numberOfLines={1} ellipsizeMode="middle" style={[styles.sub, styles.shrink]}>{directory}</Text> : null}
              </View>
              <View style={styles.fileStats}>
                <Text numberOfLines={1} ellipsizeMode="tail" style={[styles.status, { color: theme.tokens.status[status.tone] }]}>{status.label}</Text>
                <Text><Text style={styles.add}>{added}</Text> <Text style={styles.remove}>{removed}</Text></Text>
              </View>
              <Icon name="ChevronRight" size={15} color={theme.tokens.text.muted} />
            </Pressable>
          </View>;
        }} />
      </View>
      <View style={styles.composer}>
        <MultilineInput accessibilityLabel={m.native_git_message()} placeholder={m.mobile_git_message()} value={message} onChangeText={setMessage} editable={!busy} maxHeight={100} style={styles.input} />
        <View style={styles.actions}>
          <SolidButton label={m.mobile_git_commit_only()} disabled={commitDisabled} onPress={() => commit(false)} />
          <SolidButton grow primary label={m.mobile_git_commit_send()} disabled={commitDisabled} onPress={() => commit(true)} />
        </View>
      </View>
    </> : null}
    {menu?.open ? <GitMenuCard items={menuItems} onClose={menu.onClose} /> : null}
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  root: { flex: 1, minHeight: 0, minWidth: 0 },
  panel: { flex: 1, minHeight: 0, minWidth: 0, gap: theme.base.space[3], paddingHorizontal: theme.base.space[3] },
  output: { maxHeight: 144, flexGrow: 0, flexShrink: 1 },
  diff: { flex: 2, minHeight: 100 },
  disabled: { opacity: 0.5 },
  pressed: { backgroundColor: theme.tokens.fillSubtle },
  list: { flexGrow: 0, flexShrink: 1, borderRadius: theme.base.radius.lg, borderCurve: 'continuous', backgroundColor: theme.tokens.fillSubtle },
  hairline: { position: 'absolute', top: 0, right: 0, left: 48, height: 1, backgroundColor: theme.tokens.border.subtle },
  composer: { gap: theme.base.space[2], paddingBottom: theme.base.space[2] },
  actions: { flexDirection: 'row', gap: theme.base.space[2] },
  input: { minHeight: 44, paddingHorizontal: theme.base.space[4], borderRadius: theme.base.radius.lg, borderCurve: 'continuous', backgroundColor: theme.tokens.fillSubtle },
  bar: { flexDirection: 'row', alignItems: 'center', flexWrap: 'wrap', gap: theme.base.space[2] },
  pickBar: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], paddingLeft: theme.base.space[2] },
  menuBackdrop: { position: 'absolute', top: 0, right: 0, bottom: 0, left: 0 },
  menuCard: { position: 'absolute', top: 0, right: theme.base.space[3], minWidth: 220, maxWidth: '90%', padding: theme.base.space[1], borderRadius: theme.base.radius.lg, borderCurve: 'continuous', borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: theme.tokens.bg.elevated, boxShadow: '0 8px 28px rgba(0,0,0,0.3)' },
  menuRow: { minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], paddingHorizontal: theme.base.space[3], borderRadius: theme.base.radius.md, borderCurve: 'continuous' },
  commitContent: { paddingHorizontal: theme.base.space[3] },
  commitRow: { minHeight: 56, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], paddingHorizontal: theme.base.space[4], paddingVertical: theme.base.space[2] },
  dot: { width: 10, height: 10, borderRadius: theme.base.radius.full, backgroundColor: theme.tokens.text.muted },
  dotLocal: { borderWidth: 2, borderColor: theme.tokens.accent.base, backgroundColor: 'transparent' },
  tag: { overflow: 'hidden', paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[1], borderRadius: theme.base.radius.md, fontSize: theme.base.text.xxs, color: theme.tokens.accent.base, backgroundColor: theme.tokens.accent.dim },
  warning: { paddingHorizontal: theme.base.space[4], paddingVertical: theme.base.space[3], borderRadius: theme.base.radius.lg, overflow: 'hidden', fontSize: theme.base.text.xs, color: theme.tokens.pill.input.fg, backgroundColor: theme.tokens.pill.input.bg },
  search: { minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], paddingHorizontal: theme.base.space[4], borderRadius: theme.base.radius.full, backgroundColor: theme.tokens.fillSubtle },
  searchInput: { flex: 1, minHeight: 44, padding: 0, fontSize: theme.base.text.sm, color: theme.tokens.text.primary },
  section: { paddingHorizontal: theme.base.space[2], paddingTop: theme.base.space[4], paddingBottom: theme.base.space[2], fontSize: theme.base.text.xs, color: theme.tokens.text.secondary },
  branchRow: { minWidth: 0, minHeight: 56, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[4], paddingHorizontal: theme.base.space[4], paddingVertical: theme.base.space[2], backgroundColor: theme.tokens.fillSubtle },
  first: { borderTopLeftRadius: theme.base.radius.lg, borderTopRightRadius: theme.base.radius.lg },
  last: { borderBottomLeftRadius: theme.base.radius.lg, borderBottomRightRadius: theme.base.radius.lg },
  branchPressed: { backgroundColor: theme.tokens.bg.hover },
  currentRow: { backgroundColor: theme.tokens.accent.dim },
  empty: { flex: 1, alignItems: 'center', justifyContent: 'center', gap: theme.base.space[2], padding: theme.base.space[6] },
  emptyMark: { width: 60, height: 60, alignItems: 'center', justifyContent: 'center', borderRadius: theme.base.radius.full, backgroundColor: theme.tokens.pill.idle.bg },
  emptyTitle: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  emptyBody: { fontSize: theme.base.text.sm, textAlign: 'center', color: theme.tokens.text.secondary },
  fileRow: { minHeight: 56, flexDirection: 'row', alignItems: 'center' },
  fileEntry: { minHeight: 56, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], paddingRight: theme.base.space[3], paddingVertical: theme.base.space[2] },
  button: { minHeight: 44, padding: theme.base.space[2], flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1] },
  grow: { flex: 1, minWidth: 0, flexShrink: 1 },
  shrink: { minWidth: 0, flexShrink: 1 },
  checkbox: { minWidth: 44, minHeight: 56, paddingLeft: theme.base.space[2], alignItems: 'center', justifyContent: 'center' },
  box: { width: 22, height: 22, alignItems: 'center', justifyContent: 'center', borderRadius: theme.base.radius.full, borderWidth: 1.5, borderColor: theme.tokens.border.strong },
  boxOn: { borderColor: theme.tokens.accent.press, backgroundColor: theme.tokens.accent.press },
  filename: { fontWeight: theme.base.weight.semibold },
  fileStats: { maxWidth: '40%', flexShrink: 1, alignItems: 'flex-end' },
  status: { fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.semibold },
  text: { color: theme.tokens.text.primary, fontSize: theme.base.text.sm },
  sub: { color: theme.tokens.text.secondary, fontSize: theme.base.text.xs },
  meta: { color: theme.tokens.text.secondary, fontSize: theme.base.text.xs, padding: theme.base.space[1] },
  error: { color: theme.tokens.status.error, fontSize: theme.base.text.sm, padding: theme.base.space[3] },
  errorDetail: { color: theme.tokens.text.secondary, fontSize: theme.base.text.xs, paddingHorizontal: theme.base.space[3], paddingBottom: theme.base.space[3] },
  add: { color: theme.tokens.status.success, fontSize: theme.base.text.xs },
  remove: { color: theme.tokens.status.error, fontSize: theme.base.text.xs },
}));
