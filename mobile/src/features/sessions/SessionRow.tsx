import { memo, useMemo, useRef, useState, type ReactNode } from 'react';
import { ActionSheetIOS, Platform, Pressable, Text, View, type ViewStyle } from 'react-native';
import { MenuView, type NativeActionEvent } from '@react-native-menu/menu';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import * as Haptics from 'expo-haptics';
import { cwdParts, intlLocale, isFallenSession, rowReviewBadge, subagentsCountLabel, isOrq, loopBadge, machineMoveLine, pairExternals, pairShownName, providerName, relativeTime, rotuloEstado, scheduledBadgeTime, sessionContextPct, shownState, tagHex, trimGroupPrefix, untrackedReason, visibleLines, waitsForUser, worktreeLabel, type AggSession, type PairExternal, type RowLook, type RowPiece, type RowViewLayout } from '@hangar/core';
import { Chip, type Tone } from '../../ui/Chip';
import { TourAnchor } from '../tour/TourAnchor';
import { SessionAvatar } from './SessionAvatar';
import { HeadlessSignal } from './HeadlessSignal';
import { Icon, type IconName } from '../../ui/Icon';
import { BotMark } from '../../ui/BotMark';
import { StateDot } from '../../ui/StateDot';
import { MACHINE_ICON_NAME } from '../tags/tagVisuals';
import { SessionPlate } from './SessionPlate';
import { superficie } from '../../theme/superficie';
import { SPACE } from '../../theme/scale';
import { useWorktreeStatus } from '../worktrees/worktreeStatus';
import { groupBadge } from '../pair/groupPairs';
import { GroupGlyph } from '../pair/GroupGlyph';
import { listOnlyProblem, problemLabel } from '../../chat/SessionProblem';
import { useWorkReviewSummary } from '../workReview/summaries';
import { WorkReviewChip } from '../workReview/WorkReviewChip';
import { useVisualStore, visualKey } from '../visual/entries';
import * as m from '@hangar/core/src/paraglide/messages';
import { reportTourAction } from '../tour/anchors';
import { useRowOptions } from '../../stores/rowOptions';
import { useSessionSubagents } from '../../stores/openSubagents';
import { AskFill } from '../../ui/AskFill';
import { accountChip } from './accountChip';
import { isHiddenRow } from './sessionSections';
import { useRowView, type RowFlash } from '../../stores/rowLayout';
import { lookOf, moreParts, RowLines, type Parts } from './rowParts';
import { readSessionSummary, useCoordinationSummary } from './keptSummary';
import { MachineMovePhase } from '../machineMove/MachineMovePhase';
import { machineNameOf, moveBackHere } from '../machineMove/machines';

// LOOP_TONE_COLOR do core é CSS var (`var(--accent)`) — não serve em RN; o tom vira `Chip tone`.
const TOM_DO_LOOP: Record<'ok' | 'warn' | 'attention' | 'muted', Tone> = {
  ok: 'success',
  warn: 'warning',
  attention: 'error',
  muted: 'neutral',
};

// Ações de par externo da linha: a lista decide o que cada uma faz (confirmação, servidor, folha).
export type PairAction =
  | { kind: 'invite' }
  | { kind: 'accept' }
  | { kind: 'leave' }
  | { kind: 'undo'; pair: PairExternal }
  | { kind: 'release'; pair: PairExternal }
  | { kind: 'group' };

interface Props {
  session: AggSession;
  mostrarServidor: boolean; // false quando a lista já está agrupada por servidor
  compact?: boolean;
  selected?: boolean;
  // recebem a sessão: a lista passa a mesma função a todas as linhas, e o memo segura o render
  onPress: (s: AggSession) => void;
  onGit?: (s: AggSession) => void;
  // "Continuar em outra máquina…"; ausente onde não há outra máquina do dono ou a sessão não é dele.
  onMachineMove?: (s: AggSession) => void;
  // Abre a revisão do trabalho (folha no celular); sem ela o chip é só texto.
  onWorkReview?: (s: AggSession) => void;
  onExcluir?: (s: AggSession) => void;
  onRenomear?: (s: AggSession) => void;
  // Mover para cima (-1) ou para baixo (1) na ordem manual; `canMove*` desabilita na ponta da seção.
  onMove?: (s: AggSession, step: -1 | 1) => void;
  canMoveUp?: boolean;
  canMoveDown?: boolean;
  onResume?: (s: AggSession) => void;
  // Só na linha que o sistema derrubou (`isFallenSession`). `continue`: o "Reabrir e continuar".
  onReopen?: (s: AggSession, opts?: { continue?: boolean }) => void;
  onDismiss?: (s: AggSession) => void;
  // Ausente em servidor de convite: o backend recusa worktrees ao convidado, e o chip é só texto.
  onWorktree?: (s: AggSession, path: string) => void;
  // Ausente em servidor de convite: lá a pessoa é convidada, não dona do par.
  onPair?: (s: AggSession, action: PairAction) => void;
  // Ocultar (true) ou mostrar (false) na lista; ausente onde a pessoa não é dona da sessão.
  onHidden?: (s: AggSession, hide: boolean) => void;
  // Interruptor do continuar sozinho (Claude e Codex); ausente onde a pessoa não é dona da sessão.
  onAutoContinue?: (s: AggSession, enabled: boolean) => void;
  // Abre as tarefas agendadas na máquina da sessão; ausente onde a pessoa não é dona da sessão.
  onScheduled?: (s: AggSession) => void;
  // O relógio desta linha é o que a dica do tour aponta (só uma linha da lista recebe).
  scheduledAnchor?: boolean;
  // Marca "Oculta" na linha, para quem mostra as ocultas no meio das outras (seletor).
  hiddenBadge?: boolean;
  // Selo do grupo entre máquinas pelo modelo global (`groupBadges` da lista), em valores soltos para o memo; ausente =
  // grupo de uma máquina só.
  crossBadgeText?: string | null;
  crossBadgeMachines?: number;
  // Linha dentro do bloco do grupo e o código do ticket dele: "Enxugar linhas do grupo" usa os dois.
  inGroup?: boolean;
  groupCode?: string | null;
  // Código do ticket antes do nome: a linha subiu para "Esperando você" e está fora do bloco do grupo dela.
  liftedCode?: string | null;
  // Máquina em uso no app: com "Máquina só quando é de fora", a placa some nas sessões dela.
  hereServerId?: string;
  /** Filhas ligadas a esta sessão, contadas pela lista (a peça "Filhas" do editor das linhas). */
  childrenCount?: number;
  /** Prévia do editor e animação da novidade: o layout desenhado no lugar do escolhido, e a peça que pisca. */
  layout?: RowViewLayout;
  flash?: RowFlash | null;
}

