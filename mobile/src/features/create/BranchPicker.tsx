import { useCallback, useEffect, useRef, useState, type ReactNode } from 'react';
import { Keyboard, Pressable, ScrollView, Text, TextInput, View } from 'react-native';
import Animated, { FadeIn, FadeInLeft, FadeInRight, useReducedMotion } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import {
  basename, commitsLeftOut, folderGitActionForServer, freshBase, getFolderBranchesForServer, getFolderGitForServer, getWorktreesForServer, pickFolderRoot,
  sanitizeSessionName, worktreeAgeDays, worktreeIsAgent, worktreeTitle, worktreeStaleDays,
  type FolderBranches, type FolderGit, type Server, type WorktreeChoice, type WorktreeRepo, type WorktreeStatus,
} from '@hangar/core';
import { Icon } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { useSettingsColors } from '../config/colors';
import { MainButton } from '../mainMachine/Buttons';
import { BranchPage } from './BranchPage';
import { ChoiceCard, ChoiceCards, ChoiceIcon, ChoiceScroll, ChoiceSearch, ChoiceTitle, choiceText, LinkButton, PageHead, PickRow, useChoiceShape } from './ChoiceParts';
import { WhereStage, type WherePlace } from './ChoiceStage';
import { FolderBranchMenu } from './FolderBranchMenu';
import { FolderGitCard } from './FolderGitCard';
import { samePath } from './folderGroups';
import * as m from '@hangar/core/src/paraglide/messages';

type Props = { server: Server;
               /** A pasta cujo git se lê: com uma worktree escolhida, o repositório principal, porque ela fica fora das raízes liberadas. */
               cwd: string;
               /** A worktree escolhida, onde a sessão vai abrir. */
               worktreePath?: string;
               provider: string; sessionName: string; value: WorktreeChoice | null;
               onChange: (v: WorktreeChoice | null) => void;
               /** A base que a pessoa escolheu: o fetch só leva à remota a base que ninguém escolheu. */
               basePicked: { current: string | null };
               /** A pessoa escolheu algo aqui; o que a tela publica sozinha ao carregar não conta. */
               onTouched?: () => void;
               /** Abrir a sessão noutra pasta: uma worktree que já existe, ou de volta à principal. */
               onPickFolder: (path: string, repo?: string) => void;
               /** Branch nova com o nome de uma já aberta: o servidor recusaria, a criação fica travada. */
               onTakenChange?: (taken: boolean) => void;
               /** A principal do remoto, para quem mostra a base fora daqui dizê-la sem o remoto. */
               onMainBase?: (mainBase: string | null) => void;
               onDone: () => void };
type Page = 'main' | 'base' | 'existing' | 'git';
type Worktrees = { repo: string; list: WorktreeStatus[] } | null;

// Pasta fora de repositório não é falha: só não há o que escolher (mesma regra do web, `isNotRepo`).
const isNotRepo = (e: unknown) => {
  const status = (e as { status?: number } | null)?.status;
  return status === 404 || (status === 409 && e instanceof Error && e.message.includes('not a git repository'));
};
// A API prefixa o status HTTP ("409: ..."); na tela vale só o texto da recusa.
const reason = (e: unknown) => (e instanceof Error ? e.message.replace(/^\d{3}: /, '') : String(e));
const inside = (root: string, path: string) => pickFolderRoot([{ path: root }], path) !== null;

function worktreeHint(w: WorktreeStatus, now: number): string {
  if (w.sessions[0]) return m.worktree_menu_em_uso({ nome: w.sessions[0] });
  const days = worktreeAgeDays(w, now);
  const stale = worktreeStaleDays(w, now);
  if (stale != null) return m.worktree_parada_dias({ n: stale });
  return days ? m.worktree_dias_atras({ n: days }) : '';
}

/** A base como a tela a diz: a principal do remoto sem o remoto. */
export const baseLabel = (base: string, mainBase: string | null | undefined) => (base && base === mainBase ? base.slice(base.indexOf('/') + 1) : base);

