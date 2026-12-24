import { useEffect, useRef, useState, type ReactNode } from 'react';
import { shownState, type AggSession } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import type { IconName } from '../../ui/Icon';
import { useAfterDismiss } from '../../ui/useAfterDismiss';
import { ActionTray, TrayButtons, TrayDivider, TrayNote, TrayOption, TrayPanel, TrayRow, TrayStepper, TraySwitch, TrayText, TrayTiles, TrayTitle, type TrayTile } from '../tray/ActionTray';
import { SessionTrayHeader } from '../tray/SessionTrayHeader';
import { useSessionActions, type SessionMenuHandlers } from './sessionActions';

export type SessionMenuPage = 'menu' | 'pair' | 'close';

const NO_KIDS: AggSession[] = [];

type Content = SessionMenuHandlers & {
  session: AggSession;
  page: SessionMenuPage;
  onPage: (page: SessionMenuPage) => void;
  /** Lugar da sessão na seção dela, contando grupo como um. */
  place?: { index: number; total: number } | null;
  /** Filhas ligadas abertas: fechar pergunta se elas vão junto. */
  kids?: AggSession[];
  onClose: () => void;
  leave: (action: () => void) => void;
};

function useMenuPanel({ session: s, page, onPage, place, kids = NO_KIDS, onClose, leave, ...handlers }: Content) {
  const { actions, run, autoContinueOn } = useSessionActions(s, handlers);
  // O servidor só confirma na lista seguinte: até lá vale o que a pessoa escolheu.
  const [wanted, setWanted] = useState<boolean | null>(null);
  useEffect(() => { setWanted((w) => (w === autoContinueOn ? null : w)); }, [autoContinueOn]);
  const listed = useRef(autoContinueOn);
  listed.current = autoContinueOn;
  const lastPick = useRef(0);
  const setAutoContinue = async (next: boolean) => {
    const pick = ++lastPick.current;
    setWanted(next);
    const ok = await handlers.onAutoContinue?.(s, next);
    // Só a última escolha decide: recusada, ou já igual à lista, o interruptor volta a seguir a lista.
    if (pick === lastPick.current && (ok === false || listed.current === next)) setWanted(null);
  };
  const byId = new Map(actions.map((a) => [a.id, a]));
  const has = (id: string) => byId.has(id);
  // Com a folha saindo a ação pode deixar de valer: quem age é a regra de agora, não a do toque.
  const latestRun = useRef(run);
  latestRun.current = run;
  const act = (id: string) => leave(() => latestRun.current(id));
  const title = (id: string) => byId.get(id)?.title ?? '';

  const tile = (id: string, icon: IconName, label: string): TrayTile[] => (has(id)
    ? [{ id, icon, label, a11y: title(id), disabled: byId.get(id)?.disabled, onPress: () => act(id) }] : []);
  const tiles = [
    ...tile('rename', 'Pencil', m.ctx_renomear()),
    ...tile('git', 'GitBranch', m.sessao_git()),
    ...tile('worktree', 'Folder', m.worktree_col_worktree()),
    ...tile('hide', 'EyeOff', m.board_ocultar()),
    ...tile('show', 'Eye', m.config_aparencia_mostrar()),
  ];
  const row = (id: string, icon: IconName) => (has(id) ? [<TrayRow key={id} icon={icon} label={title(id)} onPress={() => act(id)} />] : []);
  const last = ['delete', 'stop-following', 'leave'].find(has);
  const groups: ReactNode[][] = [
    [
      ...(tiles.length ? [<TrayTiles key="tiles" tiles={tiles} />] : []),
      ...(byId.get('hide')?.disabled ? [<TrayNote key="waiting">{m.session_menu_hide_waiting()}</TrayNote>] : []),
      ...(has('move-up') && place ? [<TrayStepper key="place" icon="ArrowUpDown" label={m.session_menu_position()} index={place.index}
        value={(n) => m.session_menu_position_of({ n, total: place.total })}
        up={{ label: title('move-up'), disabled: !!byId.get('move-up')?.disabled, onPress: () => run('move-up') }}
        down={{ label: title('move-down'), disabled: !!byId.get('move-down')?.disabled, onPress: () => run('move-down') }} />] : []),
      ...(has('auto-continue') ? [<TraySwitch key="auto" icon="RefreshCw" spin label={title('auto-continue')} value={wanted ?? autoContinueOn}
        onChange={(next) => void setAutoContinue(next)} />] : []),
    ],
    [
      ...row('visual', 'Images'),
      ...row('scheduled', 'Clock'),
      ...row('machine-move', 'Laptop'),
      ...(has('pair-invite') ? [<TrayRow key="pair" icon="Users" label={m.company_share_tab_pair()} onPress={() => onPage('pair')} />] : []),
    ],
    last ? [<TrayRow key={last} icon={last === 'leave' ? 'Unlink' : 'X'} destructive
      label={last === 'delete' ? m.native_keyboard_close_session() : title(last)}
      onPress={() => (last === 'delete' ? onPage('close') : act(last))} />] : [],
  ];
  const menu = groups.filter((g) => g.length).flatMap((g, i) => (i ? [<TrayDivider key={`line:${i}`} />, ...g] : g));

  const pair = [
    <TrayText key="intro" name={s.name} text={(name) => m.session_menu_pair_intro({ name })} />,
    <TrayOption key="invite" icon="UserPlus" label={title('pair-invite')} sub={m.session_menu_invite_sub()} onPress={() => act('pair-invite')} />,
    <TrayOption key="accept" icon="Link" label={title('pair-accept')} sub={m.session_menu_accept_sub()} onPress={() => act('pair-accept')} />,
    ...actions.filter((a) => a.id.startsWith('undo:')).map((a) => <TrayRow key={a.id} icon="Unlink" label={a.title} destructive onPress={() => act(a.id)} />),
  ];

  // Fecha as filhas que a pessoa viu ao confirmar: a que nascer depois não entra.
  const close = (withKids: AggSession[]) => leave(() => handlers.onExcluir?.(s, withKids));
  const cancel = { id: 'cancel', label: m.comum_cancelar(), onPress: () => onPage('menu') };
  const closing = [
    kids.length
      ? <TrayText key="text" name={s.name} text={(name) => m.session_close_children_question({ name, n: kids.length })} />
      : <TrayText key="text" name={s.name} text={(name) => (shownState(s) === 'working' ? m.session_menu_close_working({ name }) : name)} />,
    <TrayButtons key="buttons" buttons={kids.length ? [
      { id: 'only', label: m.session_close_only_this(), destructive: true, onPress: () => close([]) },
      { id: 'children', label: m.session_close_with_children({ n: kids.length }), destructive: true, onPress: () => close(kids) },
      cancel,
    ] : [cancel, { id: 'close', label: m.sessao_excluir_curto(), destructive: true, onPress: () => close([]) }]} />,
  ];

  // A ação que levou à tela de dentro pode deixar de valer com o menu aberto: volta ao menu.
  const shown: SessionMenuPage = (page === 'pair' && has('pair-invite')) || (page === 'close' && has('delete')) ? page : 'menu';
  return {
    page: shown, sub: shown !== 'menu', onClose, onBack: () => onPage('menu'),
    header: shown === 'menu' ? <SessionTrayHeader session={s} /> : <TrayTitle>{shown === 'pair' ? m.company_share_tab_pair() : m.sessao_excluir()}</TrayTitle>,
    blocks: shown === 'menu' ? menu : shown === 'pair' ? pair : closing,
  };
}

/** Menu da sessão na lista (toque longo). Quem monta guarda a sessão até `onDismissed`. */
export function SessionMenu({ open, onDismissed, ...content }: Omit<Content, 'page' | 'onPage' | 'leave'> & { open: boolean; onDismissed: () => void }) {
  const [page, setPage] = useState<SessionMenuPage>('menu');
  const { leave, flush } = useAfterDismiss(content.onClose);
  const panel = useMenuPanel({ ...content, page, onPage: setPage, leave });
  return <ActionTray {...panel} open={open} onDismissed={() => { onDismissed(); flush(); }} />;
}

/** O mesmo conteúdo sem a folha, para a animação da novidade. */
export function SessionMenuPreview(content: Omit<Content, 'onClose' | 'leave'>) {
  const noop = () => {};
  return <TrayPanel {...useMenuPanel({ ...content, onClose: noop, leave: noop })} />;
}
