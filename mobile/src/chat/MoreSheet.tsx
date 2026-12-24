import { useRef, useState, type ReactNode } from 'react';
import { View } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import { useRouter } from 'expo-router';
import { PortsSheet } from './PortsSheet';
import type { IconName } from '../ui/Icon';
import * as m from '@hangar/core/src/paraglide/messages';
import { isEmptyBand, subagentsCountLabel } from '@hangar/core';
import { chatStore } from '../stores/chat';
import { useMods } from '../stores/mods';
import { useSessions } from '../stores/sessions';
import { useServers } from '../stores/servers';
import { useOpenSubagents } from '../stores/openSubagents';
import { moveMachines } from '../features/machineMove/machines';
import { ActionTray, TrayDivider, TrayNote, TrayOption, TrayRow, TraySwitch, TrayTiles, TrayTitle, type TrayTile } from '../features/tray/ActionTray';
import { SessionTrayHeader } from '../features/tray/SessionTrayHeader';

interface Props {
  open: boolean;
  onClose: () => void;
  serverId: string;
  name: string;
  /** Recicla o processo da sessão Claude sem terminal (relê MCP/hooks/settings). Ausente = não se aplica. */
  recarregar?: { bloqueado: boolean; onPress: () => void };
  /** Terminal ⇄ sem terminal na mesma conversa (quem tem os dois); o rótulo é o destino, tirado de `semTerminal`. */
  trocarModo?: { bloqueado: boolean; trocando?: boolean; onPress: () => void };
  /** Linha do orquestrador: sem pane nem entrada, então Terminal, resposta e anexos não têm o que abrir;
   *  o grupo é montado pelo orq, então parear à mão também sai. */
  orq?: boolean;
  /** Os itens que dependem da sessão só aparecem quando têm o que abrir: Terminal precisa de pane,
   *  Limites é da conta Codex e "Sua resposta" reabre uma pergunta que ficou pendente. */
  provider?: string | null;
  semTerminal?: boolean;
  temPergunta?: boolean;
  /** Conversa da bancada: sobra só o que não mexe na sessão medida. */
  watchOnly?: boolean;
  /** Sessão sem descrição própria, do dono: sem linha sob o nome, o caminho para escrever é este. */
  onAddDescription?: () => void;
}

type Item = {
  icon: IconName;
  label: string;
  /** Aparece embaixo do rótulo. */
  sub?: string;
  /** Só para o leitor de tela: a linha mostra o rótulo e a explicação é falada. */
  hint?: string;
  /** Nome curto na linha que leva ao grupo deste item. */
  short?: string;
  route: string;
  onPress?: () => void;
  disabled?: boolean;
};
type Page = 'menu' | 'team' | 'session';
const present = (...items: (Item | false | null | undefined)[]): Item[] => items.filter((it): it is Item => !!it);

const WATCH_ROUTES = ['search', 'mods', 'activity', 'files', 'attachments'];