/** "Começa da branch": a linha que abre a escolha da base; a tela e a novidade desenham a mesma. */
export function BaseField({ info, base, disabled, onPress }: { info: FolderBranches; base: string; disabled: boolean; onPress: () => void }) {
  const { theme } = useUnistyles();
  const label = baseLabel(base, info.main_base);
  return <Pressable onPress={onPress} disabled={disabled} accessibilityRole="button" accessibilityLabel={`${m.new_chat_where_base()} ${label}`} accessibilityState={{ disabled }}
    style={({ pressed }) => [styles.field, pressed && styles.pressed, disabled && styles.dim]}>
    <View style={styles.grow}>
      <Text style={styles.fieldLabel}>{m.new_chat_where_base()}</Text>
      <Text numberOfLines={1} ellipsizeMode="middle" style={styles.fieldValue}>{label}</Text>
    </View>
    <Icon name="ChevronRight" size={17} color={theme.tokens.text.muted} />
  </Pressable>;
}

function NameField({ value, onChange, onFocus, onBlur }: { value: string; onChange: (name: string) => void; onFocus: () => void; onBlur: () => void }) {
  const { theme } = useUnistyles();
  const input = useRef<TextInput>(null);
  // A linha inteira leva ao campo, que sozinho é baixo demais para o dedo; o leitor de tela vai direto nele.
  return <Pressable accessible={false} onPress={() => input.current?.focus()} style={styles.field}>
    <View style={styles.grow}>
      <Text style={styles.fieldLabel}>{m.new_chat_where_name()}</Text>
      <TextInput ref={input} accessibilityLabel={m.new_chat_where_name()} placeholder={m.new_chat_where_name_auto()} value={value} onChangeText={onChange} onFocus={onFocus} onBlur={onBlur}
        autoCapitalize="none" autoCorrect={false} returnKeyType="done" style={styles.nameInput} placeholderTextColor={theme.tokens.text.secondary} />
    </View>
    <Icon name="PenLine" size={16} color={theme.tokens.text.muted} />
  </Pressable>;
}

/** Uma página da folha: entra pelo lado de onde vem. A primeira sobe com a folha. */
function FolderPage({ children, tall, back, first }: { children: ReactNode; tall: boolean; back: boolean; first: boolean }) {
  const still = useReducedMotion();
  const enter = still || first ? undefined : back ? FadeInLeft.duration(280) : FadeInRight.duration(280);
  return <Animated.View entering={enter} style={tall ? styles.pageTall : styles.page}>{children}</Animated.View>;
}

