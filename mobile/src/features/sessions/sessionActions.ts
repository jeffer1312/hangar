import { useMemo } from 'react';
import { isFallenSession, isOrq, pairExternals, pairShownName, worktreeLabel, type AggSession, type PairExternal } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { useWorkReviewSummary } from '../workReview/summaries';
import { useVisualStore, visualKey } from '../visual/entries';
import { isHiddenRow } from './sessionSections';

// Ações de par externo da linha: a lista decide o que cada uma faz (confirmação, servidor, folha).
export type PairAction =
  | { kind: 'invite' }
  | { kind: 'accept' }
  | { kind: 'leave' }
  | { kind: 'undo'; pair: PairExternal }
  | { kind: 'release'; pair: PairExternal }
  | { kind: 'group' };

// Recebem a sessão: a lista passa a mesma função a todas as linhas, e o memo segura o render.
export interface SessionMenuHandlers {
  onGit?: (s: AggSession) => void;
  // "Continuar em outra máquina"; ausente onde não há outra máquina do dono ou a sessão não é dele.
  onMachineMove?: (s: AggSession) => void;
  // Abre a revisão do trabalho (folha no celular); sem ela o chip é só texto.
  onWorkReview?: (s: AggSession) => void;
  // `confirmed`: a pessoa já confirmou no menu, com ou sem as filhas ligadas; ausente, a lista pergunta.
  onExcluir?: (s: AggSession, confirmed?: 'only' | 'children') => void;
  onRenomear?: (s: AggSession) => void;
  // Mover para cima (-1) ou para baixo (1) na ordem manual; `canMove*` desabilita na ponta da seção.
  onMove?: (s: AggSession, step: -1 | 1) => void;
  canMoveUp?: boolean;
  canMoveDown?: boolean;
  // Ausente em servidor de convite: o backend recusa worktrees ao convidado, e o chip é só texto.
  onWorktree?: (s: AggSession, path: string) => void;
  // Ausente em servidor de convite: lá a pessoa é convidada, não dona do par.
  onPair?: (s: AggSession, action: PairAction) => void;
  // Ocultar (true) ou mostrar (false) na lista; ausente onde a pessoa não é dona da sessão.
  onHidden?: (s: AggSession, hide: boolean) => void;
  // Interruptor do continuar sozinho (Claude e Codex); ausente onde a pessoa não é dona da sessão.
  // A promessa diz `false` quando o servidor recusou.
  onAutoContinue?: (s: AggSession, enabled: boolean) => void | Promise<boolean>;
  // Abre as tarefas agendadas na máquina da sessão; ausente onde a pessoa não é dona da sessão.
  onScheduled?: (s: AggSession) => void;
}

export interface SessionAction { id: string; title: string; disabled?: boolean; destructive?: boolean }