export function MoreSheet({ open, onClose, serverId, name, recarregar, trocarModo, orq, provider, semTerminal, temPergunta, watchOnly, onAddDescription }: Props) {
  const router = useRouter();
  const afterDismiss = useRef<(() => void) | null>(null);
  const [page, setPage] = useState<Page>('menu');
  // `null` até o primeiro toque: a folha das portas só monta quando é aberta.
  const [portsOpen, setPortsOpen] = useState<boolean | null>(null);
  const canShare = useServers(s => s.servers.some(server => server.id === serverId && !server.invite && !server.removed));
  // Precisa de outra máquina do dono no app; mudança em curso não pede outra.
  const otherMachine = useServers(s => moveMachines(s.servers).length > 1);
  const moving = useSessions(s => !!s.rows.find(r => r.serverId === serverId && r.name === name)?.handoff);
  // Fechado, o menu não acompanha a linha, que muda a cada rodada da lista; saindo, mostra o que mostrava.
  const liveSession = useSessions(s => open ? s.rows.find(r => r.serverId === serverId && r.name === name) : undefined);
  const liveRunning = useOpenSubagents(s => open ? s.byKey[`${serverId}::${name}`]?.at(-1)?.open.count ?? 0 : 0);
  const kept = useRef({ session: liveSession, running: liveRunning });
  if (open) kept.current = { session: liveSession, running: liveRunning };
  const { session, running } = kept.current;
  const chat = chatStore(serverId, name);
  const surface = chat.use(s => s.pluginUi);
  const dead = chat.use(s => s.stateEvent?.state === 'dead');
  const visible = useMods(s => s.visible);
  const panes = surface?.panes.length ?? 0;
  const hasMods = !dead && !!surface && (!isEmptyBand(surface.above) || panes > 0);

  const go = (it: Item) => {
    // O iOS precisa concluir o fechamento antes de apresentar outra tela.
    afterDismiss.current = () => {
      if (it.onPress) it.onPress();
      else router.push(`/s/${serverId}/${name}/${it.route}` as never);
    };
    onClose();
  };

  const own = !orq && canShare;
  const tiles: TrayTile[] = present(
    orq
      ? { icon: 'PanelsTopLeft', label: m.orq_tab_title(), route: 'orchestration' }
      : { icon: 'Activity', label: m.ctx_atividade(), hint: m.more_tarefas_agentes(), route: 'activity' },
    { icon: 'Folder', label: m.arq_aba(), hint: m.ctx_repositorio(), route: 'files' },
    canShare && { icon: 'GitBranch', label: m.sessao_git(), hint: m.chat_acao_git_detalhe(), route: 'git' },
    !orq && { icon: 'Paperclip', label: m.media_title(), short: m.native_media_tab(), hint: m.more_fotos_videos_arquivos(), route: 'attachments' },
  ).filter((it) => !watchOnly || WATCH_ROUTES.includes(it.route)).map((it) => ({
    id: it.route, icon: it.icon, label: it.short ?? it.label, a11y: it.label, hint: it.hint,
    badge: it.route === 'activity' && running ? { n: running, label: subagentsCountLabel(running) } : undefined,
    onPress: () => go(it),
  }));
  const rows = present(
    { icon: 'Search', label: m.switcher_buscar_conversas(), route: 'search', onPress: () => router.push('/search' as never) },
    !orq && !semTerminal && { icon: 'Terminal', label: m.term_titulo(), hint: m.ctx_terminal(), route: 'terminal' },
    // As portas só vêm na lista do dono.
    own && { icon: 'Network', label: m.mobile_ports_menu(), hint: m.mobile_ports_menu_sub(), route: 'ports', onPress: () => setPortsOpen(true) },
    provider === 'codex' && { icon: 'Gauge', label: m.codex_limites_titulo(), hint: m.ctx_limites(), route: 'codex-limits' },
  ).filter((it) => !watchOnly || WATCH_ROUTES.includes(it.route));
  const team = watchOnly ? [] : present(
    canShare && { icon: 'Workflow', label: m.orqcfg_aba_papeis(), short: m.chat_menu_short_roles(), route: 'orchestration-team' },
    !orq && { icon: 'Users', label: m.par_titulo(), short: m.chat_menu_short_group(), hint: m.ctx_grupo(), route: 'pair' },
    own && { icon: 'Share2', label: m.compartilhar_menu(), short: m.chat_menu_short_link(), route: 'share' },
  );
  const modeBlocked = !!trocarModo?.bloqueado;
  // Os que pedem a sessão parada ficam juntos no fim, com o motivo dito uma vez.
  const idleOnly = watchOnly ? [] : present(
    // A rota é só do dono: convidado não troca o modo (como no nativo).
    own && trocarModo && {
      icon: semTerminal ? 'Terminal' : 'Cloud',
      label: semTerminal ? m.modo_abrir_no_terminal() : m.modo_continuar_sem_terminal(),
      sub: trocarModo.trocando ? m.modo_trocando() : !semTerminal && provider === 'opencode' ? m.opencode_close_terminal_sub() : undefined,
      hint: semTerminal ? m.modo_abrir_no_terminal_detalhe() : m.modo_continuar_sem_terminal_detalhe(),
      short: m.chat_menu_short_terminal(), route: 'modo', onPress: trocarModo.onPress, disabled: modeBlocked,
    },
    recarregar && {
      icon: 'RefreshCw', label: m.recarregar_sessao(), hint: m.recarregar_sessao_detalhe(), short: m.chat_menu_short_reload(),
      route: 'recarregar', onPress: recarregar.onPress, disabled: recarregar.bloqueado,
    },
  );
  const options = watchOnly ? [] : present(
    own && provider === 'claude' && { icon: 'ArrowLeftRight', label: m.bastao_menu(), hint: m.conta_mesma_conversa_sub(), short: m.chat_menu_short_account(), route: 'account' },
    own && otherMachine && !dead && !moving && { icon: 'Laptop', label: m.machine_move_title(), hint: m.machine_move_menu_sub(), short: m.chat_menu_short_machine(), route: 'machine-move' },
    { icon: 'Flag', label: m.bastao_dossie_titulo(), hint: m.bastao_dossie_sub(), short: m.chat_menu_short_summary(), route: 'bastao' },
    onAddDescription && { icon: 'Pencil', label: m.session_description_add(), short: m.chat_menu_short_description(), route: 'description', onPress: onAddDescription },
  );

  const row = (it: Item) => <TrayRow key={it.route} icon={it.icon} label={it.label} sub={it.sub} hint={it.hint} disabled={it.disabled} onPress={() => go(it)} />;
  // Grupo de um item só não vale um toque a mais: ele aparece direto no menu.
  const group = (target: Page, icon: IconName, label: string, items: Item[]) => (items.length < 2 ? items.map(row)
    : [<TrayRow key={target} icon={icon} label={label} sub={summary(items)} onPress={() => setPage(target)} />]);
  const groups = [...group('team', 'Users', m.chat_menu_team(), team), ...group('session', 'ArrowLeftRight', m.chat_menu_session(), [...options, ...idleOnly])];
  const waitsIdle = idleOnly.some((it) => it.disabled) && !trocarModo?.trocando;
  const blocks: Record<Page, ReactNode[]> = {
    menu: [
      ...(orq || !temPergunta || watchOnly ? [] : [<TrayOption key="ask" highlight icon="CircleHelp" label={m.askq_sua_resposta()}
        onPress={() => go({ icon: 'CircleHelp', label: '', route: 'ask', onPress: chat.reopenAsk })} />, <View key="ask-gap" style={styles.gap} />]),
      <TrayTiles key="tiles" tiles={tiles} />,
      ...rows.map(row),
      ...(hasMods ? [<TraySwitch key="mods" icon="PanelsTopLeft" label={m.chat_menu_mods()} value={visible} onChange={(next) => useMods.getState().setVisible(next)} />] : []),
      ...(groups.length ? [<TrayDivider key="line" />, ...groups] : []),
    ],
    team: team.map(row),
    session: [
      ...options.map(row),
      ...(idleOnly.length ? [<TrayDivider key="line" />, ...(waitsIdle ? [<TrayNote key="idle">{m.modo_so_ociosa()}</TrayNote>] : []), ...idleOnly.map(row)] : []),
    ],
  };
  const title = { menu: '', team: m.chat_menu_team(), session: m.chat_menu_session() }[page];

  return (
    <>
    {portsOpen !== null ? (
      <PortsSheet open={portsOpen} onClose={() => setPortsOpen(false)} serverId={serverId} name={name} />
    ) : null}
    <ActionTray open={open} page={page} sub={page !== 'menu'} onClose={onClose} onBack={() => setPage('menu')} blocks={blocks[page]}
      header={page !== 'menu' ? <TrayTitle>{title}</TrayTitle> : session ? <SessionTrayHeader session={session} /> : <TrayTitle>{name}</TrayTitle>}
      onDismissed={() => {
        const action = afterDismiss.current;
        afterDismiss.current = null;
        setPage('menu');
        onClose();
        action?.();
      }} />
    </>
  );
}

/** Os primeiros itens do grupo por extenso, para dar para saber o que há nele sem abrir. */
function summary(items: Item[]): string {
  const text = items.slice(0, 3).map((it) => it.short ?? it.label).join(', ');
  return text.charAt(0).toUpperCase() + text.slice(1);
}

const styles = StyleSheet.create((theme) => ({
  gap: { height: theme.base.space[2] },
}));