export function BranchPicker({ server, cwd, worktreePath, provider, sessionName, value, onChange, basePicked, onTouched, onPickFolder, onTakenChange, onMainBase, onDone }: Props) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const still = useReducedMotion();
  const [info, setInfo] = useState<FolderBranches | null>(null);
  const [loading, setLoading] = useState(true);
  const [failed, setFailed] = useState('');
  // O painel desmonta ao fechar: a escolha volta de `value` para não zerar a cada abertura.
  const [fresh, setFresh] = useState(!!value);
  const [name, setName] = useState(value?.branch ?? '');
  const [base, setBase] = useState(basePicked.current ?? value?.base ?? '');
  const [page, setPage] = useState<Page>('main');
  const [moved, setMoved] = useState(false);
  const open = (next: Page) => { setMoved(true); setPage(next); };
  // O remoto foi lido nesta abertura.
  const [updated, setUpdated] = useState(false);
  const [typing, setTyping] = useState(false);
  const [agentsOpen, setAgentsOpen] = useState(false);
  const [wts, setWts] = useState<Worktrees>(null);
  const [wtsLoading, setWtsLoading] = useState(true);
  const [wtsFailed, setWtsFailed] = useState('');
  const [wtsTry, setWtsTry] = useState(0);
  const [branchesTry, setBranchesTry] = useState(0);
  const [git, setGit] = useState<FolderGit | null>(null);
  const [gitFailed, setGitFailed] = useState('');
  const [gitTry, setGitTry] = useState(0);
  const [gitBusy, setGitBusy] = useState<'fetch' | 'pull' | null>(null);
  const [unread, setUnread] = useState(false);
  // Mora aqui, e não no menu de branches, que desmonta ao sair da página com a troca ainda em curso.
  const [switching, setSwitching] = useState(false);
  const [gitNote, setGitNote] = useState<{ ok: boolean; text: string } | null>(null);
  // A troca de branch recomeça a página do Git, com o aviso do que mudou.
  const [gitRound, setGitRound] = useState(0);
  const [wtQuery, setWtQuery] = useState('');
  // Resposta de outra pasta, ou de antes de o painel fechar, não entra nesta.
  const gitTurn = useRef(0);
  // O objeto do servidor muda de identidade (rede local, token) sem ser outra máquina: não pode descartar um Pull em curso.
  const serverNow = useRef(server);
  serverNow.current = server;
  const gitShown = useRef(git);
  gitShown.current = git;
  const infoFolder = useRef<string | null>(null);
  const scroll = useRef<ScrollView>(null);
  useChoiceShape(page !== 'main' || typing, page === 'main');

  // O voltar do Android fecha o teclado sem tirar o foco do campo.
  useEffect(() => {
    const shown = Keyboard.addListener('keyboardDidShow', () => scroll.current?.scrollToEnd({ animated: true }));
    const hidden = Keyboard.addListener('keyboardDidHide', () => setTyping(false));
    return () => { shown.remove(); hidden.remove(); };
  }, []);

  const runGit = useCallback(async (action: 'fetch' | 'pull', quiet = false) => {
    const turn = ++gitTurn.current;
    setGitBusy(action);
    setGitNote(null);
    try {
      const status = await folderGitActionForServer(serverNow.current, cwd, action);
      if (turn !== gitTurn.current) return;
      setGit(status);
      setUpdated(true);
      setUnread(false);
      // Fetch traz branches remotas novas; a lista de bases precisa delas.
      setBranchesTry((n) => n + 1);
      if (!quiet) {
        setGitNote({ ok: true, text: action === 'fetch' ? m.native_folder_git_fetch_done() : m.native_folder_git_pull_done({ upstream: status.upstream ?? '' }) });
        haptic.success();
      }
    } catch (e) {
      if (turn !== gitTurn.current) return;
      if (action === 'fetch') setUnread(true);
      // Ninguém pediu o fetch da abertura: sem ele só falta dizer que está atualizada.
      if (quiet) console.warn('new_chat_folder_fetch_failed', e);
      else { setGitNote({ ok: false, text: reason(e) }); haptic.error(); }
      // A recusa pode vir de um estado mais novo que o da tela.
      setGitTry((n) => n + 1);
    } finally {
      if (turn === gitTurn.current) setGitBusy(null);
    }
  }, [cwd]);

  // Abrir o menu busca as remotas uma vez: sem isso "atualizada" só diz respeito ao último fetch.
  useEffect(() => {
    const turn = ++gitTurn.current;
    setGit(null);
    setGitNote(null);
    setGitBusy(null);
    setGitFailed('');
    setUpdated(false);
    setUnread(false);
    getFolderGitForServer(serverNow.current, cwd)
      .then((status) => {
        if (turn !== gitTurn.current) return;
        setGit(status);
        if (status.repo) void runGit('fetch', true);
      })
      .catch((e: unknown) => { if (turn === gitTurn.current) setGitFailed(reason(e)); });
    return () => { gitTurn.current++; };
  }, [server.id, cwd, runGit]);

  useEffect(() => {
    if (!gitTry) return;
    const turn = gitTurn.current;
    setGitFailed('');
    getFolderGitForServer(serverNow.current, cwd)
      .then((status) => { if (turn === gitTurn.current) setGit(status); })
      // Releitura depois de uma ação: o erro dela não pode tomar o lugar do motivo da ação na tela.
      .catch((e: unknown) => { if (turn === gitTurn.current && !gitShown.current) setGitFailed(reason(e)); });
  }, [server.id, cwd, gitTry]);

  useEffect(() => {
    let vivo = true;
    // A leitura anterior fica na tela enquanto relê: escolher uma worktree ocupada troca a pasta e o aviso não some.
    setFailed('');
    setLoading(true);
    getFolderBranchesForServer(server, cwd)
      .then((r) => { if (vivo) { infoFolder.current = cwd; setInfo(r); setBase(basePicked.current ?? freshBase(r)); } })
      .catch((e: unknown) => {
        // Releitura da mesma pasta que falhou: a lista anterior fica, com o aviso da ação que veio antes.
        if (!vivo || infoFolder.current === cwd) return;
        infoFolder.current = null;
        setInfo(null);
        if (!isNotRepo(e)) setFailed(m.native_create_checkout_failed({ reason: reason(e) }));
      })
      .finally(() => { if (vivo) setLoading(false); });
    return () => { vivo = false; };
  }, [server, cwd, branchesTry]);

  // Só o repositório da pasta e sem medir o disco: o menu não mostra espaço. A lista anterior fica
  // na tela enquanto relê, para o aviso de ocupada não piscar ao escolher uma worktree.
  useEffect(() => {
    const controller = new AbortController();
    setWts((cur) => (cur && (inside(cur.repo, cwd) || cur.list.some((w) => inside(w.path, cwd))) ? cur : null));
    setWtsFailed('');
    setWtsLoading(true);
    getWorktreesForServer(server, controller.signal, { repo: cwd, sizes: false })
      .then((repos: WorktreeRepo[]) => {
        if (controller.signal.aborted) return;
        const r = repos.find((x) => inside(x.repo, cwd) || x.worktrees.some((w) => inside(w.path, cwd)));
        setWts(r ? { repo: r.repo, list: r.worktrees.filter((w) => w.exists) } : null);
      })
      .catch((e: unknown) => { if (!controller.signal.aborted) setWtsFailed(m.native_create_checkout_failed({ reason: reason(e) })); })
      .finally(() => { if (!controller.signal.aborted) setWtsLoading(false); });
    return () => controller.abort();
  }, [server, cwd, wtsTry]);

  const typed = name.trim();
  // Nome de uma branch que já existe abre a worktree nela, sem criar outra; a base não vale para ela.
  // Branch aberta em outra worktree (ou na pasta principal) não abre outra: o git recusa.
  // Nome em branco vira o da sessão (o store aplica a mesma regra): ele também pode ser uma branch aberta.
  const wanted = typed || sanitizeSessionName(sessionName);
  const openIn = wanted ? wts?.list.find((w) => w.branch === wanted) ?? wts?.list.find((w) => w.main_branch === wanted) : undefined;
  // A leitura das branches já diz onde cada uma está aberta, sem esperar a lista de worktrees.
  const openAt = wanted ? info?.elsewhere?.[wanted]?.path : undefined;
  const openElsewhere = !!openIn || !!openAt;
  const known = !!info && !!typed && typed !== info.current && !openElsewhere && [...info.branches, ...info.remotes].includes(typed);
  const taken = fresh && !!info && !!wanted && (wanted === info.current || openElsewhere);

  // A pasta nova zera o estado no pai: avisa de novo mesmo sem `taken` mudar.
  useEffect(() => { onTakenChange?.(taken); }, [taken, cwd, onTakenChange]);

  useEffect(() => {
    if (!info) return;   // sem a leitura não dá para saber se o nome já existe
    // Nome em branco: o store preenche com o nome final da sessão ao criar.
    if (!fresh) onChange(null);
    else if (known) onChange({ branch: typed });
    else onChange({ branch: typed, new_branch: true, base: base || null });
  }, [info, fresh, known, typed, base, onChange]);

  const mainBase = info?.main_base ?? null;
  useEffect(() => { if (info) onMainBase?.(mainBase); }, [info, mainBase, onMainBase]);

  // A pasta escolhida já é uma worktree: é ela a "que já existe".
  const chosen = wts?.list.find((w) => samePath(w.path, worktreePath ?? cwd)) ?? null;
  const away = !!chosen || (!!worktreePath && !samePath(worktreePath, cwd));
  const place: WherePlace = fresh ? 'copy' : away ? 'existing' : 'here';
  const chosenName = chosen ? worktreeTitle(chosen) : worktreePath ? basename(worktreePath) : '';
  // De volta de outra página, o agente parte de onde estava.
  const lastPlace = useRef<WherePlace | null>(null);
  useEffect(() => { if (page === 'main') lastPlace.current = place; }, [page, place]);

  const retry = (again: () => void) => <LinkButton label={m.native_retry()} onPress={again} />;

  if (page === 'base' && info) {
    return <FolderPage key="base" tall back={false} first={false}>
      <BranchPage info={info} base={base} updated={updated} onBack={() => open('main')} onPick={(next) => { onTouched?.(); basePicked.current = next; setBase(next); open('main'); }} />
    </FolderPage>;
  }

  if (page === 'git' && info) {
    const head = gitFailed ? <View>
      <Text selectable style={choiceText.error} accessibilityRole="alert">{gitFailed}</Text>
      {retry(() => setGitTry((n) => n + 1))}
    </View> : !git ? <Text style={styles.help} accessibilityLiveRegion="polite">{m.native_create_checkout_loading()}</Text>
      : !git.repo ? (gitNote && !gitNote.ok ? <Text selectable style={choiceText.error} accessibilityRole="alert">{gitNote.text}</Text> : null)
      : <FolderGitCard folder={basename(cwd)} git={git} busy={gitBusy} locked={switching} unread={unread} note={gitNote} onAction={(action) => { void runGit(action); }} />;
    const dirtyNote = fresh && info.dirty ? <Text style={styles.help}>{m.native_create_checkout_dirty()}</Text> : null;
    // Com uma ação recusada, o cartão troca o aviso de alteração pelo motivo da recusa.
    const dirtyTold = !gitFailed && (!gitNote || gitNote.ok);
    return <FolderPage key="git" tall back={false} first={false}>
      {git?.repo ? <FolderBranchMenu key={gitRound} server={server} cwd={cwd} info={info} git={git} locked={!!gitBusy || switching} title={m.new_chat_where_git()} head={<>{head}{dirtyNote}</>} dirtyTold={dirtyTold}
        onSwitching={setSwitching}
        onBack={() => open('main')}
        // Fechar a própria worktree escolhida: a sessão não tem mais onde abrir ali.
        onFolderClosed={(path) => { if (worktreePath && samePath(path, worktreePath)) onPickFolder(cwd); }}
        onDone={(status, note) => {
          // Um fetch ainda em voo traz a branch de antes da troca: a resposta dele não entra.
          gitTurn.current++;
          setGitBusy(null);
          setSwitching(false);
          setGit(status);
          setGitNote({ ok: true, text: note });
          setGitRound((n) => n + 1);
          // A branch mudou de lugar: as listas de branches e de worktrees releem.
          setBranchesTry((n) => n + 1);
          setWtsTry((n) => n + 1);
        }}
        onRefused={() => { setGitTry((n) => n + 1); setBranchesTry((n) => n + 1); setWtsTry((n) => n + 1); }}
        onOpenFolder={(path) => { open('main'); setFresh(false); setName(''); onPickFolder(path, wts?.repo ?? cwd); }} />
        : <><PageHead title={m.new_chat_where_git()} onBack={() => open('main')} /><View style={styles.pageBody}>{head}{dirtyNote}</View></>}
    </FolderPage>;
  }

  if (page === 'existing') {
    const now = Date.now() / 1000;
    const row = (w: WorktreeStatus) => <PickRow key={w.path} dense label={worktreeTitle(w)} title={worktreeTitle(w)} hint={worktreeHint(w, now)} on={!fresh && !!chosen && samePath(chosen.path, w.path)}
      leading={<View style={[styles.dot, { backgroundColor: w.sessions.length ? theme.tokens.accent.base : worktreeStaleDays(w, now) != null ? theme.tokens.status.warning : theme.tokens.text.muted }]} />}
      onPress={() => {
        haptic.selection();
        setFresh(false);
        setName('');
        // A folha continua aberta: o agente vai até a cópia, e a ocupada mostra o aviso de que outra sessão já trabalha nela.
        open('main');
        onPickFolder(w.path, wts?.repo);
      }} />;
    const list = wts?.list ?? [];
    const search = wtQuery.trim().toLowerCase();
    const found = list.filter((w) => worktreeTitle(w).toLowerCase().includes(search) || (w.branch ?? '').toLowerCase().includes(search));
    const agents = found.filter(worktreeIsAgent);
    const mine = found.filter((w) => !worktreeIsAgent(w)).sort((a, b) => Number(!!b.sessions.length) - Number(!!a.sessions.length));
    const body = wtsFailed && !wts ? null : wtsLoading && !wts ? <Text style={styles.help} accessibilityLiveRegion="polite">{m.native_create_checkout_loading()}</Text>
      : !list.length ? <Text style={styles.help}>{m.worktree_menu_nenhuma()}</Text>
      : !found.length ? <Text style={styles.help}>{m.worktree_menu_no_match()}</Text>
      : (
        <>
          {mine.map(row)}
          {agents.length && !search ? (
            <Pressable onPress={() => setAgentsOpen((o) => !o)} accessibilityRole="button" accessibilityLabel={m.worktree_subagentes()}
              accessibilityState={{ expanded: agentsOpen }} style={styles.row}>
              <Text style={[styles.help, styles.grow]} numberOfLines={1}>{m.worktree_subagentes()}</Text>
              <Text style={styles.help}>{agents.length}</Text>
              <Icon name={agentsOpen ? 'ChevronDown' : 'ChevronRight'} size={14} color={theme.tokens.text.muted} />
            </Pressable>
          ) : null}
          {agentsOpen || search ? agents.map(row) : null}
        </>
      );
    return (
      <FolderPage key="existing" tall back={false} first={false}>
        <PageHead title={m.worktree_menu_existentes()} onBack={() => open('main')} />
        {list.length ? <ChoiceSearch label={m.worktree_menu_buscar()} value={wtQuery} onChange={setWtQuery} /> : null}
        <ScrollView style={styles.grow} contentContainerStyle={styles.pageBody} nestedScrollEnabled keyboardShouldPersistTaps="handled" keyboardDismissMode="on-drag">
          {/* A falha da releitura aparece mesmo com a lista anterior na tela: ela pode estar velha. */}
          {wtsFailed ? <View>
            <Text style={choiceText.error} accessibilityRole="alert">{wtsFailed}</Text>
            {retry(() => setWtsTry((n) => n + 1))}
          </View> : null}
          {body}
        </ScrollView>
      </FolderPage>
    );
  }

  const list = wts?.list ?? [];
  const inUse = list.filter((w) => w.sessions.length).length;
  const summary = place === 'existing' && chosenName ? chosenName
    : wtsLoading && !wts ? m.native_create_checkout_loading()
    : wtsFailed ? wtsFailed
    : !list.length ? m.worktree_menu_nenhuma()
    : [list.length === 1 ? m.new_chat_where_copies_one() : m.new_chat_where_copies({ n: list.length }), inUse ? m.worktree_menu_n_em_uso({ n: inUse }) : ''].filter(Boolean).join(', ');
  // Dentro de uma worktree, "sua pasta" é a principal do repositório.
  const home = chosen && wts ? wts.repo : cwd;
  const homeBranch = (chosen ? chosen.main_branch : info?.current) ?? m.native_create_checkout_current();
  const changed = git?.repo && samePath(home, cwd) ? git.dirty ?? 0 : 0;
  const changedText = changed === 1 ? m.new_chat_where_changed_one() : changed ? m.new_chat_where_changed({ n: changed }) : '';
  const busy = place === 'existing' && chosen?.sessions[0];
  const gitTrouble = gitFailed || (gitNote && !gitNote.ok ? gitNote.text : '');
  const leftOut = info && !known ? commitsLeftOut(info, base) : null;
  const parent = info?.worktree_parent?.replace(/[\\/]+$/, '');
  const sep = parent && parent.includes('\\') && !parent.includes('/') ? '\\' : '/';

  const fields = info && fresh ? <Animated.View entering={still ? undefined : FadeIn.duration(250)}>
    <View style={[styles.fields, { backgroundColor: c.inset }]}>
      <BaseField info={info} base={base} disabled={known} onPress={() => open('base')} />
      <View style={[styles.fieldRule, { backgroundColor: c.border }]} />
      <NameField value={name} onChange={(next) => { onTouched?.(); setName(next); }} onFocus={() => setTyping(true)} onBlur={() => setTyping(false)} />
    </View>
    {leftOut || known || taken || (parent && typed) ? <View style={styles.fieldNotes}>
      {leftOut ? <Text style={choiceText.warn}>{m.worktree_menu_commits_left_out({ branch: leftOut.branch, n: leftOut.ahead })}</Text> : null}
      {known ? (
        <Text style={choiceText.warn}>{m.worktree_menu_ja_existe({ branch: typed })}{info.remotes.includes(typed) ? ` (${m.worktree_nova_so_remoto()})` : ''}</Text>
      ) : taken ? (
        <Text style={choiceText.warn}>{m.worktree_menu_ja_aberta({ branch: wanted, pasta: basename(wanted === info.current ? cwd
          : openAt ?? (openIn?.branch === wanted ? openIn.path : openIn?.repo ?? cwd)) })}</Text>
      ) : null}
      {/* O nome da pasta é o da branch pela mesma regra do servidor; sem nome digitado, ele só existe ao criar. */}
      {parent && typed ? <Text style={styles.path}>{`${m.worktree_menu_pasta_destino()}: ${parent}${sep}${sanitizeSessionName(typed) || 'worktree'}`}</Text> : null}
    </View> : null}
  </Animated.View> : null;

  // Pasta sem git: nada a escolher além dela.
  const state = loading && !info ? <Text style={[styles.help, styles.center]} accessibilityLiveRegion="polite">{m.native_create_checkout_loading()}</Text>
    : failed ? <View style={styles.centerBox}><Text style={choiceText.error} accessibilityRole="alert">{failed}</Text>{retry(() => setBranchesTry((n) => n + 1))}</View>
    : !info ? <Text style={[styles.help, styles.center]}>{m.native_folder_git_not_repo()}</Text> : null;

  return (
    <FolderPage key="main" tall={typing} back first={!moved}>
      <ChoiceScroll ref={scroll}>
        <WhereStage provider={provider} place={place} from={lastPlace.current ?? place} copyName={place === 'existing' ? chosenName : m.new_chat_where_node_copy()}
          base={fresh && !known ? baseLabel(base, mainBase) : ''} />
        <ChoiceTitle title={m.worktree_menu_titulo()} body={place === 'here' ? m.new_chat_where_here_body() : place === 'copy' ? m.new_chat_where_copy_body() : m.new_chat_where_existing_body()} />
        <ChoiceCards>
          {state}
          {info ? <>
            <ChoiceCard on={place === 'here'} label={m.worktree_menu_pasta()} hint={[homeBranch, changedText].filter(Boolean).join(' · ')} tile={<ChoiceIcon icon="Folder" color={theme.tokens.accent.base} />}
              title={m.worktree_menu_pasta()} onPress={() => {
                haptic.selection();
                onTouched?.();
                setFresh(false);
                if (away) onPickFolder(wts?.repo ?? cwd);
              }}>
              <Text numberOfLines={1} ellipsizeMode="middle" style={choiceText.detail}>{homeBranch}{changedText ? <Text style={choiceText.warn}>{` · ${changedText}`}</Text> : null}</Text>
            </ChoiceCard>
            <ChoiceCard on={place === 'copy'} label={m.native_where_new()} hint={m.new_chat_where_copy_hint()} tile={<ChoiceIcon icon="Copy" color={theme.tokens.status.success} />}
              title={m.native_where_new()} below={fields} onPress={() => { haptic.selection(); onTouched?.(); setFresh(true); }}>
              <Text style={choiceText.detail}>{m.new_chat_where_copy_hint()}</Text>
            </ChoiceCard>
            <ChoiceCard on={place === 'existing'} more label={m.native_where_existing()} hint={summary} tile={<ChoiceIcon icon="Layers" />} title={m.native_where_existing()} onPress={() => open('existing')}>
              <Text numberOfLines={2} style={choiceText.detail}>{summary}</Text>
              {busy ? <Text style={choiceText.warn} accessibilityRole="alert">{m.worktree_menu_ocupada({ nome: busy })}</Text> : null}
            </ChoiceCard>
          </> : null}
          <View style={styles.done}><MainButton look="accent" label={m.new_chat_sheet_done()} onPress={onDone} /></View>
          {info ? <LinkButton quiet icon="GitBranch" label={m.new_chat_where_git()} onPress={() => open('git')} /> : null}
          {/* O Fetch ou o Pull recusado, ou a leitura do Git que falhou: nesta página o cartão não aparece. */}
          {info && gitTrouble ? <Text selectable accessibilityRole="alert" style={[choiceText.warn, styles.center]}>{gitTrouble}</Text> : null}
        </ChoiceCards>
      </ChoiceScroll>
    </FolderPage>
  );
}