/** O que dá para fazer com a sessão: o menu desenha e a linha oferece ao leitor de tela, com a mesma regra. */
export function useSessionActions(s: AggSession, h: SessionMenuHandlers) {
  const { onGit, onMachineMove, onWorkReview, onExcluir, onRenomear, onMove, canMoveUp = true, canMoveDown = true, onWorktree, onPair, onHidden, onAutoContinue, onScheduled } = h;
  // O orquestrador não se renomeia nem se fecha: o backend recusa, então o menu nem oferece.
  const orq = isOrq(s);
  const fora = s.outside ?? null;
  const foraNome = fora ? pairShownName(fora) : '';
  const pares = useMemo(() => (fora ? [] : pairExternals(s)), [s, fora]);
  const reviewSummary = useWorkReviewSummary(s.serverId, s.name);
  // Sem revisão do conector, as telas guardadas (e o interruptor desligado) ainda abrem a folha pelo menu.
  // A revisão decidida sai da linha, mas a folha continua sendo dela: o item "visual" não volta por isso.
  const visualShown = useVisualStore((st) => {
    const listing = st.entries[visualKey(s.serverId, s.name)]?.listing;
    return !!listing && (listing.pairs.length > 0 || listing.enabled === false);
  }) && !reviewSummary?.badge && !fora && !!onWorkReview;
  const parAtivo = !!onPair && !orq && !fora;
  const wtPath = s.worktree_path ?? (s.worktree ? s.cwd ?? null : null);
  // Convidado não abre worktree (o backend recusa).
  const wtAcao = onWorktree && !fora && !s.worktree_gone && worktreeLabel(s) && wtPath ? wtPath : null;
  // Esperando você, a oculta voltaria na rodada seguinte da lista: ocultar fica desabilitado.
  const waiting = s.state === 'awaiting_input' || (s.pending_questions ?? 0) > 0;
  const fallen = isFallenSession(s);
  // O continuar sozinho depois de queda passageira vale para Claude e Codex.
  const autoContinue = !!onAutoContinue && !fallen && !orq && !fora && !s.serverInvite && (s.provider === 'claude' || s.provider === 'codex');
  const autoContinueOn = !s.auto_continue_off;
  const scheduledAction = !fora && !!s.scheduled && !!onScheduled;
  // Mudança já em curso, linha caída e orquestrador não se mudam (o servidor recusa).
  const canMachineMove = !!onMachineMove && !orq && !fora && !fallen && !s.serverInvite && !s.handoff;
  // A filha escondida pela opção do Beta volta por lá: o servidor não sabe dela.
  const hiddenByOption = isHiddenRow(s) && !s.hidden_from_list;
  // A sessão de fora é de outra pessoa: nem renomear, nem fechar, só sair do par.
  const actions = useMemo((): SessionAction[] => {
    if (fora) return onPair ? [{ id: 'leave', title: m.pair_leave_outside({ dono: foraNome }), destructive: true }] : [];
    // Vários pares: o dono sozinho não diz qual desfazer.
    const donoDo = (p: PairExternal) => (pares.length > 1 ? `${pairShownName(p)} · ${p.session}` : pairShownName(p));
    return [
      ...(orq || !onRenomear ? [] : [{ id: 'rename', title: m.sessao_renomear() }]),
      ...(onMove ? [
        { id: 'move-up', title: m.mobile_session_move_up(), disabled: !canMoveUp },
        { id: 'move-down', title: m.mobile_session_move_down(), disabled: !canMoveDown },
      ] : []),
      ...(onGit && s.cwd && !s.serverInvite ? [{ id: 'git', title: m.sessao_git() }] : []),
      ...(wtAcao ? [{ id: 'worktree', title: m.sessao_worktree_abrir() }] : []),
      ...(visualShown ? [{ id: 'visual', title: m.visual_section() }] : []),
      ...(scheduledAction ? [{ id: 'scheduled', title: m.scheduled_open_task() }] : []),
      ...(canMachineMove ? [{ id: 'machine-move', title: m.machine_move_title() }] : []),
      ...(parAtivo ? [
        { id: 'pair-invite', title: m.native_par_convidar() },
        { id: 'pair-accept', title: m.native_par_menu() },
        ...pares.map((p, i) => ({ id: `undo:${i}`, title: m.pair_undo_own({ dono: donoDo(p) }) })),
      ] : []),
      ...(autoContinue ? [{ id: 'auto-continue', title: m.auto_continue_toggle() }] : []),
      ...(!onHidden || hiddenByOption ? [] : s.hidden_from_list
        ? [{ id: 'show', title: m.session_show_in_list() }]
        : [{ id: 'hide', title: m.session_hide_from_list(), disabled: waiting }]),
      ...(orq || !onExcluir ? [] : [{
        id: s.serverInvite ? 'stop-following' : 'delete',
        title: s.serverInvite ? m.convite_parar() : m.sessao_excluir_curto(),
        destructive: true,
      }]),
    ];
  }, [s.cwd, s.serverInvite, s.hidden_from_list, hiddenByOption, waiting, orq, fora, foraNome, parAtivo, canMachineMove, pares, wtAcao, autoContinue, onPair, onRenomear, onGit, onExcluir, onHidden, onMove, canMoveUp, canMoveDown, visualShown, scheduledAction]);

  /** Faz a ação de `id`; ação que deixou de valer com o menu aberto não faz nada. */
  const run = (id: string) => {
    if (!actions.some((a) => a.id === id && !a.disabled)) return;
    if (id === 'rename') onRenomear?.(s);
    else if (id === 'move-up') onMove?.(s, -1);
    else if (id === 'move-down') onMove?.(s, 1);
    else if (id === 'hide') onHidden?.(s, true);
    else if (id === 'show') onHidden?.(s, false);
    else if (id === 'git') onGit?.(s);
    else if (id === 'worktree' && wtAcao) onWorktree?.(s, wtAcao);
    else if (id === 'machine-move') onMachineMove?.(s);
    else if (id === 'delete' || id === 'stop-following') onExcluir?.(s);
    else if (id === 'leave') onPair?.(s, { kind: 'leave' });
    else if (id === 'pair-invite') onPair?.(s, { kind: 'invite' });
    else if (id === 'pair-accept') onPair?.(s, { kind: 'accept' });
    else if (id === 'visual') onWorkReview?.(s);
    else if (id === 'scheduled') onScheduled?.(s);
    else if (id === 'auto-continue') void onAutoContinue?.(s, !autoContinueOn);
    else if (id.startsWith('undo:')) {
      const pair = pares[Number(id.slice(5))];
      if (pair) onPair?.(s, { kind: 'undo', pair });
    }
  };
  return { actions, run, autoContinueOn, waiting, reviewSummary };
}