// `id` obrigatório: só com campos opcionais o TS recusa os itens sem `attributes` (tipo fraco).
const isDisabled = (a: { id: string; attributes?: { disabled?: boolean; destructive?: boolean } }) => !!a.attributes?.disabled;

// O iOS já vibra ao abrir o menu de contexto; o PopupMenu do Android não.
const vibrarAoAbrir =
  Platform.OS === 'android' ? () => void Haptics.impactAsync(Haptics.ImpactFeedbackStyle.Medium).catch(() => {}) : undefined;

export const SessionRow = memo(function SessionRow({ session: s, mostrarServidor, compact = false, selected, onPress, onGit, onMachineMove, onWorkReview, onExcluir, onRenomear, onMove, canMoveUp = true, canMoveDown = true, onResume, onReopen, onDismiss, onWorktree, onPair, onHidden, onAutoContinue, onScheduled, scheduledAnchor = false, hiddenBadge, crossBadgeText, crossBadgeMachines, inGroup = false, groupCode = null, liftedCode = null, hereServerId, childrenCount = 0, layout, flash }: Props) {
  const { theme } = useUnistyles();
  const chosen = useRowView('list');
  const view = layout ?? chosen;
  // Estado no fim da linha: a marca fica sem o selo e sem a animação dele.
  const stateApart = view.state === 'end' || view.state === 'text';
  const { subagents, shown: avatarSession, childrenText } = useSessionSubagents(s);
  // Sem o estado a marca não sabe que a sessão morreu: o zero dos subagentes vai junto.
  const quiet = useMemo(() => ({ ...avatarSession, state: null }), [avatarSession]);
  const options = useRowOptions((o) => o.options);
  const trim = options.group_rows_trim && inGroup;
  const oneLine = options.row_compact && !selected;
  const showMachine = mostrarServidor && !(options.machine_remote_only && hereServerId !== undefined && s.serverId === hereServerId);
  // O orquestrador não se renomeia nem se fecha: o backend recusa, então a linha nem oferece.
  const orq = isOrq(s);
  const fora = s.outside ?? null;
  const foraNome = fora ? pairShownName(fora) : '';
  const pares = useMemo(() => (fora ? [] : pairExternals(s)), [s, fora]);
  const reviewSummary = useWorkReviewSummary(s.serverId, s.name);
  useCoordinationSummary(s);
  const reviewBadge = fora ? null : rowReviewBadge(reviewSummary);
  const subagentsCount = fora ? 0 : subagents?.count ?? 0;
  const subagentsLabel = subagentsCount > 0 ? subagentsCountLabel(subagentsCount) : null;
  const canReview = !!reviewBadge && !!onWorkReview;
  // Sem revisão do conector, as telas guardadas (e o interruptor desligado) ainda abrem a folha pelo menu.
  // A revisão decidida sai da linha, mas a folha continua sendo dela: o item "visual" não volta por isso.
  const visualShown = useVisualStore((st) => {
    const listing = st.entries[visualKey(s.serverId, s.name)]?.listing;
    return !!listing && (listing.pairs.length > 0 || listing.enabled === false);
  }) && !reviewSummary?.badge && !fora && !!onWorkReview;
  const parAtivo = !!onPair && !orq && !fora;
  const wtPath = s.worktree_path ?? (s.worktree ? s.cwd ?? null : null);
  const wtNome = worktreeLabel(s);
  // Abrir a worktree mora no toque longo; convidado não tem (o backend recusa).
  const wtAcao = onWorktree && !fora && !s.worktree_gone && wtNome && wtPath ? wtPath : null;
  // Vários pares: o dono sozinho não diz qual desfazer.
  const donoDo = (p: PairExternal) => (pares.length > 1 ? `${pairShownName(p)} · ${p.session}` : pairShownName(p));
  // Esperando você, a oculta voltaria na rodada seguinte da lista: ocultar fica desabilitado, com o motivo no título.
  const waiting = s.state === 'awaiting_input' || (s.pending_questions ?? 0) > 0;
  const fallen = isFallenSession(s);
  // O continuar sozinho depois de queda passageira vale para Claude e Codex; o ✓ é o que vale na sessão.
  const autoContinue = !!onAutoContinue && !fallen && !orq && !fora && !s.serverInvite && (s.provider === 'claude' || s.provider === 'codex');
  const autoContinueOn = !s.auto_continue_off;
  const scheduled = fora ? null : s.scheduled ?? null;
  // Sem o fuso da máquina na linha, a hora sai no fuso do aparelho.
  const scheduledTime = scheduled ? scheduledBadgeTime(scheduled.next_run_at) : null;
  const scheduledLabel = scheduled ? (scheduledTime ? m.scheduled_row_badge_next({ name: scheduled.name, time: scheduledTime }) : m.scheduled_row_badge({ name: scheduled.name })) : null;
  const scheduledAction = !!scheduled && !!onScheduled;
  const autoContinueLabel = `${m.auto_continue_toggle()} · ${autoContinueOn ? m.comum_ligado() : m.comum_desligado()}`;
  // Mudança já em curso, linha caída e orquestrador não se mudam (o servidor recusa).
  const canMachineMove = !!onMachineMove && !orq && !fora && !fallen && !s.serverInvite && !s.handoff;
  // Sem assinatura nas stores: só a linha em mudança desenha a fase, e o `MachineMovePhase` é quem acompanha o nome.
  const moveLine = s.handoff?.machine ? machineMoveLine(s.handoff, machineNameOf(s.handoff.machine)) : null;
  // Sem o arrasto, o menu é o único caminho visível pro Git: o orquestrador fica só com ele.
  // A sessão de fora é de outra pessoa: nem renomear, nem fechar, só sair do par.
  // A filha escondida pela opção do Beta volta por lá: o servidor não sabe dela.
  const hiddenByOption = isHiddenRow(s) && !s.hidden_from_list;
  const acoesMenu = useMemo(
    () => fora ? (onPair ? [{ id: 'leave', title: m.pair_leave_outside({ dono: foraNome }), attributes: { destructive: true } }] : []) : [
      ...(orq || !onRenomear ? [] : [{ id: 'rename', title: m.sessao_renomear(), image: Platform.select({ ios: 'pencil', android: 'ic_menu_edit' }) }]),
      ...(onMove ? [
        { id: 'move-up', title: m.mobile_session_move_up(), image: Platform.select({ ios: 'arrow.up' }), ...(canMoveUp ? {} : { attributes: { disabled: true } }) },
        { id: 'move-down', title: m.mobile_session_move_down(), image: Platform.select({ ios: 'arrow.down' }), ...(canMoveDown ? {} : { attributes: { disabled: true } }) },
      ] : []),
      ...(onGit && s.cwd && !s.serverInvite ? [{ id: 'git', title: m.sessao_git(), image: Platform.select({ ios: 'arrow.triangle.branch' }) }] : []),
      ...(wtAcao ? [{ id: 'worktree', title: m.sessao_worktree_abrir(), image: Platform.select({ ios: 'folder' }) }] : []),
      ...(visualShown ? [{ id: 'visual', title: m.visual_section(), image: Platform.select({ ios: 'photo.on.rectangle' }) }] : []),
      ...(scheduledAction ? [{ id: 'scheduled', title: m.scheduled_open_task(), image: Platform.select({ ios: 'clock' }) }] : []),
      ...(canMachineMove ? [{ id: 'machine-move', title: m.machine_move_menu(), image: Platform.select({ ios: 'arrow.right.circle' }) }] : []),
      ...(parAtivo ? [
        { id: 'pair-invite', title: m.native_par_convidar(), image: Platform.select({ ios: 'link' }) },
        { id: 'pair-accept', title: m.native_par_menu(), image: Platform.select({ ios: 'link.badge.plus' }) },
        ...pares.map((p, i) => ({ id: `undo:${i}`, title: m.pair_undo_own({ dono: donoDo(p) }) })),
      ] : []),
      ...(autoContinue ? [{
        id: 'auto-continue',
        // A folha de ações do iOS não tem marca: o estado vai no título.
        title: Platform.OS === 'ios' ? autoContinueLabel : m.auto_continue_toggle(),
        state: (autoContinueOn ? 'on' : 'off') as 'on' | 'off',
      }] : []),
      ...(!onHidden || hiddenByOption ? [] : s.hidden_from_list
        ? [{ id: 'show', title: m.session_show_in_list(), image: Platform.select({ ios: 'eye' }) }]
        : [{
          id: 'hide',
          title: waiting ? `${m.session_hide_from_list()} · ${m.session_hide_waiting()}` : m.session_hide_from_list(),
          image: Platform.select({ ios: 'eye.slash' }),
          ...(waiting ? { attributes: { disabled: true } } : {}),
        }]),
      ...(orq || !onExcluir ? [] : [{
        id: s.serverInvite ? 'stop-following' : 'delete',
        title: s.serverInvite ? m.convite_parar() : m.sessao_excluir_curto(),
        image: Platform.select({ ios: 'trash', android: 'ic_menu_delete' }),
        attributes: { destructive: true },
      }]),
    ],
    [s.cwd, s.serverInvite, s.hidden_from_list, hiddenByOption, waiting, orq, fora, parAtivo, canMachineMove, pares, wtAcao, autoContinue, autoContinueOn, autoContinueLabel, onPair, onRenomear, onGit, onExcluir, onHidden, onMove, canMoveUp, canMoveDown, visualShown, scheduledAction],
  );
  const acao = (nome: string) => {
    if (nome === 'rename') onRenomear?.(s);
    else if (nome === 'move-up' && canMoveUp) onMove?.(s, -1);
    else if (nome === 'move-down' && canMoveDown) onMove?.(s, 1);
    else if (nome === 'hide' && !waiting) onHidden?.(s, true);
    else if (nome === 'show') onHidden?.(s, false);
    else if (nome === 'git') onGit?.(s);
    else if (nome === 'worktree' && wtAcao) onWorktree?.(s, wtAcao);
    else if (nome === 'machine-move' && canMachineMove) onMachineMove?.(s);
    else if (nome === 'delete' || nome === 'stop-following') onExcluir?.(s);
    else if (nome === 'leave') onPair?.(s, { kind: 'leave' });
    else if (nome === 'pair-invite') onPair?.(s, { kind: 'invite' });
    else if (nome === 'pair-accept') onPair?.(s, { kind: 'accept' });
    else if (nome === 'group') onPair?.(s, { kind: 'group' });
    else if (nome === 'work-review' && canReview) onWorkReview?.(s);
    else if (nome === 'visual' && visualShown) onWorkReview?.(s);
    else if (nome === 'scheduled' && scheduledAction) onScheduled?.(s);
    else if (nome === 'reopen') onReopen?.(s);
    else if (nome === 'reopen-continue') onReopen?.(s, { continue: true });
    else if (nome === 'auto-continue' && autoContinue) onAutoContinue?.(s, !autoContinueOn);
    else if (nome === 'dismiss') onDismiss?.(s);
    else if (nome === 'machine-move-back' && moveLine?.moveId && s.handoff?.machine) void moveBackHere(s.serverId, moveLine.moveId, machineNameOf(s.handoff.machine));
    else if (nome.startsWith('undo:')) {
      const pair = pares[Number(nome.slice(5))];
      if (pair) onPair?.(s, { kind: 'undo', pair });
    }
  };
  // Renomear/Git/Excluir moram no toque longo, gesto que o leitor de tela não alcança. Aqui elas viram ações do rotor/menu de acessibilidade da própria linha.
  // Dentro do bloco do próprio grupo o selo só repete o cabeçalho.
  const badge = trim ? null : groupBadge(s, crossBadgeMachines ? { text: crossBadgeText ?? null, machines: crossBadgeMachines } : undefined);
  const badgeText = badge ? (badge.text ?? m.grupo_selo_maquinas({ n: badge.machines })) : null;
  // O selo abre o painel do grupo; no leitor de tela vira ação da linha.
  const groupTitle = badge && onPair && !fora ? m.par_grupo_titulo({ n: (s.pair_peers?.length ?? 0) + 1 }) : null;
  // O desabilitado não vira ação do leitor de tela: o rótulo da linha já diz que ela espera você.
  // A linha caída não abre ao toque: Reabrir e Dispensar são o que ela faz, também no leitor de tela.
  const acoesA11y = useMemo(
    () => [
      ...(fallen && onReopen ? [{ name: 'reopen', label: m.session_reopen() }, { name: 'reopen-continue', label: m.session_reopen_continue() }] : []),
      ...(fallen && onDismiss ? [{ name: 'dismiss', label: m.session_dismiss() }] : []),
      // O leitor de tela ouve o estado do interruptor, que no Android só a marca do menu mostra.
      ...acoesMenu.filter((a) => !isDisabled(a)).map((a) => ({ name: a.id, label: a.id === 'auto-continue' ? autoContinueLabel : a.title })),
      ...(groupTitle ? [{ name: 'group', label: groupTitle }] : []),
      ...(moveLine?.canBack ? [{ name: 'machine-move-back', label: m.machine_move_back() }] : []),
      ...(canReview && reviewBadge ? [{ name: 'work-review', label: reviewBadge.text }] : []),
    ],
    [fallen, onReopen, onDismiss, acoesMenu, autoContinueLabel, groupTitle, canReview, reviewBadge, moveLine?.canBack],
  );
  const pendentes = pares.filter((p) => p.pending);
  const untracked = s.tracked === false;
  const cwd = cwdParts(s.cwd);
  const loop = loopBadge(s.loop_status, s.loop_iter, s.loop_max);
  const pendingQuestions = s.pending_questions ?? 0;
  const kept = fallen ? null : readSessionSummary(s, options);
  // A pergunta aberta espera resposta; o aviso que só a lista traz não a cobre. A guardada pode já ter sido respondida.
  const openQuestion = Boolean(s.question?.trim());
  const problemSub = openQuestion && !fallen ? null : problemLabel(fallen ? s.problema : listOnlyProblem(s.problema));
  const sub = problemSub ?? kept?.text ?? null;
  const subKind = problemSub ? 'problem' : kept?.kind ?? null;
  const shownName = liftedCode ? trimGroupPrefix(s.name, liftedCode) : trim ? trimGroupPrefix(s.name, groupCode) : s.name;
  // Sessão com o nome igual ao código: ele não aparece duas vezes.
  const codePrefix = liftedCode && shownName.toLowerCase() !== liftedCode.toLowerCase() ? liftedCode : null;
  // O nome forte é o da sessão aberta e o de quem espera você; o da parada recua para um tom mais baixo.
  const strongName = selected || waitsForUser(s);
  const engineLabel = !orq && s.provider === 'claude' ? s.engine : null;
  const providerLabel = orq ? null : [providerName(s.provider), engineLabel].filter(Boolean).join(', ');
  const accountGuess = accountChip(s.conta);
  // A conta padrão não distingue ninguém dentro do grupo, nem com etiqueta de conta.
  const hideDefault = trim && !!accountGuess?.isDefault;
  const legacy = hideDefault ? null : accountGuess;
  const tag = hideDefault ? null : s.accountTag;
  const account = tag
    ? { label: tag.name, name: tag.name, color: tagHex(tag.color) ?? legacy?.color ?? theme.tokens.text.secondary, icon: tag.icon }
    : legacy && { ...legacy, icon: null };
  const accountProvider = legacy?.harness ?? s.provider ?? '';
  const ctxPct = useMemo(() => sessionContextPct(s), [s]);
  const juntada = useWorktreeStatus(s.serverId, wtPath)?.merged === true;
  // Na worktree a branch sai do texto e ganha o ícone de ramo; a pasta some quando repete o nome
  // da sessão ou da worktree.
  // Sem branch (HEAD destacado), o nome da worktree ocupa o lugar dela.
  const sameAsCode = (b: string | null | undefined) => trim && !!b && !!groupCode && b.toLowerCase() === groupCode.toLowerCase();
  const branchWt = wtNome && !s.worktree_gone && !sameAsCode(s.branch ?? wtNome) ? `${s.branch ?? wtNome}${juntada ? ' ✓' : ''}` : null;
  // Zero não desenha: a ausência de seta é "está em dia", como no PWA.
  const gitAhead = s.git_ahead || 0;
  const gitBehind = s.git_behind || 0;
  const gitAdded = s.git_added || 0;
  const gitRemoved = s.git_removed || 0;
  const muted = theme.tokens.text.muted;

  // O que cada peça desenha nesta sessão; a que não tem dado aqui não entra, e o layout escolhe onde cada uma fica.
  // Ícone e nome lado a lado, como a branch da worktree sempre foi; "Só ícone" leva o nome no leitor de tela.
  const labeled = (icon: IconName, text: string, look: RowLook | undefined) => (lead: ViewStyle | null) =>
    look === 'icon_only'
      ? <View style={lead} accessible accessibilityLabel={text}><Icon name={icon} size={SPACE[3]} color={muted} /></View>
      : <View style={[styles.labeled, lead]}>
        <Icon name={icon} size={SPACE[3]} color={muted} />
        <Text style={[styles.meta, styles.metaRest, styles.branchWt, { color: muted }]} numberOfLines={1}>{text}</Text>
      </View>;
  const parts: Parts = {
    ...moreParts(s, view, theme, childrenCount, styles.meta),
    name: {
      node: <Text style={[styles.nome, { color: strongName || s.state === 'working' ? theme.tokens.text.primary : theme.tokens.text.secondary }, strongName && styles.nomeForte]} numberOfLines={1}>
        {codePrefix ? <Text style={[styles.nomeCodigo, { color: muted }]}>{`${codePrefix} · `}</Text> : null}{shownName}
      </Text>,
      join: 'gap',
    },
  };
  if (s.headless === true) parts.no_terminal = { node: <HeadlessSignal />, join: 'gap' };
  if (pendingQuestions > 0) parts.questions = { node: <Chip tone="warning">{`? ${pendingQuestions}`}</Chip>, join: 'gap', chip: true };
  const badgeChips = [
    orq ? <Chip key="orq">{m.orq_row_badge()}</Chip> : null,
    hiddenBadge && isHiddenRow(s) ? <Chip key="hidden" icon="EyeOff">{m.session_hidden_badge()}</Chip> : null,
    s.asleep ? <Chip key="asleep" icon="Moon">{m.session_asleep_badge()}</Chip> : null,
    scheduled ? <TourAnchor key="scheduled" id={scheduledAnchor ? 'scheduled-badge' : null}><Chip icon="Clock">{scheduledTime ?? undefined}</Chip></TourAnchor> : null,
    untracked ? <Chip key="untracked" tone="warning">{m.sessao_sem_id()}</Chip> : null,
    fora ? <Chip key="fora" tone="accent" icon={s.guest_kind === 'share' ? 'Link' : 'Eye'}>{m.pair_from_owner({ dono: foraNome })}</Chip> : null,
    fora ? <Chip key="level" icon={s.guest_kind === 'share' ? 'Pencil' : 'Eye'}>{s.guest_kind === 'share' ? m.pair_level_full_short() : m.pair_level_view_short()}</Chip> : null,
  ].filter(Boolean);
  if (badgeChips.length) parts.badges = { node: <View style={styles.badges}>{badgeChips}</View>, join: 'gap', chip: true };
  // A etiqueta dos subagentes mora ao lado da revisão, no mesmo formato, e vai junto para onde a peça for.
  if (subagentsLabel || reviewBadge) {
    parts.review = { node: <View style={styles.badges}>
      {subagentsLabel ? <Chip tone="accent" leading={<BotMark size={11} color={theme.tokens.accent.base} />}>{subagentsLabel}</Chip> : null}
      {reviewBadge ? <WorkReviewChip badge={reviewBadge} onPress={canReview ? () => onWorkReview?.(s) : undefined} /> : null}
    </View>, join: 'gap', chip: true };
  }
  if (s.last_activity) {
    const clock = lookOf(view, 'time') === 'clock';
    parts.time = {
      node: <Text style={[styles.tempo, { color: muted }]} numberOfLines={1}>
        {clock ? new Date(s.last_activity * 1000).toLocaleTimeString(intlLocale(), { hour: '2-digit', minute: '2-digit' }) : relativeTime(s.last_activity)}
      </Text>,
      join: 'gap',
    };
  }
  if (sub) {
    parts.summary = {
      node: <Text
        style={[styles.sub, styles.subShrink, subKind === 'problem' ? { color: theme.tokens.pill.dead.fg }
          : subKind === 'question' && openQuestion ? { color: theme.tokens.pill.input.fg }
          : subKind === 'working' && s.state === 'working' ? { color: theme.tokens.text.secondary, fontStyle: 'italic' }
          : { color: muted }]}
        numberOfLines={lookOf(view, 'summary') === 'two_lines' ? 2 : 1}
      >
        {subKind === 'reply' ? '◆ ' : ''}
        {sub}
      </Text>,
      join: 'gap',
      block: true,
      shrink: true,
    };
  }
  if (engineLabel) {
    parts.engine = {
      node: <View style={styles.engine}>
        <Icon name="Settings" size={12} color={theme.tokens.accent.base} />
        <Text style={[styles.meta, styles.engineText, { color: theme.tokens.accent.base }]} numberOfLines={1}>{engineLabel}</Text>
      </View>,
      join: 'dot',
    };
  }
  const folder = s.cwd && cwd.base !== s.name && cwd.base !== wtNome ? cwd.base : null;
  const folderLook = lookOf(view, 'folder');
  if (folder) parts.folder = folderLook === 'name_only' ? { text: folder, join: 'dot' } : { node: labeled('Folder', folder, folderLook), join: 'dot' };
  // "Automático": o ícone de ramo só na branch da worktree, que é o que ele diz; fora dela, texto junto da pasta.
  const branchText = branchWt ?? (sameAsCode(s.branch) ? null : s.branch ?? null);
  const branchLook = lookOf(view, 'branch');
  if (branchText) {
    const plain = branchLook === 'name_only' || (branchLook === 'auto' && !branchWt);
    parts.branch = plain ? { text: branchText, join: 'dot' } : { node: labeled('GitBranch', branchText, branchLook), join: 'dot' };
  }
  if (badgeText) {
    parts.group = {
      node: (lead) => <Pressable
        onPress={groupTitle ? () => onPair?.(s, { kind: 'group' }) : undefined}
        disabled={!groupTitle}
        hitSlop={{ top: 8, bottom: 13, left: 6, right: 6 }}
        style={[styles.badge, lead, { borderColor: theme.tokens.border.subtle }]}
        accessibilityElementsHidden
        importantForAccessibility="no-hide-descendants"
      >
        <GroupGlyph size={12} color={muted} />
        <Text style={[styles.meta, styles.metaRest, { color: muted }]} numberOfLines={1}>{badgeText}</Text>
      </Pressable>,
      join: 'group',
    };
  }
  if (gitAhead > 0 || gitBehind > 0) {
    parts.sync = {
      node: (lead) => <View style={[styles.gitPair, lead]}>
        {gitAhead > 0 ? <View style={styles.gitPar}>
          <Icon name="ArrowUp" size={11} color={theme.tokens.accent.base} />
          <Text style={[styles.meta, styles.gitSync, { color: theme.tokens.accent.base }]}>{gitAhead}</Text>
        </View> : null}
        {gitBehind > 0 ? <View style={styles.gitPar}>
          <Icon name="ArrowDown" size={11} color={theme.tokens.status.warning} />
          <Text style={[styles.meta, styles.gitSync, { color: theme.tokens.status.warning }]}>{gitBehind}</Text>
        </View> : null}
      </View>,
      join: 'git',
    };
  }
  if (gitAdded > 0 || gitRemoved > 0) {
    parts.diff = {
      node: (lead) => <View style={[styles.gitPair, lead]}>
        {gitAdded > 0 ? <Text style={[styles.meta, { color: theme.tokens.status.success }]}>{`+${gitAdded}`}</Text> : null}
        {gitRemoved > 0 ? <Text style={[styles.meta, { color: theme.tokens.status.error }]}>{`−${gitRemoved}`}</Text> : null}
      </View>,
      join: 'git',
    };
  }
  // Placa: [máquina, só fora da lista agrupada] [conta]; lado a lado viram uma placa só, que os metadados cedem antes dela.
  if (showMachine) parts.machine = { node: null, join: 'plate' };
  if (account) parts.account = { node: null, join: 'plate' };
  const plateOf = (pieces: readonly RowPiece[]) => (
    <SessionPlate
      accountFirst={pieces[0] === 'account' && pieces.includes('machine')}
      machine={pieces.includes('machine') && showMachine ? { label: s.serverLabel, color: s.serverColor, icon: s.machineTag ? MACHINE_ICON_NAME[s.machineTag.icon] : 'Monitor' } : null}
      account={pieces.includes('account') ? account ?? null : null}
      provider={accountProvider}
      machineLook={lookOf(view, 'machine')}
      accountLook={lookOf(view, 'account')}
    />
  );
  // A marca de sem pai leva o nome do pai: não cabe na linha do nome.
  if (s.orphaned_from) parts.orphan = { node: <Chip>{m.session_orphaned_from({ name: s.orphaned_from })}</Chip>, join: 'gap', chip: true, shrink: true };
  if (s.limited) parts.limit = { node: <Chip tone="warning" icon="Hourglass">{s.limit_reset ?? ''}</Chip>, join: 'gap', chip: true };
  if (loop) parts.loop = { node: <Chip tone={TOM_DO_LOOP[loop.tone]}>{loop.label}</Chip>, join: 'gap', chip: true };
  const gone = s.worktree_gone && !oneLine;
  // A fase da mudança aparece em qualquer desenho da linha, também na compacta.
  const moving = s.handoff?.machine ? <MachineMovePhase session={s} /> : null;
  const extras = gone || pendentes.length || moving ? <>
    {moving}
    {gone ? (
      <Text style={[styles.meta, { color: muted }]} numberOfLines={1}>{m.worktree_apagada()}</Text>
    ) : null}
    {pendentes.length ? (
      <View style={styles.chips}>
        <Chip tone="warning">{m.pair_full_pending()}</Chip>
        {onPair ? pendentes.map((p) => (
          <Pressable key={`${p.alias}::${p.session}`} onPress={() => onPair(s, { kind: 'release', pair: p })} hitSlop={8}
            accessibilityRole="button" accessibilityLabel={m.pair_release({ dono: pairShownName(p) })} style={styles.release}>
            <Text style={[styles.metaTxt, { color: theme.tokens.accent.base, fontWeight: theme.base.weight.semibold }]}>{m.pair_release({ dono: pairShownName(p) })}</Text>
          </Pressable>
        )) : null}
      </View>
    ) : null}
  </> : null;
  // Estado fora da marca: no fim da linha do nome, como ponto ou como texto.
  const stateEnd = view.state === 'end' ? <StateDot state={shownState(s)} size={8} />
    : view.state === 'text' ? <Text style={[styles.metaTxt, {
      color: s.limited || waitsForUser(s) ? theme.tokens.status.warning : s.state === 'working' ? theme.tokens.accent.base : muted,
    }]} numberOfLines={1}>{s.limited ? m.sessao_limite() : rotuloEstado(shownState(s))}</Text>
      : null;
  // Lista compacta: só a primeira faixa com conteúdo; a selecionada mostra o resto.
  const firstLine = oneLine ? visibleLines(view, (p) => !!parts[p]).find(([, items]) => items.some((i) => i.piece !== 'spacer')) : undefined;
  const lines = firstLine ? { ...view, slots: [firstLine], height: 'fit' as const } : view;

  // iOS: o menu de contexto (MenuView) engolia o toque simples da linha dentro da gaveta; a folha de
  // ações nativa abre pelo próprio toque longo e não disputa o toque. Android segue com o PopupMenu.
  const abrirAcoesIOS = () => {
    reportTourAction('menu');
    void Haptics.impactAsync(Haptics.ImpactFeedbackStyle.Medium).catch(() => {});
    const destructive = acoesMenu.findIndex((a) => a.id === 'delete' || a.id === 'stop-following');
    ActionSheetIOS.showActionSheetWithOptions(
      {
        title: s.name,
        options: [...acoesMenu.map((a) => a.title), m.comum_cancelar()],
        cancelButtonIndex: acoesMenu.length,
        destructiveButtonIndex: destructive >= 0 ? destructive : undefined,
        disabledButtonIndices: acoesMenu.flatMap((a, i) => (isDisabled(a) ? [i] : [])),
      },
      (i) => { if (i < acoesMenu.length) acao(acoesMenu[i].id); },
    );
  };
  // Mantém o wrapper raiz estável no Android quando o chamador suporta menu de contexto:
  // trocar <Pressable> por <MenuView> quando `acoesMenu.length` passa de 0 para >0 desmontava a subárvore da linha.
  // Enquanto o popup está aberto no Android, congela `actions` para evitar que encolher `mActions`
  // em tempo real cause `IndexOutOfBoundsException` no listener nativo do `PopupMenu` ao tocar um item.
  const hasMenuHandlers = Boolean(
    onRenomear || onMove || onGit || onWorktree || onWorkReview || onScheduled
    || onMachineMove || onPair || onAutoContinue || onHidden || onExcluir,
  );
  const [menuOpen, setMenuOpen] = useState(false);
  const frozenMenuActions = useRef(acoesMenu);
  if (!menuOpen) frozenMenuActions.current = acoesMenu;
  const displayedMenuActions = menuOpen ? frozenMenuActions.current : acoesMenu;
  const comMenu = (linha: ReactNode) =>
    !hasMenuHandlers || Platform.OS === 'ios' ? linha : (
      <MenuView
        shouldOpenOnLongPress
        actions={displayedMenuActions}
        onPressAction={({ nativeEvent }: NativeActionEvent) => {
          setMenuOpen(false);
          acao(nativeEvent.event);
        }}
        onOpenMenu={() => {
          if (acoesMenu.length === 0) return;
          frozenMenuActions.current = acoesMenu;
          setMenuOpen(true);
          reportTourAction('menu');
          vibrarAoAbrir?.();
        }}
        onCloseMenu={() => setMenuOpen(false)}
      >
        {linha}
      </MenuView>
    );

  return comMenu(
    <Pressable
      // A caída não tem conversa aberta para mostrar: só Reabrir e Dispensar.
      onPress={fallen ? undefined : () => onPress(s)}
      // no-op de propósito: soltar o dedo depois do toque longo que abriu o menu não abre a conversa
      onLongPress={acoesMenu.length === 0 ? undefined : Platform.OS === 'ios' ? abrirAcoesIOS : () => {}}
      // kimi e antigravity sem id é estado NORMAL pré-1º prompt, e codex sem thread ainda está no startup:
      // a tela da conversa espera o vínculo sem herdar transcript de outra sessão
      disabled={selected || (!!onResume && untracked && s.provider !== 'kimi' && s.provider !== 'antigravity' && s.provider !== 'codex')}
      style={({ pressed }) => [styles.row, compact && styles.compact, fora && styles.fora,
        (selected || pressed) && { backgroundColor: superficie(theme, selected ? 0.8 : 0.6) }]}
      accessibilityState={selected === undefined ? undefined : { selected, disabled: selected }}
      accessibilityRole="button"
      // rótulo composto: um label explícito no pai faz o RN descartar o texto dos filhos, e o
      // estado e a pergunta sumiriam do leitor de tela.
      // Máquina e projeto entram mesmo quando a tela os esconde (lista agrupada, pasta = nome):
      // é o que distingue duas conversas de mesmo nome no leitor de tela.
      accessibilityLabel={`${s.name}${liftedCode ? `, ${liftedCode}` : ''}${hiddenBadge && isHiddenRow(s) ? `, ${m.session_hidden_badge()}` : ''}${s.asleep ? `, ${m.session_asleep_badge()}` : ''}${scheduledLabel ? `, ${scheduledLabel}` : ''}${s.orphaned_from ? `, ${m.session_orphaned_from({ name: s.orphaned_from })}` : ''}${s.headless === true ? `, ${m.criar_modo_exec_headless()}` : ''}${fora ? `, ${m.pair_from_owner({ dono: foraNome })}, ${s.guest_kind === 'share' ? m.pair_level_full() : m.pair_level_view()}` : ''}, ${rotuloEstado(shownState(s))}${s.limited ? `, ${s.limit_reset ? m.sessao_limite_volta({ n: s.limit_reset }) : m.sessao_limite()}` : ''}${pendingQuestions > 0 ? `, ${m.ask_perguntas()}: ${pendingQuestions}` : ''}${sub ? `, ${sub}` : ''}${childrenText === `, ${sub}` ? '' : childrenText}${moveLine ? `, ${moveLine.text}` : ''}${badgeText ? `, ${badgeText}` : ''}${subagentsLabel ? `, ${subagentsLabel}` : ''}${reviewBadge ? `, ${reviewBadge.text}` : ''}${providerLabel ? `, ${providerLabel}` : ''}${account ? `, ${m.sessao_conta({ n: account.name })}` : ''}${ctxPct !== null ? `, ${m.tags_context_ring({ pct: Math.round(ctxPct) })}` : ''}, ${s.serverLabel}${s.cwd ? `, ${cwd.base}` : ''}${s.branch ? `, ${s.branch}` : ''}${gitAhead || gitBehind ? `, ${m.git_sync_titulo({ ahead: gitAhead, behind: gitBehind })}` : ''}${selected ? `, ${m.switcher_atual()}` : ''}`}
      accessibilityActions={acoesA11y}
      onAccessibilityAction={({ nativeEvent }) => {
        acao(nativeEvent.actionName);
      }}
    >
      <AskFill on={options.row_ask_fill && shownState(s) === 'awaiting_input' && !selected} />
      {fora ? <View style={[styles.faixa, { backgroundColor: theme.tokens.accent.base }]} /> : null}
      {view.mark === 'none' ? null : <View style={[styles.lead, view.mark === 'small' && styles.leadSmall]}>
        <SessionAvatar session={stateApart ? quiet : avatarSession} size={view.mark === 'small' ? 24 : 36} ctxPct={view.ring ? ctxPct : null} />
      </View>}
      <View style={styles.col}>
        <RowLines view={lines} parts={parts} flash={flash} extras={extras} firstEnd={stateEnd} plate={plateOf}
          textStyle={[styles.meta, styles.metaRest, { color: muted }]} dotStyle={[styles.meta, styles.metaSeparator, { color: muted }]}
          emptyHeight={18} base={theme.base.space[1.5]} />
        {fallen && (onReopen || onDismiss) ? (
          <View style={styles.fallenActions}>
            {onReopen ? (
              <Pressable onPress={() => onReopen(s)} style={styles.resume} hitSlop={8} accessibilityRole="button" accessibilityLabel={m.session_reopen()}>
                <Icon name="RotateCw" size={12} color={theme.tokens.text.secondary} />
                <Text style={[styles.metaTxt, { color: theme.tokens.text.primary }]}>{m.session_reopen()}</Text>
              </Pressable>
            ) : null}
            {onReopen ? (
              <Pressable onPress={() => onReopen(s, { continue: true })} style={styles.resume} hitSlop={8} accessibilityRole="button" accessibilityLabel={m.session_reopen_continue()}>
                <Icon name="Play" size={12} color={theme.tokens.text.secondary} />
                <Text style={[styles.metaTxt, { color: theme.tokens.text.primary }]}>{m.session_reopen_continue()}</Text>
              </Pressable>
            ) : null}
            {onDismiss ? (
              <Pressable onPress={() => onDismiss(s)} style={styles.resume} hitSlop={8} accessibilityRole="button" accessibilityLabel={m.session_dismiss()}>
                <Icon name="X" size={12} color={theme.tokens.text.secondary} />
                <Text style={[styles.metaTxt, { color: theme.tokens.text.primary }]}>{m.session_dismiss()}</Text>
              </Pressable>
            ) : null}
          </View>
        ) : null}
        {onResume && untracked && s.provider !== 'kimi' && s.provider !== 'pi' && s.provider !== 'omp' && s.provider !== 'antigravity' ? (
          <Pressable onPress={() => onResume(s)} style={styles.resume} accessibilityRole="button" accessibilityLabel={m.sessao_retomar()}>
            <Icon name="RotateCw" size={12} color={theme.tokens.text.secondary} />
            <Text style={[styles.metaTxt, { color: theme.tokens.text.primary }]}>{m.sessao_retomar()}</Text>
          </Pressable>
        ) : untracked ? (
          <Text style={[styles.metaTxt, { color: muted }]}>{untrackedReason(s.provider)}</Text>
        ) : null}
      </View>
      {selected ? <Icon name="Check" size={18} color={theme.tokens.accent.base} /> : null}
    </Pressable>,
  );
});