const styles = StyleSheet.create((theme) => ({
  page: { flexShrink: 1, minHeight: 0 },
  pageTall: { flex: 1, minHeight: 0 },
  pageBody: { gap: theme.base.space[1], paddingHorizontal: theme.base.space[4], paddingTop: theme.base.space[2], paddingBottom: theme.base.space[6] },
  grow: { flex: 1, minWidth: 0 },
  row: {
    minHeight: 52, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[1.5],
    borderRadius: theme.base.radius.md, borderCurve: 'continuous',
  },
  pressed: { backgroundColor: theme.tokens.fillSubtle },
  dim: { opacity: 0.5 },
  dot: { width: 7, height: 7, borderRadius: theme.base.radius.full },
  fields: { marginHorizontal: theme.base.space[3], marginBottom: theme.base.space[3], borderRadius: theme.base.radius.md, borderCurve: 'continuous', overflow: 'hidden' },
  field: { minHeight: 52, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[1.5] },
  fieldRule: { height: 1 },
  fieldLabel: { fontSize: theme.base.text.xs, color: theme.tokens.text.muted },
  fieldValue: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  nameInput: { minHeight: 24, paddingVertical: 0, paddingHorizontal: 0, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium, color: theme.tokens.text.primary },
  fieldNotes: { gap: theme.base.space[1], marginHorizontal: theme.base.space[3], marginBottom: theme.base.space[3] },
  path: { fontFamily: theme.base.fontMono, fontSize: theme.base.text.xs, color: theme.tokens.text.muted },
  done: { flexDirection: 'row', marginTop: theme.base.space[1] },
  center: { textAlign: 'center', marginBottom: theme.base.space[3] },
  centerBox: { alignItems: 'center', marginBottom: theme.base.space[3] },
  help: { color: theme.tokens.text.secondary, fontSize: theme.base.text.sm },
}));
