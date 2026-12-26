import { useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { ActionSheetIOS, Alert, LayoutAnimation, Platform, Pressable, RefreshControl, SectionList, Text, TextInput, View, ActivityIndicator } from 'react-native';
import { useReducedMotion } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { useRouter } from 'expo-router';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { useShallow } from 'zustand/react/shallow';
import { MenuView } from '@react-native-menu/menu';
import {
  deleteSession,
  deleteSessionForServer,
  dismissFallenSession,
  effectiveGroupBy,
  formataErro,
  groupBadges,
  groupGlobal,
  groupHideTargets,
  hideSession,
  linkedChildren,
  machineNoticeVisible,
  machinesAllDown,
  pairShownName,
  renameSession,
  setPairAccess,
  setSessionAutoContinue,
  reopenFallenSession,
  resumeSession,
  showSession,
  shownState,
  type AggSession,
  type GroupBy,
  type Server,
} from '@hangar/core';
import { ownServers, useServers } from '../../stores/servers';
import { useSessions } from '../../stores/sessions';
import { listedRows } from '../bench/listedSessions';
import { useListedRows } from './useListedRows';
import { useCoordinationBeta } from '../../stores/coordinationBeta';
import { useAparencia } from '../../stores/aparencia';
import { moveDrafts } from '../../stores/drafts';
import { beginVisualRename } from '../visual/entries';
import { HangarMark } from '../../ui/HangarMark';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { LiveVoiceChatButton } from '../voice/LiveVoiceChatButton';
import { Icon } from '../../ui/Icon';
import { toast } from '../../ui/Toast';
import { SessionRow } from './SessionRow';
import { SessionMenu } from './SessionMenu';
import type { PairAction, SessionMenuHandlers } from './sessionActions';
import { autoContinueCappedLabel } from '../../chat/SessionProblem';
import { buildSessionSections, groupLooks, groupTagEditor, HIDDEN_SECTION_ID, sectionBlocks, sessionGroupKey, withoutHiddenChildren, type SessionSection } from './sessionSections';
import { movedOrder, orderRanks, seededOrder } from './manualOrder';
import { isMachineSection, movedMachine, orderMachineSections } from './machineOrder';
import { haptic } from '../../ui/haptics';
import { setHiddenSectionOpen, useHiddenSectionOpen } from './hiddenSectionPref';
import { FilterChips, GroupBlockHeader, groupEdge, GroupLineRow, SessionSectionCard, SessionSectionHeader } from './SessionSection';
import { collapseAllKeys, filterByChip, listChips } from './listChips';
import { useRowOptions } from '../../stores/rowOptions';
import { useRowView } from '../../stores/rowLayout';
import { GroupTagSheet, type GroupTagTarget } from '../pair/GroupTagSheet';
import { PairInviteSheet, type PairTarget } from '../pair/PairInviteSheet';
import { PairAcceptSheet, type PairAcceptTarget } from '../pair/PairAcceptSheet';
import { leaveExternal } from '../pair/leaveExternal';
import { pickKey } from '../pair/groupPairs';
import { useIdentities } from '../pair/identities';
import { ConversationList } from './ConversationList';
import { NightStrip } from '../night/NightStrip';
import { DemoStrip, HelpRow } from '../demo/DemoStrip';
import { hasDemo } from '../../net/demo';
import { KeyringNotice } from './KeyringNotice';
import { LoginExpiringNotice } from './LoginExpiringNotice';
import { VaultRequests } from '../vault/VaultRequests';
import { IntegrationRequests } from '../integrations/IntegrationRequests';
import { OutboxRequests } from '../whatsapp/OutboxRequests';
import { useNoticeClock } from './useNoticeClock';
import { RenameSheet } from './RenameSheet';
import { WorktreeSheet } from '../worktrees/WorktreeSheet';
import { moveMachines } from '../machineMove/machines';
import * as m from '@hangar/core/src/paraglide/messages';
import { TourAnchor, useTourAnchor } from '../tour/TourAnchor';
import { FirstChatTutorial } from '../tutorials/FirstChatTutorial';
import { anchorsScrolled, reportTourAction, setHomeRows } from '../tour/anchors';
import { superficie } from '../../theme/superficie';

// Erro LANÇADO pelo apiFetch — já vem com mensagem pronta. O `formataErro` é pro envelope do
// corpo da resposta (o `warning` do excluir), e aplicado a um Error devolve o código cru.
const NO_SERVERS: Server[] = [];
const mensagemDe = (e: unknown): string => (e instanceof Error ? e.message : String(e));

// O formulário remonta a home ao trocar de máquina; a memória pertence à vista, não à gaveta.
const homeView = { collapsedGroups: new Set<string>() as ReadonlySet<string>, contentOffset: { x: 0, y: 0 } };

const animarSecao = () =>
  LayoutAnimation.configureNext(LayoutAnimation.create(220, LayoutAnimation.Types.easeInEaseOut, LayoutAnimation.Properties.opacity));

interface Props {
  onClose: () => void;
  onOpenServers: () => void;
  onNewConversation?: () => void;
  variant?: 'drawer' | 'home';
}

const autoContinueWrites = new Map<string, Promise<unknown>>();

export function SessionList({ onClose, onOpenServers, onNewConversation = onClose, variant = 'drawer' }: Props) {
  const home = variant === 'home';
  // O tour aponta as peças da lista da tela inicial; a da gaveta pode estar montada fora da vista.
  const searchAnchor = useTourAnchor(home ? 'list-search' : null);
  const { theme } = useUnistyles();
  const paused = useContext(WorkingMarkPaused);
  const searchInput = useRef<TextInput>(null);
  // Coberta com a busca focada, a lista pode trazer o teclado de volta. Só este campo: a tela que abriu pode já ter o dela em foco.
  useEffect(() => { if (paused) searchInput.current?.blur(); }, [paused]);
  const router = useRouter();
  const savedTodos = useServers((s) => s.servers);
  const ready = useServers((s) => s.ready);
  const rows = useListedRows();
  const loading = useSessions((s) => s.loading);
  const byServer = useSessions((s) => s.byServer);
  const loginExpiring = useSessions((s) => s.loginExpiring);
  // Antes do SecureStore resolver, usa os servidores do snapshot de boot para manter o agrupamento estável no Frame 0.
  const todos = useMemo(
    () => (!ready && savedTodos.length === 0 && byServer.length > 0 ? byServer.map((b) => b.server) : savedTodos),
    [ready, savedTodos, byServer],
  );
  const demo = hasDemo(todos);
  const liveServers = useMemo(() => ownServers(savedTodos), [savedTodos]);
  // O resumo da coordenadora na lista depende do Beta de cada servidor; os do snapshot de boot não têm token.
  useEffect(() => {
    if (!ready) return;
    for (const server of liveServers) if (!server.invite) useCoordinationBeta.getState().ensureLoaded(server);
  }, [ready, liveServers]);
  // A entrada do par de fora não é máquina desta pessoa: não conta nem aparece como servidor.
  const servers = useMemo(() => ownServers(todos), [todos]);
  const agrupar = useAparencia((s) => s.agrupar);
  const organizar = useAparencia((s) => s.organizar);
  const manualOrder = useAparencia((s) => (s.sessionOrder === 'manual' ? s.manualOrder : null));
  const ranks = useMemo(() => manualOrder && orderRanks(manualOrder), [manualOrder]);
  const machineOrder = useAparencia((s) => s.machineOrder);
  const conversas = !home && organizar === 'conversations';
  const initialHomeOffset = useRef(homeView.contentOffset).current;
  const homeList = useRef<SectionList<AggSession, SessionSection>>(null);
  const pendingHomeOffset = useRef<{ x: number; y: number } | null>(
    home && (initialHomeOffset.x !== 0 || initialHomeOffset.y !== 0) ? initialHomeOffset : null,
  );
  const restoreHomeOffset = useCallback(() => {
    const target = pendingHomeOffset.current;
    if (target) homeList.current?.getScrollResponder()?.scrollTo({ ...target, animated: false });
  }, []);
  const activeId = useServers((s) => s.activeId);
  const noticeNow = useNoticeClock(byServer);
  // Grupo entre máquinas na lista: só lê o identificador com servidores reais carregados do SecureStore
  // (servidores do snapshot de boot têm token vazio e disparariam 401 em laço).
  const crossMachine = useMemo(() => rows.some((r) => r.pair_owner || r.pair_peers?.some((p) => p.includes('::'))), [rows]);
  const { identities } = useIdentities(ready && crossMachine ? liveServers : NO_SERVERS);
  const crossBadges = useMemo(() => groupBadges(rows, identities), [rows, identities]);
  const pairGroups = useMemo(() => groupGlobal(rows, identities), [rows, identities]);
  // Filhas ligadas por pai, contadas uma vez por lista: a peça "Filhas" das linhas lê daqui.
  const childCounts = useMemo(() => {
    const counts = new Map<string, number>();
    for (const r of rows) {
      if (!r.linked_by) continue;
      const key = pickKey(r.serverId, r.linked_by);
      counts.set(key, (counts.get(key) ?? 0) + 1);
    }
    return counts;
  }, [rows]);
  const [filtro, setFiltro] = useState('');
  const [menu, setMenu] = useState<{ session: AggSession; open: boolean } | null>(null);
  const insets = useSafeAreaInsets();
  // chave `modo:id`: trocar o Agrupar por não herda o recolhido de um grupo de outro tipo
  const [recolhidos, setRecolhidos] = useState<ReadonlySet<string>>(() => home ? homeView.collapsedGroups : new Set());
  const [refreshing, setRefreshing] = useState(false);
  // guarda a sessão inteira, não o nome: dois servidores podem ter sessões de mesmo nome
  const [renomeando, setRenomeando] = useState<AggSession | null>(null);
  const [wt, setWt] = useState<{ server: Server; path: string } | null>(null);
  const [convite, setConvite] = useState<PairTarget | null>(null);
  const [aceite, setAceite] = useState<PairAcceptTarget | null>(null);
  const [tagTarget, setTagTarget] = useState<GroupTagTarget | null>(null);
  const [chip, setChip] = useState<string | null>(null);
  const rowOptions = useRowOptions((s) => s.options);
  const waitingOnTop = rowOptions.waiting_group_on_top;
  const rowView = useRowView('list');
  const deleting = useRef(new Map<string, { confirmed: boolean }>());

  // 1 stream por servidor via refcount compartilhado
  useEffect(() => {
    const release = useSessions.getState().retain();
    return () => release();
  }, []);

  // A API fala com o servidor ATIVO — uma ação numa linha de outro servidor iria pro lugar errado.
  const comServidor = useCallback((s: AggSession, fn: () => void) => {
    if (!useServers.getState().ensureActive(s.serverId)) {
      toast.erro(m.servidor_nao_existe());
      return false;
    }
    fn();
    return true;
  }, []);

  const abrir = useCallback((s: AggSession) => {
    onClose();
    router.push(`/s/${s.serverId}/${s.name}` as never);
  }, [router, onClose]);
  const abrirGit = useCallback((s: AggSession) => {
    onClose();
    router.push(`/s/${s.serverId}/${s.name}/git` as never);
  }, [router, onClose]);
  const abrirMudanca = useCallback((s: AggSession) => {
    onClose();
    router.push(`/s/${encodeURIComponent(s.serverId)}/${encodeURIComponent(s.name)}/machine-move` as never);
  }, [router, onClose]);
  // Mudar de máquina pede outra máquina do dono no app.
  const temOutraMaquina = useMemo(() => moveMachines(savedTodos).length > 1, [savedTodos]);
  // O chip da revisão decide pelo celular, sem abrir a conversa.
  const openReview = useCallback((s: AggSession) => {
    onClose();
    router.push(`/s/${encodeURIComponent(s.serverId)}/${encodeURIComponent(s.name)}/work-review` as never);
  }, [router, onClose]);
  const openScheduled = useCallback((s: AggSession) => {
    onClose();
    router.push(`/config/scheduled-tasks?server=${encodeURIComponent(s.serverId)}` as never);
  }, [router, onClose]);
  // Convite fica de fora: o backend recusa worktrees ao convidado.
  const proprios = useMemo(() => new Set(servers.filter((x) => !x.invite).map((x) => x.id)), [servers]);
  // A folha fala com o servidor da linha, não com o ativo: não precisa trocar de servidor.
  const abrirWorktree = useCallback((s: AggSession, path: string) => {
    const server = useServers.getState().servers.find((x) => x.id === s.serverId);
    if (server) setWt({ server, path });
    else toast.erro(m.servidor_nao_existe());
  }, []);

  // As filhas antes do pai, uma a uma pelo DELETE de sempre (vale em servidor antigo), sempre na máquina
  // da linha: o servidor ativo pode mudar entre um fechamento e outro. As linhas somem na hora, as que
  // falharem voltam, e as falhas vêm num aviso só no fim.
  const closeWithChildren = useCallback(async (server: Server, s: AggSession, kids: AggSession[]) => {
    const order = [...kids, s];
    for (const x of order) useSessions.getState().markDeleting(x.serverId, x.name);
    const failed: string[] = [];
    // Um aviso por sessão fechada: o da filha não esconde o do pai.
    const warnings: string[] = [];
    for (const x of order) {
      try {
        const r = await deleteSessionForServer(server, x.name);
        if (r.warning) warnings.push(formataErro(r.warning) ?? String(r.warning));
      } catch (e: unknown) {
        useSessions.getState().unmarkDeleting(x.serverId, x.name);
        failed.push(`${x.name} (${mensagemDe(e)})`);
      }
    }
    if (failed.length) toast.erro(m.session_close_children_failed({ names: failed.join(', ') }));
    if (warnings.length) toast.erro(warnings.join('\n'));
    if (!failed.length && !warnings.length) toast.ok(s.name);
  }, []);

  const excluir = useCallback(
    (s: AggSession, confirmed?: AggSession[]) => {
      const server = useServers.getState().servers.find((server) => server.id === s.serverId);
      if (server?.invite) {
        useServers.getState().remove(server.id);
        return;
      }
      const key = `${s.serverId}::${s.name}`;
      if (deleting.current.has(key)) return;
      const reservation = { confirmed: false };
      deleting.current.set(key, reservation);
      const release = () => {
        if (deleting.current.get(key) === reservation) deleting.current.delete(key);
      };
      const cancel = () => {
        if (!reservation.confirmed) release();
      };
      const close = (kids: AggSession[]) => {
        if (deleting.current.get(key) !== reservation || reservation.confirmed) return;
        reservation.confirmed = true;
        if (kids.length) {
          if (!server) {
            toast.erro(m.servidor_nao_existe());
            release();
            return;
          }
          closeWithChildren(server, s, kids).finally(release);
          return;
        }
        if (!comServidor(s, () => {
          useSessions.getState().markDeleting(s.serverId, s.name);
          deleteSession(s.name)
            .then((r) => {
              // A sessão morreu, mas um companheiro do grupo pode não ter sido avisado: o
              // motivo aparece em vez de a linha sumir calada (mesmo tratamento do desktop).
              if (r.warning) toast.erro(formataErro(r.warning) ?? String(r.warning));
              else toast.ok(s.name);
            })
            .catch((e: unknown) => {
              useSessions.getState().unmarkDeleting(s.serverId, s.name);
              toast.erro(mensagemDe(e));
            })
            .finally(release);
        })) release();
      };
      if (confirmed) {
        close(confirmed);
        return;
      }
      // Pai com filhas ligadas abertas: fechar só ele (elas param e ficam, sem pai) ou junto com elas.
      const kids = linkedChildren(useSessions.getState().rows, s);
      const cancelAction = { text: m.comum_cancelar(), style: 'cancel' as const, onPress: cancel };
      if (kids.length) {
        Alert.alert(m.sessao_excluir(), m.session_close_children_question({ name: s.name, n: kids.length }), [
          cancelAction,
          { text: m.session_close_only_this(), style: 'destructive', onPress: () => close([]) },
          { text: m.session_close_with_children({ n: kids.length }), style: 'destructive', onPress: () => close(kids) },
        ], { cancelable: true, onDismiss: cancel });
        return;
      }
      Alert.alert(m.sessao_excluir(), s.name, [
        cancelAction,
        { text: m.sessao_excluir_curto(), style: 'destructive', onPress: () => close([]) },
      ], { cancelable: true, onDismiss: cancel });
    },
    [comServidor, closeWithChildren],
  );

  const renomear = useCallback(
    (novo: string) => {
      const s = renomeando;
      setRenomeando(null);
      if (!s) return;
      comServidor(s, () => {
        const finishVisualRename = beginVisualRename(s.serverId, s.name);
        // o backend sanitiza o nome — mostra o que ficou, não o que foi digitado
        renameSession(s.name, novo)
          .then((r) => {
            toast.ok(r.name);
            useAparencia.getState().renameInOrder(pickKey(s.serverId, s.name), pickKey(s.serverId, r.name));
            finishVisualRename(r.name);
            try { moveDrafts(s.serverId, s.name, r.name); } catch (e) { toast.erro(mensagemDe(e)); }
          })
          .catch((e: unknown) => toast.erro(mensagemDe(e)))
          .finally(() => finishVisualRename());
      });
    },
    [comServidor, renomeando],
  );

  const retomar = useCallback(
    (s: AggSession) =>
      comServidor(s, () => {
        resumeSession(s.name)
          .then((r) => {
            // Vários transcripts candidatos: escolher qual é decisão de quem lê a conversa.
            if ('ambiguous' in r) toast.erro(m.sessao_retomar_qual());
            else toast.ok(s.name);
          })
          .catch((e: unknown) => toast.erro(mensagemDe(e)));
      }),
    [comServidor],
  );

  // Fala com o servidor da linha, sem trocar o ativo; a linha morta some quando a lista chega.
  // O servidor responde quando o agente sobe: o segundo toque não manda outro pedido.
  const reopening = useRef(new Set<string>());
  const reopen = useCallback((s: AggSession, opts?: { continue?: boolean }) => {
    const server = useServers.getState().servers.find((x) => x.id === s.serverId);
    if (!server) { toast.erro(m.servidor_nao_existe()); return; }
    const key = `${s.serverId}::${s.name}`;
    if (reopening.current.has(key)) return;
    reopening.current.add(key);
    reopenFallenSession(s.name, server, { ...opts, lifecycleId: s.lifecycle_id })
      .then((r) => {
        // Reabriu, mas o continue não saiu: o motivo aparece, com a frase do teto; a sessão já está de pé.
        if (opts?.continue && r?.continued === false) {
          toast.aviso(autoContinueCappedLabel(r.code) ?? m.session_reopen_continue_failed({ code: r.code ?? '' }));
        } else toast.ok(s.name);
      })
      .catch((e: unknown) => toast.erro(mensagemDe(e)))
      .finally(() => reopening.current.delete(key));
  }, []);

  // A linha muda quando a lista seguinte trouxer o `auto_continue_off` novo; só a falha avisa.
  const toggleAutoContinue = useCallback((s: AggSession, enabled: boolean) => {
    const server = useServers.getState().servers.find((x) => x.id === s.serverId && !x.invite);
    if (!server) { toast.erro(m.servidor_nao_existe()); return Promise.resolve(false); }
    // Uma gravação por vez em cada sessão, na ordem dos toques: fora de ordem, a escolha antiga gravaria por último.
    const key = pickKey(s.serverId, s.name);
    const write = (autoContinueWrites.get(key) ?? Promise.resolve()).then(() => setSessionAutoContinue(s.name, enabled, server)).then(() => true, (e: unknown) => {
      toast.erro(m.auto_continue_toggle_failed({ why: mensagemDe(e) }));
      return false;
    });
    autoContinueWrites.set(key, write);
    void write.then(() => { if (autoContinueWrites.get(key) === write) autoContinueWrites.delete(key); });
    return write;
  }, []);

  // A rota própria só dispensa a vida indicada pela linha, não a sessão já reaberta com o mesmo nome.
  const dismiss = useCallback((s: AggSession) => {
    const server = useServers.getState().servers.find((x) => x.id === s.serverId);
    if (!server) { toast.erro(m.servidor_nao_existe()); return; }
    if (reopening.current.has(`${s.serverId}::${s.name}`)) return;
    if (!s.lifecycle_id) useSessions.getState().markDeleting(s.serverId, s.name);
    dismissFallenSession(s.name, server, s.lifecycle_id).catch((e: unknown) => {
      if (!s.lifecycle_id) useSessions.getState().unmarkDeleting(s.serverId, s.name);
      toast.erro(mensagemDe(e));
    });
  }, []);

  // A marca mora no servidor da sessão, por endereço explícito: não troca a ativa. A linha muda de
  // lugar quando a lista do servidor chega, sem aviso de sucesso.
  const toggleHidden = useCallback((s: AggSession, hide: boolean) => {
    const ownServer = (id: string) => useServers.getState().servers.find((x) => x.id === id && !x.invite);
    const hideOne = () => {
      const server = ownServer(s.serverId);
      if (!server) { toast.erro(m.servidor_nao_existe()); return; }
      (hide ? hideSession : showSession)(server, s.name).catch((e: unknown) =>
        toast.erro((hide ? m.session_hide_failed : m.session_show_failed)({ error: mensagemDe(e) })));
    };
    const targets = hide ? groupHideTargets(s, listedRows(useSessions.getState().rows)) : [s];
    if (targets.length < 2) { hideOne(); return; }
    // Cada sessão é ocultada no próprio servidor; as que falharem saem num aviso só.
    const hideGroup = async () => {
      const results = await Promise.allSettled(targets.map((t) => {
        const server = ownServer(t.serverId);
        return server ? hideSession(server, t.name) : Promise.reject(new Error(m.servidor_nao_existe()));
      }));
      const failed = results.flatMap((r, i) => (r.status === 'rejected' ? [{ name: targets[i].name, error: mensagemDe(r.reason) }] : []));
      if (failed.length === 0) return;
      const reasons = [...new Set(failed.map((f) => f.error))].join('; ');
      toast.erro(`${m.session_hide_group_skipped({ names: failed.map((f) => f.name).join(', ') })}\n${reasons}`);
    };
    const onlyThis = m.session_hide_only_this();
    const wholeGroup = m.session_hide_whole_group({ n: targets.length });
    if (Platform.OS === 'ios') {
      ActionSheetIOS.showActionSheetWithOptions(
        { title: m.session_hide_group_title(), options: [onlyThis, wholeGroup, m.comum_cancelar()], cancelButtonIndex: 2 },
        (i) => { if (i === 0) hideOne(); else if (i === 1) void hideGroup(); },
      );
    } else {
      Alert.alert(m.session_hide_group_title(), undefined, [
        { text: m.comum_cancelar(), style: 'cancel' },
        { text: onlyThis, onPress: hideOne },
        { text: wholeGroup, onPress: () => void hideGroup() },
      ]);
    }
  }, []);

  // O par é desfeito e liberado no servidor PRÓPRIO, por endereço explícito: não troca a ativa.
  const fazerPar = useCallback((s: AggSession, a: PairAction) => {
    const own = (id: string) => useServers.getState().servers.find((x) => x.id === id && !x.invite);
    const server = own(s.outside?.localServerId ?? s.serverId);
    if (!server) { toast.erro(m.servidor_nao_existe()); return; }
    const sair = (alias: string, session: string) => leaveExternal(alias, session, server);
    if (a.kind === 'group') {
      router.push(`/s/${s.serverId}/${s.name}/pair` as never);
    } else if (a.kind === 'invite') {
      setConvite({ server, name: s.name, members: (s.pair_peers ?? []).filter((p) => !p.includes('::')) });
    } else if (a.kind === 'accept') {
      setAceite({ server, name: s.name, sessions: listedRows(useSessions.getState().rows).filter((r) => r.serverId === server.id) });
    } else if (a.kind === 'leave' && s.outside) {
      const { alias } = s.outside;
      const owner = pairShownName(s.outside);
      Alert.alert(m.pair_leave_outside({ dono: owner }), m.pair_leave_outside_body({ dono: owner }), [
        { text: m.comum_cancelar(), style: 'cancel' },
        { text: m.pair_leave_outside({ dono: owner }), style: 'destructive', onPress: () => sair(alias, s.name) },
      ]);
    } else if (a.kind === 'undo') {
      const { alias, session } = a.pair;
      const owner = pairShownName(a.pair);
      Alert.alert(m.pair_undo_own({ dono: owner }), m.pair_undo_anchor_body({ dono: owner }), [
        { text: m.comum_cancelar(), style: 'cancel' },
        { text: m.pair_undo_own({ dono: owner }), style: 'destructive', onPress: () => sair(alias, session) },
      ]);
    } else if (a.kind === 'release') {
      const { alias } = a.pair;
      const owner = pairShownName(a.pair);
      Alert.alert(m.pair_release({ dono: owner }), m.pair_full_confirm({ sessao: s.name, dono: owner }), [
        { text: m.comum_cancelar(), style: 'cancel' },
        { text: m.pair_release({ dono: owner }), onPress: () => {
          setPairAccess(s.name, alias, 'full', server).catch((e: unknown) => toast.erro(mensagemDe(e)));
        } },
      ]);
    }
  }, [router]);

  const onRefresh = useCallback(() => {
    setRefreshing(true);
    useSessions.getState().reconnect();
    // A reconexão é síncrona no store; damos um tick pro SSE emitir antes de parar o spinner.
    setTimeout(() => setRefreshing(false), 600);
  }, []);

  const groupBy = agrupar === 'project' ? 'project' : 'server';
  const modo = effectiveGroupBy(groupBy, servers.length);
  const busca = filtro.trim().toLowerCase();
  // Filtrar + ordenar + agrupar a lista inteira a cada render é caro, e arrastar um slider de
  // material re-renderiza todo mundo que lê o tema — inclusive esta tela.
  const hiddenOpen = useHiddenSectionOpen();
  // Aparência de cada grupo, uma vez por lista: chips, filtro, blocos e o modo Conversas leem daqui.
  const looks = useMemo(() => groupLooks(rows, pairGroups, identities), [rows, pairGroups, identities]);
  const chips = useMemo(() => (rowOptions.filter_chips && !conversas ? listChips(rows, looks) : []), [rowOptions.filter_chips, conversas, rows, looks]);
  // Chip que sumiu (etiqueta removida, máquina fora da lista) deixa de filtrar.
  const activeChip = chip && chips.some((c) => c.id === chip) ? chip : null;
  const shownRows = useMemo(() => filterByChip(rows, activeChip, looks), [rows, activeChip, looks]);
  const sections = useMemo(() => {
    const built = buildSessionSections(shownRows, hiddenOpen ? 'expanded' : 'collapsed', modo, busca, recolhidos, undefined, pairGroups, undefined, identities, looks, ranks, waitingOnTop);
    return modo === 'server' ? orderMachineSections(built, machineOrder) : built;
  }, [shownRows, hiddenOpen, busca, modo, recolhidos, pairGroups, identities, looks, ranks, machineOrder, waitingOnTop]);
  // As máquinas na ordem da tela e, para cada uma, se pode subir e descer (toque longo no cabeçalho).
  const machineIds = useMemo(() => (modo === 'server' ? sections.filter(isMachineSection).map((s) => s.id) : []), [modo, sections]);
  const machineEdges = useMemo(() => new Map(machineIds.map((id, i) => [id, [i > 0, i < machineIds.length - 1] as const])), [machineIds]);
  const shownMachines = useRef(machineIds);
  shownMachines.current = machineIds;
  const moverMaquina = useCallback((id: string, step: -1 | 1) => {
    const ap = useAparencia.getState();
    const next = movedMachine(ap.machineOrder, shownMachines.current, id, step);
    if (!next) return;
    ap.setMachineOrder(next);
    haptic.selection();
  }, []);
  // O lugar de cada sessão na seção, contando grupo como um. Na ordem manual, quem pode subir ou descer; na automática as duas ações ligam a manual.
  const places = useMemo(() => {
    const map = new Map<string, { index: number; total: number; up: boolean; down: boolean }>();
    for (const blocks of sectionBlocks(sections)) blocks.forEach((block, i) => {
      const place = { index: i + 1, total: blocks.length, up: !ranks || i > 0, down: !ranks || i < blocks.length - 1 };
      for (const key of block) map.set(key, place);
    });
    return map;
  }, [sections, ranks]);
  // Em ref: a função fica a mesma entre rodadas da lista e não redesenha as linhas.
  const moveView = useRef({ sections, rows, shownRows, hiddenOpen, modo, busca, recolhidos, pairGroups, identities, looks, waitingOnTop });
  moveView.current = { sections, rows, shownRows, hiddenOpen, modo, busca, recolhidos, pairGroups, identities, looks, waitingOnTop };
  const mover = useCallback((s: AggSession, step: -1 | 1) => {
    const { sections, rows, shownRows, hiddenOpen, modo, busca, recolhidos, pairGroups, identities, looks, waitingOnTop } = moveView.current;
    const ap = useAparencia.getState();
    const manual = ap.sessionOrder === 'manual';
    // A ordem parte da lista inteira como ela aparece (sem busca, chip nem grupo recolhido): quem ainda não tem lugar
    // ganha o que já tem na tela. Passando para a manual, o passo vale na lista já sem as seções do topo.
    const full = buildSessionSections(withoutHiddenChildren(rows), 'exclude', modo, '', new Set(), undefined, pairGroups, undefined, identities, looks, manual ? orderRanks(ap.manualOrder) : undefined, waitingOnTop);
    const order = seededOrder(ap.manualOrder, sectionBlocks(full).flat(2));
    const view = manual ? sections
      : buildSessionSections(shownRows, hiddenOpen ? 'expanded' : 'collapsed', modo, busca, recolhidos, undefined, pairGroups, undefined, identities, looks, orderRanks(order));
    const next = movedOrder(order, sectionBlocks(view), pickKey(s.serverId, s.name), step);
    // Nada andou: a lista fica como estava, sem trocar de modo.
    if (!next) return;
    ap.setManualOrder(next);
    if (!manual) ap.setSessionOrder('manual');
    haptic.selection();
  }, []);
  // O que a linha e o menu dela sabem fazer com a sessão, com as mesmas funções para o memo da linha segurar.
  const handlersOf = (item: AggSession): SessionMenuHandlers => {
    const place = places.get(pickKey(item.serverId, item.name));
    const own = proprios.has(item.serverId);
    const mine = own && !item.outside;
    return {
      onGit: abrirGit,
      onMachineMove: temOutraMaquina && mine ? abrirMudanca : undefined,
      onWorkReview: mine ? openReview : undefined,
      onExcluir: excluir,
      onRenomear: setRenomeando,
      onMove: place ? mover : undefined,
      canMoveUp: place?.up,
      canMoveDown: place?.down,
      onWorktree: own ? abrirWorktree : undefined,
      onPair: own || item.outside ? fazerPar : undefined,
      onHidden: mine ? toggleHidden : undefined,
      onAutoContinue: mine ? toggleAutoContinue : undefined,
      onScheduled: mine ? openScheduled : undefined,
    };
  };
  const openMenu = useCallback((session: AggSession) => setMenu({ session, open: true }), []);
  // Pela lista inteira, como a exclusão conta: a mostrada não traz os subagentes.
  const menuKids = useSessions(useShallow((st) => (menu ? linkedChildren(st.rows, menu.session) : [])));
  const closeMenu = useCallback(() => setMenu((x) => x && { ...x, open: false }), []);
  // A sessão do menu como está agora: a da seção traz o dono da de fora, que a lista crua não tem. Sumiu, o menu fecha.
  const menuNow = useMemo(() => {
    if (!menu) return null;
    const same = (r: AggSession) => r.serverId === menu.session.serverId && r.name === menu.session.name;
    for (const section of sections) { const hit = section.data.find(same); if (hit) return hit; }
    return menu.session.outside ? null : rows.find(same) ?? null;
  }, [menu, sections, rows]);
  const groupKeys = useMemo(() => (rowOptions.collapse_all && !conversas ? collapseAllKeys(sections, modo) : new Set<string>()), [rowOptions.collapse_all, conversas, sections, modo]);
  const allCollapsed = groupKeys.size > 0 && [...groupKeys].every((k) => recolhidos.has(k));
  // O balão da etiqueta aponta só o primeiro cabeçalho desenhado que abre a etiqueta (grupo `orq` ou só de leitura não abre).
  const firstHead = useMemo(() => {
    if (conversas) return null;
    for (const s of sections) for (const r of s.data) {
      const k = pickKey(r.serverId, r.name);
      const h = s.heads.get(k);
      if (h && groupTagEditor(h.members, proprios)) return k;
    }
    return null;
  }, [conversas, sections, proprios]);
  // A dica do relógio aponta só a primeira linha de tarefa agendada desenhada.
  const firstScheduled = useMemo(() => {
    for (const s of sections) for (const r of s.data) if (r.scheduled) return pickKey(r.serverId, r.name);
    return null;
  }, [sections]);
  // O tour conta as linhas que esta lista desenha: as seções já trazem só o que aparece (grupo recolhido é a cabeça dele).
  const drawnRows = useMemo(() => sections.reduce((n, section) => n + section.data.length, 0), [sections]);
  useEffect(() => {
    if (!home) return;
    setHomeRows(drawnRows);
    return () => setHomeRows(null);
  }, [home, drawnRows]);
  const variosServidores = servers.length > 1;

  // Sessão que entra ou sai do topo desliza para o lugar novo em vez de pular. A chave ignora a
  // busca: digitar não anima. Recolher e abrir animam no próprio toque.
  const reduced = useReducedMotion();
  const topoKey = useMemo(() => rows
    .filter((r) => !r.outside && (shownState(r) === 'awaiting_input' || r.state === 'working'))
    .map((r) => `${shownState(r)}:${r.serverId}::${r.name}`).sort().join('|'), [rows]);
  const ultimoTopo = useRef(topoKey);
  if (ultimoTopo.current !== topoKey) {
    ultimoTopo.current = topoKey;
    if (!reduced) animarSecao();
  }

  const alternarGrupo = useCallback(
    (id: string) => {
      if (!reduced) animarSecao();
      if (id === HIDDEN_SECTION_ID) { setHiddenSectionOpen(!hiddenOpen); return; }
      setRecolhidos((atual) => {
        const novo = new Set(atual);
        const chave = sessionGroupKey(modo, id);
        if (novo.has(chave)) novo.delete(chave);
        else novo.add(chave);
        if (home) homeView.collapsedGroups = novo;
        return novo;
      });
    },
    [modo, home, hiddenOpen, reduced],
  );

  // "Todas as sessões" desfaz tudo que esconde linha: filtro, chip e grupos recolhidos.
  const mostrarTodas = useCallback(() => {
    setFiltro('');
    setChip(null);
    setRecolhidos(new Set());
  }, []);

  const toggleAllGroups = useCallback(() => {
    if (!reduced) animarSecao();
    setRecolhidos((atual) => {
      const novo = new Set(atual);
      for (const k of groupKeys) if (allCollapsed) novo.delete(k); else novo.add(k);
      if (home) homeView.collapsedGroups = novo;
      return novo;
    });
  }, [groupKeys, allCollapsed, home, reduced]);

  // A etiqueta é gravada pelo servidor do membro escolhido por `groupTagEditor`; convite e sessão de fora não gravam.
  const openGroupTag = useCallback((s: AggSession, head: { gid: string; tag: GroupTagTarget['tag'] }) => {
    const server = useServers.getState().servers.find((x) => x.id === s.serverId && !x.invite);
    if (!server || s.outside) return;
    setTagTarget({ server, name: s.name, gid: head.gid, tag: head.tag });
  }, []);

  const openCosts = useCallback(() => {
    onClose();
    router.push('/costs' as never);
  }, [router, onClose]);

  const abrirConfig = useCallback(() => {
    onClose();
    router.push('/config' as never);
  }, [router, onClose]);

  const ativo = servers.find((s) => s.id === activeId) ?? null;
  const baldeAtivo = byServer.find((b) => b.server.id === activeId);
  const activeError = baldeAtivo?.error && baldeAtivo.error !== 'offline' ? baldeAtivo.error : null;
  const corAtivo = baldeAtivo?.error ? theme.tokens.status.error : baldeAtivo?.loaded ? theme.tokens.status.success : theme.tokens.text.muted;
  const rotuloAtivo = ativo
    ? baldeAtivo?.error
      ? baldeAtivo.error === 'offline' ? m.lista_servidor_offline({ label: ativo.label }) : `${ativo.label}, ${baldeAtivo.error}`
      : baldeAtivo?.loaded
        ? `${ativo.label}, ${m.native_connected()}`
        : ativo.label
    : '';

  const searchAction = <Pressable
    onPress={() => { onClose(); router.push('/search' as never); }}
    style={styles.icone}
    accessibilityRole="button" accessibilityLabel={m.switcher_buscar_conversas()}
  >
    <Icon name="Search" size={20} color={theme.tokens.text.secondary} />
  </Pressable>;

  const topo = (
    <View style={styles.topo}>
      <HangarMark size={20} color={theme.tokens.text.primary} />
      <Text style={[styles.marca, { color: theme.tokens.text.primary }]} numberOfLines={1} accessibilityRole="header">
        {m.native_brand()}
      </Text>
      <View style={styles.topoAcoes}>
        {searchAction}
        {ativo ? <LiveVoiceChatButton serverId={ativo.id} /> : null}
      </View>
    </View>
  );

  // Campo sempre à vista, como Claude/ChatGPT: buscar é o primeiro gesto de quem tem muitas sessões.
  const campoBusca = (
    <View ref={searchAnchor.ref} onLayout={searchAnchor.onLayout} collapsable={false} style={[styles.campo, { backgroundColor: superficie(theme, 0.6) }]}>
      <Icon name="Search" size={16} color={theme.tokens.text.muted} />
      <TextInput
        ref={searchInput}
        onFocus={home ? () => reportTourAction('search') : undefined}
        value={filtro}
        onChangeText={setFiltro}
        placeholder={m.lista_buscar()}
        placeholderTextColor={theme.tokens.text.muted}
        returnKeyType="search"
        autoCapitalize="none"
        autoCorrect={false}
        accessibilityLabel={m.lista_filtrar()}
        style={[styles.input, { color: theme.tokens.text.primary }]}
      />
      {filtro ? (
        <Pressable onPress={() => setFiltro('')} hitSlop={10} accessibilityRole="button" accessibilityLabel={m.lista_filtro_limpar()}>
          <Icon name="X" size={16} color={theme.tokens.text.muted} />
        </Pressable>
      ) : null}
    </View>
  );

  const rotuloAgrupar = (value: 'server' | 'project') => (value === 'server' ? m.lista_agrupar_servidor() : m.lista_agrupar_projeto());
  const groupControl = !conversas && variosServidores ? (
    <MenuView
      title={m.lista_agrupar()}
      actions={(['server', 'project'] as const).map((value) => ({ id: `group:${value}`, title: rotuloAgrupar(value), state: (groupBy === value ? 'on' : 'off') as 'on' | 'off' }))}
      onPressAction={({ nativeEvent }) => useAparencia.getState().setAgrupar(nativeEvent.event === 'group:project' ? 'project' : 'server')}
    >
      {/* Sem Pressable aqui dentro: ele roubaria o toque que abre o menu nativo. */}
      <View style={styles.icone} accessible accessibilityRole="button" accessibilityLabel={`${m.lista_agrupar()}: ${rotuloAgrupar(groupBy)}`}>
        <Icon name="ListFilter" size={20} color={theme.tokens.accent.base} />
      </View>
    </MenuView>
  ) : null;
  const collapseAllControl = !conversas && groupKeys.size ? (
    <Pressable onPress={toggleAllGroups} style={styles.icone} accessibilityRole="button"
      accessibilityLabel={allCollapsed ? m.groups_expand_all() : m.groups_collapse_all()}>
      <Icon name={allCollapsed ? 'ChevronsUpDown' : 'ChevronsDownUp'} size={20} color={theme.tokens.text.secondary} />
    </Pressable>
  ) : null;

  const termo = filtro.trim();
  const buscarDentro = termo ? (
    <Pressable
      onPress={() => { onClose(); router.push(`/search?q=${encodeURIComponent(termo)}` as never); }}
      style={({ pressed }) => [styles.dentro, { backgroundColor: superficie(theme, pressed ? 0.6 : 0.4) }]}
      accessibilityRole="button" accessibilityLabel={m.lista_buscar_dentro({ q: termo })}
    >
      <Icon name="Search" size={16} color={theme.tokens.accent.base} />
      <Text style={[styles.dentroTxt, { color: theme.tokens.accent.base }]} numberOfLines={1}>{m.lista_buscar_dentro({ q: termo })}</Text>
    </Pressable>
  ) : null;

  // `atual`: a gaveta só existe sobre a tela inicial, então "Nova conversa" é sempre o lugar atual.
  const itemNav = (icon: 'SquarePen' | 'List', label: string, onPress: () => void, contagem?: number, atual = false) => (
    <Pressable
      onPress={onPress}
      style={({ pressed }) => [styles.nav, (pressed || atual) && { backgroundColor: superficie(theme, atual ? 0.8 : 0.6) }]}
      accessibilityRole="button"
      accessibilityState={atual ? { selected: true } : undefined}
      accessibilityLabel={contagem === undefined ? label : `${label}, ${contagem}`}
    >
      <View style={styles.navIcone}>
        <Icon name={icon} size={20} color={atual ? theme.tokens.text.primary : theme.tokens.text.secondary} />
      </View>
      <Text style={[styles.navTxt, atual && styles.navAtual, { color: theme.tokens.text.primary }]} numberOfLines={1}>{label}</Text>
      {contagem === undefined ? null : <Text style={[styles.navConta, { color: theme.tokens.text.muted }]}>{contagem}</Text>}
    </Pressable>
  );

  const rodape = (
    <View style={[styles.rodape, { borderTopColor: theme.tokens.border.subtle }]}>
      {ativo ? (
        <Pressable onPress={onOpenServers} style={styles.ativo} accessibilityRole="button" accessibilityLabel={rotuloAtivo}>
          <View style={[styles.ponto, { backgroundColor: corAtivo }]} />
          <Text style={[styles.ativoTxt, { color: theme.tokens.text.secondary }]} numberOfLines={activeError ? undefined : 1}>{activeError ? `${ativo.label}: ${activeError}` : ativo.label}</Text>
        </Pressable>
      ) : <View style={styles.ativo} />}
      <Pressable onPress={openCosts} style={styles.icone} accessibilityRole="button" accessibilityLabel={m.nav_custos()}>
        <Icon name="CircleDollarSign" size={20} color={theme.tokens.text.secondary} />
      </Pressable>
      <Pressable onPress={() => router.push('/reviews' as never)} style={styles.icone} accessibilityRole="button" accessibilityLabel={m.native_review_title()}>
        <Icon name="GitPullRequest" size={20} color={theme.tokens.text.secondary} />
      </Pressable>
      <Pressable onPress={abrirConfig} style={styles.icone} accessibilityRole="button" accessibilityLabel={m.config_modal_titulo()}>
        <Icon name="Settings" size={20} color={theme.tokens.text.secondary} />
      </Pressable>
    </View>
  );

  // `noTopo`: com a busca aberta o teclado cobre a metade de baixo, e o aviso centrado sumia atrás dele.
  const vazio = (titulo: string | null, texto: string | null, noTopo = false, girando = false) => (
    <View style={[styles.empty, noTopo && styles.emptyTopo]}>
      {girando ? <ActivityIndicator animating={!paused} /> : null}
      {titulo ? <Text style={styles.emptyTitle}>{titulo}</Text> : null}
      {texto ? <Text style={styles.emptyTxt}>{texto}</Text> : null}
    </View>
  );

  const bootWaiting = !ready && rows.length === 0;
  const machineErrors = byServer.filter((bucket) => machineNoticeVisible(bucket, noticeNow));
  const machineStatus = home && !bootWaiting ? byServer.filter((bucket) => machineNoticeVisible(bucket, noticeNow) || (!bucket.error && !bucket.loaded)).map((bucket) => (
    <View key={bucket.server.id} style={styles.machineStatus}>
      {bucket.error ? (
        <Text style={styles.machineError} accessibilityRole="alert" selectable>
          {bucket.error === 'offline' ? m.lista_servidor_offline({ label: bucket.server.label }) : `${bucket.server.label}: ${bucket.error}`}
        </Text>
      ) : <Text style={styles.emptyTxt}>{`${bucket.server.label}: ${m.lista_carregando()}`}</Text>}
    </View>
  )) : null;
  const keyringNotices = byServer.filter((bucket) => bucket.keyringLocked)
    .map((bucket) => <KeyringNotice key={bucket.server.id} server={bucket.server} />);
  // Máquina com erro não mostra o aviso: o último evento dela pode estar velho.
  const loginNotices = byServer.filter((bucket) => !bucket.error && loginExpiring[bucket.server.id]?.accounts.length)
    .map((bucket) => <LoginExpiringNotice key={bucket.server.id} server={bucket.server} accounts={loginExpiring[bucket.server.id].accounts} />);

  let corpo: ReactNode;
  if (bootWaiting) corpo = vazio(null, m.comum_carregando(), false, true);
  else if ((home ? todos.length : servers.length) === 0) corpo = vazio(m.lista_nenhum_servidor(), m.lista_pareie_qr());
  else if (conversas) {
    corpo = <ConversationList header={itemNav('SquarePen', m.native_new_chat_title(), onNewConversation, undefined, true)} onClose={onClose} looks={looks} />;
  } else if (loading && (home ? sections.length === 0 : rows.length === 0)) corpo = vazio(null, m.lista_carregando(), false, true);
  else {
    corpo = (
      <SectionList
        sections={sections}
        ref={home ? homeList : undefined}
        contentOffset={home ? initialHomeOffset : undefined}
        onLayout={home ? restoreHomeOffset : undefined}
        onContentSizeChange={home ? restoreHomeOffset : undefined}
        onScroll={home ? ({ nativeEvent: { contentOffset } }) => {
          anchorsScrolled();
          const target = pendingHomeOffset.current;
          // A lista virtualizada pode ainda não ter altura para chegar à posição guardada.
          if (target && (Math.abs(contentOffset.x - target.x) >= 1 || Math.abs(contentOffset.y - target.y) >= 1)) return;
          pendingHomeOffset.current = null;
          homeView.contentOffset = contentOffset;
        } : undefined}
        onScrollBeginDrag={home ? ({ nativeEvent: { contentOffset } }) => {
          pendingHomeOffset.current = null;
          homeView.contentOffset = contentOffset;
        } : undefined}
        scrollEventThrottle={home ? 16 : undefined}
        keyExtractor={(item) => `${item.serverId}::${item.name}`}
        // Sem cabeçalho fixo: o painel é vidro, e um cabeçalho fixo transparente deixaria as linhas
        // passarem por baixo do texto dele.
        stickySectionHeadersEnabled={false}
        ListHeaderComponent={home ? null : (
          <View style={styles.navs}>
            {itemNav('SquarePen', m.native_new_chat_title(), onNewConversation, undefined, true)}
            {itemNav('List', m.native_sidebar_all_sessions(), mostrarTodas, rows.length)}
          </View>
        )}
        renderSectionHeader={({ section }) => <SessionSectionHeader section={section} onToggle={alternarGrupo}
          move={machineIds.length > 1 ? machineEdges.get(section.id) : null} onMove={moverMaquina}
          menu={(header, actions, act) => (
            <MenuView shouldOpenOnLongPress actions={actions} onPressAction={({ nativeEvent }) => act(nativeEvent.event)}>{header}</MenuView>
          )} />}
        renderItem={({ item, section, index }) => {
          const key = pickKey(item.serverId, item.name);
          const head = section.heads.get(key);
          const inGroup = section.rowGroups.get(key)?.head;
          const tagEditor = head ? groupTagEditor(head.members, proprios) : null;
          const edge = groupEdge(section, index, rowView, rowOptions.group_colors);
          return (
          <SessionSectionCard index={index} total={section.data.length} {...edge.card}>
            {head ? <GroupBlockHeader head={head} onToggle={alternarGrupo} colored={rowOptions.group_colors}
              summary={rowOptions.collapsed_summary} anchorId={home && key === firstHead ? 'group-header' : null}
              onLongPress={tagEditor ? () => openGroupTag(tagEditor, head) : undefined} /> : null}
            {head?.collapsed ? null : <GroupLineRow {...edge.line} view={rowView} compact={home}><TourAnchor id={home && section === sections[0] && index === 0 ? 'session-row' : null}><SessionRow
              session={item}
              compact={home}
              // No topo as linhas vêm de máquinas diferentes, então dizem de qual são; no bloco do grupo, a de outra máquina também.
              mostrarServidor={todos.length > 1 && (modo !== 'server' || section.id.startsWith('state:') || item.serverId !== section.id)}
              onPress={abrir}
              {...handlersOf(item)}
              onMenu={openMenu}
              onResume={retomar}
              onReopen={proprios.has(item.serverId) ? reopen : undefined}
              onDismiss={proprios.has(item.serverId) ? dismiss : undefined}
              scheduledAnchor={home && key === firstScheduled}
              crossBadgeText={crossBadges.get(pickKey(item.serverId, item.name))?.text}
              crossBadgeMachines={crossBadges.get(pickKey(item.serverId, item.name))?.machines}
              inGroup={!!inGroup}
              groupCode={inGroup?.code ?? null}
              hereServerId={activeId ?? undefined}
              childrenCount={childCounts.get(pickKey(item.serverId, item.name)) ?? 0}
            /></TourAnchor></GroupLineRow>}
          </SessionSectionCard>
          );
        }}
        ListEmptyComponent={home && (machineErrors.length || byServer.some((b) => !b.server.inviteEnded && !b.error && !b.loaded)) ? null
          : activeChip ? vazio(m.chips_empty(), null, true)
          : busca ? vazio(m.lista_vazia_filtro(), null, true)
          : machinesAllDown(byServer) ? vazio(null, m.home_machines_offline())
          : <View style={styles.empty}>
            <Text style={styles.emptyTitle}>{m.lista_nenhuma_ativa()}</Text>
            <FirstChatTutorial />
          </View>}
        ListFooterComponent={demo && !busca ? <HelpRow onLeave={onClose} /> : null}
        contentContainerStyle={styles.listContent}
        keyboardShouldPersistTaps="handled"
        keyboardDismissMode="on-drag"
        refreshControl={<RefreshControl refreshing={refreshing} onRefresh={onRefresh} />}
      />
    );
  }

  return (
    <>
      {/* Sem caixa: a lista fica direto sobre o fundo escolhido em Aparência, como no app de PC. */}
      {/* A gaveta passa por baixo da barra de status e do indicador de início: a margem segura é daqui. */}
      <View style={[styles.painel, !home && { paddingTop: insets.top + 8, paddingBottom: Math.max(insets.bottom, 8) }]}>
        {home ? null : topo}
        {conversas ? null : <View style={styles.buscaLinha}>{campoBusca}{collapseAllControl}{groupControl}</View>}
        {conversas ? null : <FilterChips chips={chips} active={activeChip} onPick={setChip} anchorId={home ? 'filter-chips' : null} />}
        {conversas ? null : buscarDentro}
        <NightStrip />
        {demo ? <DemoStrip onLeave={onClose} /> : null}
        {machineStatus}
        {keyringNotices}
        {loginNotices}
        <VaultRequests byServer={byServer} />
        <IntegrationRequests byServer={byServer} />
        <OutboxRequests byServer={byServer} />
        <View style={styles.corpo}>{corpo}</View>
        {home ? null : rodape}
      </View>
      {menu ? <SessionMenu {...handlersOf(menuNow ?? menu.session)} session={menuNow ?? menu.session} open={menu.open && !!menuNow} place={places.get(pickKey(menu.session.serverId, menu.session.name))}
        kids={menuKids} onClose={closeMenu} onDismissed={() => setMenu(null)} /> : null}
      <RenameSheet nome={renomeando?.name ?? null} onConfirmar={renomear} onFechar={() => setRenomeando(null)} />
      <WorktreeSheet server={wt?.server ?? null} path={wt?.path ?? null} onClose={() => setWt(null)} />
      <PairInviteSheet target={convite} onClose={() => setConvite(null)} />
      <PairAcceptSheet target={aceite} onClose={() => setAceite(null)} />
      <GroupTagSheet target={tagTarget} onClose={() => setTagTarget(null)} />
    </>
  );
}

const styles = StyleSheet.create((theme) => ({
  painel: { flex: 1, paddingHorizontal: theme.base.space[2] },
  machineStatus: { paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[1.5] },
  machineError: { color: theme.tokens.status.error, fontSize: theme.base.text.sm },
  // Tudo alinha na mesma coluna de 12 pt das linhas: marca, ícones da navegação e marcas de estado.
  topo: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], minHeight: 48, paddingLeft: theme.base.space[3] },
  // encolhe a marca, não os botões: com texto ampliado o nome empurrava as ações para fora
  marca: { flexShrink: 1, fontSize: theme.base.text.xl, fontWeight: theme.base.weight.bold },
  topoAcoes: { flexDirection: 'row', alignItems: 'center', marginLeft: 'auto' },
  icone: { width: 44, height: 44, alignItems: 'center', justifyContent: 'center' },
  buscaLinha: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1], marginTop: theme.base.space[1], marginBottom: theme.base.space[2] },
  campo: { flex: 1, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], paddingHorizontal: theme.base.space[3], borderRadius: theme.base.radius.lg, minHeight: 40 },
  dentro: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], minHeight: 44, paddingHorizontal: theme.base.space[3], marginBottom: theme.base.space[2], borderRadius: theme.base.radius.lg },
  dentroTxt: { flexShrink: 1, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
  input: { flex: 1, fontSize: theme.base.text.base, paddingVertical: theme.base.space[2] },
  corpo: { flex: 1 },
  listContent: { flexGrow: 1, paddingBottom: theme.base.space[2] },
  navs: { paddingBottom: theme.base.space[2], gap: theme.base.space[0.5] },
  nav: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], minHeight: 48, paddingHorizontal: theme.base.space[3], borderRadius: theme.base.radius.lg },
  navIcone: { width: 22, alignItems: 'center' },
  navTxt: { flexShrink: 1, fontSize: theme.base.text.base },
  navAtual: { fontWeight: theme.base.weight.semibold },
  navConta: { marginLeft: 'auto', fontSize: theme.base.text.xs, fontVariant: ['tabular-nums'] },
  ponto: { width: 7, height: 7, borderRadius: theme.base.radius.xs },
  rodape: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], paddingTop: theme.base.space[1], paddingLeft: theme.base.space[3], borderTopWidth: StyleSheet.hairlineWidth },
  ativo: { flex: 1, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], minWidth: 0, minHeight: 44 },
  ativoTxt: { flexShrink: 1, fontSize: theme.base.text.sm },
  empty: { flex: 1, justifyContent: 'center', alignItems: 'center', padding: theme.base.space[6], gap: theme.base.space[2] },
  emptyTopo: { flex: 0, justifyContent: 'flex-start', paddingTop: theme.base.space[4] },
  emptyTitle: { fontSize: theme.base.text.lg, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary, textAlign: 'center' },
  emptyTxt: { fontSize: theme.base.text.sm, color: theme.tokens.text.muted, textAlign: 'center' },
}));
