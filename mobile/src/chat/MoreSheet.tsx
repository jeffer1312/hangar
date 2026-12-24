import { useRef, useState } from 'react';
import { Pressable, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { useRouter } from 'expo-router';
import { Sheet } from '../ui/Sheet';
import { PortsSheet } from './PortsSheet';
import { Icon, type IconName } from '../ui/Icon';
import * as m from '@hangar/core/src/paraglide/messages';
import { superficie } from '../theme/superficie';
import { isEmptyBand } from '@hangar/core';
import { chatStore } from '../stores/chat';
import { useAparencia } from '../stores/aparencia';
import { useMods } from '../stores/mods';
import { useSessions } from '../stores/sessions';
import { useServers } from '../stores/servers';
import { moveMachines } from '../features/machineMove/machines';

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
  sub?: string;
  route: string;
  onPress?: () => void;
  disabled?: boolean;
};

const WATCH_ROUTES = ['search', 'tools', 'mods', 'activity', 'files', 'attachments'];

export function MoreSheet({ open, onClose, serverId, name, recarregar, trocarModo, orq, provider, semTerminal, temPergunta, watchOnly, onAddDescription }: Props) {
  const { theme } = useUnistyles();
  const router = useRouter();
  const afterDismiss = useRef<(() => void) | null>(null);
  // `null` até o primeiro toque: a folha das portas só monta quando é aberta.
  const [portsOpen, setPortsOpen] = useState<boolean | null>(null);
  const canShare = useServers(s => s.servers.some(server => server.id === serverId && !server.invite && !server.removed));
  // Precisa de outra máquina do dono no app; mudança em curso não pede outra.
  const otherMachine = useServers(s => moveMachines(s.servers).length > 1);
  const moving = useSessions(s => !!s.rows.find(r => r.serverId === serverId && r.name === name)?.handoff);
  const chat = chatStore(serverId, name);
  const surface = chat.use(s => s.pluginUi);
  const dead = chat.use(s => s.stateEvent?.state === 'dead');
  const visible = useMods(s => s.visible);
  const hideTools = useAparencia(s => s.hideTools);
  const panes = surface?.panes.length ?? 0;
  const hasMods = !dead && !!surface && (!isEmptyBand(surface.above) || panes > 0);
  const modsLabel = visible ? m.mods_celular_ocultar() : panes === 1 ? m.mods_celular_mostrar_um()
    : panes > 1 ? m.mods_celular_mostrar_paineis({ n: String(panes) }) : m.mods_celular_mostrar();

  const all: Item[] = [
    { icon: 'Search', label: m.switcher_buscar_conversas(), route: 'search', onPress: () => router.push('/search' as never) },
    ...(onAddDescription ? [{ icon: 'Pencil' as IconName, label: m.session_description_add(), route: 'description', onPress: onAddDescription }] : []),
    ...(orq ? [] : [{ icon: 'ListTree' as IconName, label: hideTools ? m.mobile_tools_show() : m.mobile_tools_hide(),
      sub: hideTools ? m.mobile_tools_show_sub() : m.mobile_tools_hide_sub(), route: 'tools', onPress: () => useAparencia.getState().setHideTools(!hideTools) }]),
    ...(hasMods ? [{ icon: 'PanelsTopLeft' as IconName, label: modsLabel, sub: m.mods_celular_sub(), route: 'mods',
      onPress: () => useMods.getState().setVisible(!visible) }] : []),
    ...(recarregar ? [{
      icon: 'RefreshCw' as IconName,
      label: m.recarregar_sessao(),
      sub: recarregar.bloqueado ? m.modo_so_ociosa() : m.recarregar_sessao_detalhe(),
      route: 'recarregar',
      onPress: recarregar.onPress,
      disabled: recarregar.bloqueado,
    }] : []),
    ...(orq || !temPergunta ? [] : [{ icon: 'CircleHelp' as IconName, label: m.askq_sua_resposta(), route: 'ask', onPress: chat.reopenAsk }]),
    ...(canShare ? [{ icon: 'Users' as IconName, label: m.orqcfg_aba_papeis(), route: 'orchestration-team' }] : []),
    orq
      ? { icon: 'PanelsTopLeft', label: m.orq_tab_title(), route: 'orchestration' }
      : { icon: 'Activity', label: m.ctx_atividade(), sub: m.more_tarefas_agentes(), route: 'activity' },
    ...(orq ? [] : [{ icon: 'Users' as IconName, label: m.par_titulo(), sub: m.ctx_grupo(), route: 'pair' }]),
    ...(!orq && canShare ? [{ icon: 'Share2' as IconName, label: m.compartilhar_menu(), route: 'share' }] : []),
    { icon: 'Folder', label: m.arq_aba(), sub: m.ctx_repositorio(), route: 'files' },
    ...(canShare ? [{ icon: 'GitBranch' as IconName, label: m.sessao_git(), sub: m.chat_acao_git_detalhe(), route: 'git' }] : []),
    ...(orq || semTerminal ? [] : [{ icon: 'Terminal' as IconName, label: m.term_titulo(), sub: m.ctx_terminal(), route: 'terminal' }]),
    // As portas só vêm na lista do dono.
    ...(!orq && canShare ? [{ icon: 'Network' as IconName, label: m.mobile_ports_menu(), sub: m.mobile_ports_menu_sub(), route: 'ports',
      onPress: () => setPortsOpen(true) }] : []),
    // A rota é só do dono: convidado não troca o modo (como no nativo).
    ...(!orq && canShare && trocarModo ? [{
      icon: (semTerminal ? 'Terminal' : 'Cloud') as IconName,
      label: semTerminal ? m.modo_abrir_no_terminal() : m.modo_continuar_sem_terminal(),
      sub: trocarModo.trocando ? m.modo_trocando() : trocarModo.bloqueado ? m.modo_so_ociosa()
        : semTerminal ? m.modo_abrir_no_terminal_detalhe()
          : provider === 'opencode' ? m.opencode_close_terminal_sub() : m.modo_continuar_sem_terminal_detalhe(),
      route: 'modo',
      onPress: trocarModo.onPress,
      disabled: trocarModo.bloqueado,
    }] : []),
    ...(orq ? [] : [{ icon: 'Paperclip' as IconName, label: m.media_title(), sub: m.more_fotos_videos_arquivos(), route: 'attachments' }]),
    ...(provider === 'codex' ? [{ icon: 'Gauge' as IconName, label: m.codex_limites_titulo(), sub: m.ctx_limites(), route: 'codex-limits' }] : []),
    ...(!orq && canShare && provider === 'claude' ? [{ icon: 'RefreshCw' as IconName, label: m.bastao_menu(), sub: m.conta_mesma_conversa_sub(), route: 'account' }] : []),
    ...(!orq && canShare && otherMachine && !dead && !moving ? [{ icon: 'Laptop' as IconName, label: m.machine_move_menu(), sub: m.machine_move_menu_sub(), route: 'machine-move' }] : []),
    { icon: 'Flag', label: m.bastao_dossie_titulo(), sub: m.bastao_dossie_sub(), route: 'bastao' },
  ];
  const items = watchOnly ? all.filter((it) => WATCH_ROUTES.includes(it.route)) : all;

  const go = (it: Item) => {
    // O iOS precisa concluir o fechamento antes de apresentar outra tela.
    afterDismiss.current = () => {
      if (it.onPress) it.onPress();
      else router.push(`/s/${serverId}/${name}/${it.route}` as never);
    };
    onClose();
  };

  return (
    <>
    {portsOpen !== null ? (
      <PortsSheet open={portsOpen} onClose={() => setPortsOpen(false)} serverId={serverId} name={name} />
    ) : null}
    <Sheet open={open} sizes={['auto']} onDismiss={() => {
      const action = afterDismiss.current;
      afterDismiss.current = null;
      onClose();
      action?.();
    }}>
      <View style={styles.inner}>
        <Text style={[styles.title, { color: theme.tokens.text.primary }]}>{m.navbar_mais_acoes()}</Text>
        {items.map((it) => (
          <Pressable
            key={it.route}
            onPress={() => go(it)}
            disabled={it.disabled}
            style={[styles.item, it.disabled ? { opacity: 0.5 } : null]}
            accessibilityRole="button"
            accessibilityLabel={it.label}
            accessibilityState={{ disabled: !!it.disabled }}
          >
            <View style={[styles.ico, { backgroundColor: superficie(theme, 0.8) }]}>
              <Icon name={it.icon} size={20} color={theme.tokens.text.secondary} />
            </View>
            <View style={styles.txt}>
              <Text style={[styles.label, { color: theme.tokens.text.primary }]}>{it.label}</Text>
              {it.sub ? <Text style={[styles.sub, { color: theme.tokens.text.muted }]} numberOfLines={1}>{it.sub}</Text> : null}
            </View>
            <Icon name="ChevronRight" size={16} color={theme.tokens.text.muted} />
          </Pressable>
        ))}
      </View>
    </Sheet>
    </>
  );
}

const styles = StyleSheet.create((theme) => ({
  inner: {
    gap: theme.base.space[1],
    padding: theme.base.space[3],
  },
  title: {
    fontSize: theme.base.text.base,
    fontWeight: theme.base.weight.semibold,
    marginBottom: theme.base.space[2],
  },
  item: {
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[3],
    minHeight: 56,
    paddingHorizontal: theme.base.space[2],
    borderRadius: theme.base.radius.md,
  },
  ico: {
    width: 36,
    height: 36,
    borderRadius: theme.base.radius.sm,
    alignItems: 'center',
    justifyContent: 'center',
  },
  txt: {
    flex: 1,
    gap: 1,
  },
  label: {
    fontSize: theme.base.text.base,
    fontWeight: theme.base.weight.semibold,
  },
  sub: {
    fontSize: theme.base.text.xs,
  },
}));