const styles = StyleSheet.create((theme) => ({
  row: { flexDirection: 'row', alignItems: 'flex-start', gap: theme.base.space[3], minHeight: 56, paddingVertical: theme.base.space[2], paddingHorizontal: theme.base.space[3] },
  compact: { paddingVertical: theme.base.space[1.5], minHeight: 44 },
  // O avatar acompanha o topo da linha para não saltar quando aparece uma pergunta.
  lead: { width: 36, alignItems: 'center', paddingTop: 1 },
  leadSmall: { width: 24, paddingTop: 0 },
  col: { flex: 1, gap: theme.base.space[0.5], minWidth: 0 },
  linha: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5], minWidth: 0 },
  nome: { fontSize: theme.base.text.base, lineHeight: 22, fontWeight: theme.base.weight.normal, flexShrink: 1 },
  nomeForte: { fontWeight: theme.base.weight.medium },
  nomeCodigo: { fontWeight: theme.base.weight.normal },
  // Quem empurra o tempo para a direita é o espaço da linha, que a pessoa pode tirar no editor.
  tempo: { paddingLeft: theme.base.space[1], flexShrink: 0, fontSize: theme.base.text.xs, fontVariant: ['tabular-nums'] },
  sub: { fontSize: theme.base.text.sm, lineHeight: 20 },
  // Na coluna ele já cabe; posto numa linha com outras peças, é o resumo que encolhe.
  subShrink: { flexShrink: 1 },
  metaRow: { flexDirection: 'row', alignItems: 'center', minWidth: 0 },
  engine: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1], minWidth: 0, flexShrink: 0 },
  engineText: { fontWeight: theme.base.weight.semibold, flexShrink: 0 },
  metaRest: { flexShrink: 1 },
  metaSeparator: { flexShrink: 0 },
  badges: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5] },
  labeled: { flexDirection: 'row', alignItems: 'center', minWidth: 0, flexShrink: 1 },
  badge: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[0.5], minWidth: 0, flexShrink: 1, paddingHorizontal: theme.base.space[1], borderWidth: 1, borderRadius: theme.base.radius.full },
  meta: { fontSize: theme.base.text.xs, lineHeight: 18 },
  metaTxt: { fontSize: theme.base.text.xs },
  chips: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[1], marginTop: theme.base.space[1] },
  branchWt: { paddingLeft: theme.base.space[0.5] },
  // O git pede ação (enviar, trazer): não encolhe, quem cede é o texto antes dele.
  gitPair: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5] },
  gitPar: { flexDirection: 'row', alignItems: 'center', gap: 1 },
  gitSync: { fontWeight: theme.base.weight.semibold, fontVariant: ['tabular-nums'] },
  // Recuada e com a faixa do grupo, como a linha de fora no app de PC.
  fora: { marginLeft: theme.base.space[2] },
  faixa: { position: 'absolute', left: 0, top: 6, bottom: 6, width: 2, borderRadius: 1 },
  release: { minHeight: 24, justifyContent: 'center' },
  resume: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1], marginTop: theme.base.space[1], minHeight: 32, alignSelf: 'flex-start' },
  fallenActions: { flexDirection: 'row', flexWrap: 'wrap', columnGap: theme.base.space[4] },
}));
