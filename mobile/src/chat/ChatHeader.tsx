import { Pressable, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { useLocalSearchParams } from 'expo-router';
import { cwdParts, handoffBusy, isOrq, isSubagent, rotuloEstado, sessionHeaderDescription, shownState, subagentTitle, type State, type SubagentsRunning, type ThemeTokens } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { TourAnchor } from '../features/tour/TourAnchor';
import { Icon } from '../ui/Icon';
import { EdgeButton } from '../ui/EdgeButton';
import { ProviderGlyph } from '../ui/ProviderGlyph';
import { SessionAvatar } from '../features/sessions/SessionAvatar';
import { WorkingMark } from '../ui/WorkingMark';
import { LiveVoiceChatButton } from '../features/voice/LiveVoiceChatButton';
import { PairAccessChips } from '../features/pair/PairAccess';
import { childrenSpoken, useActiveChildren } from '../stores/openSubagents';
import { useSessions } from '../stores/sessions';
import { SubagentsButton } from './SubagentsButton';
import { subagentDetail } from './SubagentRow';
import { useServers } from '../stores/servers';
import { SPACE } from '../theme/scale';
import { moveMachines } from '../features/machineMove/machines';

const PILL: Record<State, keyof ThemeTokens['pill']> = {
  working: 'working',
  idle: 'idle',
  awaiting_input: 'input',
  dead: 'dead',
};

// O loop ocupa outra linha para não espremer o nome da sessão.
export function ChatHeader({
  name,
  state,
  onBack,
  onMore,
  onTitlePress,
  onHome,
  chipLoop,
  subagents = null,
  onSubagents,
  header = 'phone',
  onTogglePanel,
  panelOpen,
  onEditDescription,
}: {
  name: string;
  state: State | null;
  onBack: () => void;
  // Só quando o voltar não leva direto ao Início (pilha com mais de uma tela).
  onHome?: () => void;
  onMore: () => void;
  onTitlePress: () => void;
  chipLoop?: React.ReactNode;
  // Subagentes rodando: pílula na linha de baixo, ao lado do loop; o toque abre os agentes.
  subagents?: SubagentsRunning | null;
  onSubagents?: () => void;
  header?: 'phone' | 'tablet';
  onTogglePanel?: () => void;
  panelOpen?: boolean;
  // Só do dono com escrita: sem ela a descrição aparece, mas não se edita.
  onEditDescription?: () => void;
}) {
  const { theme } = useUnistyles();
  // Destino lido da rota e da lista: quem monta o cabeçalho não precisa repassar máquina e pasta.
  const params = useLocalSearchParams<{ server?: string | string[] }>();
  const serverId = Array.isArray(params.server) ? params.server[0] : params.server;
  // Campos soltos: a linha inteira muda de identidade a cada publicação da lista.
  const rowServerLabel = useSessions((s) => s.rows.find((r) => r.serverId === serverId && r.name === name)?.serverLabel);
  const cwd = useSessions((s) => s.rows.find((r) => r.serverId === serverId && r.name === name)?.cwd);
  // A dica da mudança de máquina só aponta o ⋯ quando o item existe lá (as mesmas condições do MoreSheet).
  const orqRow = useSessions((s) => { const r = s.rows.find((x) => x.serverId === serverId && x.name === name); return r ? isOrq(r) : true; });
  const moving = useSessions((s) => handoffBusy(s.rows.find((r) => r.serverId === serverId && r.name === name)?.handoff));
  const canMove = useServers((s) => { const own = moveMachines(s.servers); return own.length > 1 && own.some((x) => x.id === serverId); })
    && !orqRow && state !== 'dead' && !moving;
  const provider = useSessions((s) => s.rows.find((r) => r.serverId === serverId && r.name === name)?.provider);
  const engine = useSessions((s) => s.rows.find((r) => r.serverId === serverId && r.name === name)?.engine);
  const limited = useSessions((s) => s.rows.find((r) => r.serverId === serverId && r.name === name)?.limited);
  const description = useSessions((s) => {
    const row = s.rows.find((r) => r.serverId === serverId && r.name === name);
    return row ? sessionHeaderDescription(row) : null;
  });
  const serverLabel = useServers((s) => s.servers.find((x) => x.id === serverId)?.label) ?? rowServerLabel ?? '';
  const pasta = cwd ? cwdParts(cwd).base : '';
  const destino = pasta && serverLabel ? `${pasta} @ ${serverLabel}` : pasta || serverLabel;
  // Parada com opções em letras na resposta: o cabeçalho diz "Esperando você", como a lista; o chat segue vendo `idle`.
  const replied = useSessions((s) => !!s.rows.find((r) => r.serverId === serverId && r.name === name)?.awaiting_reply);
  const shown = state ? shownState({ state, awaiting_reply: replied }) : state;
  const children = useActiveChildren({ serverId: serverId ?? '', name, state });
  const corEstado = (shown && theme.tokens.pill?.[PILL[shown]]?.fg) || theme.tokens.text.muted;
  // Trabalhando, a marca girando já diz; pronta é o normal. Só o que pede atenção vira palavra, na linha de baixo.
  const aviso = shown === 'awaiting_input' || shown === 'dead' ? rotuloEstado(shown) : '';
  // Subagente fala de quem trabalha, não de onde: o voltar leva a quem o abriu, e por isso aparece também no tablet.
  const subagent = useSessions((s) => { const r = s.rows.find((x) => x.serverId === serverId && x.name === name); return r && isSubagent(r) ? r : null; });
  const title = subagent ? subagentTitle(name, subagent) : name;
  const detail = subagent ? subagentDetail(subagent) : '';
  const phone = header === 'phone';
  // No celular a descrição ocupa a largura da conversa sem deslocar os botões da linha do avatar.
  const descriptionRow = !subagent && (description || onEditDescription) ? (
    <TourAnchor id={onEditDescription ? 'session-description' : null} style={phone ? styles.phoneDescription : styles.descriptionSlot}>
      <SessionDescriptionLine text={description} onEdit={onEditDescription} phone={phone} />
    </TourAnchor>
  ) : null;
  return (
    <View style={styles.wrap}>
      <View style={[styles.bar, phone && descriptionRow != null && styles.barWithDescription]}>
        {header === 'phone' || subagent ? <EdgeButton onPress={onBack} hitSlop={8} style={styles.back}
          accessibilityLabel={subagent?.linked_by ? m.par_abrir_conversa_de({ nome: subagent.linked_by }) : m.chat_voltar_sessoes()}>
          <Icon name="ChevronLeft" size={22} color={theme.tokens.text.primary} />
        </EdgeButton> : null}
        {header === 'phone' && onHome && !subagent ? (
          <EdgeButton onPress={onHome} hitSlop={8} style={styles.back} accessibilityLabel={m.chat_ir_inicio()}>
            <Icon name="House" size={19} color={theme.tokens.text.primary} />
          </EdgeButton>
        ) : null}
        {/* Descrição fora do botão do título: dentro dele o leitor de tela não alcançava o editar. */}
        <View style={styles.tituloCol}>
        <Pressable
          onPress={onTitlePress}
          style={({ pressed }) => [styles.titulo, pressed && styles.tocado]}
          accessibilityRole="button"
          // Nome, estado e destino completos para o leitor de tela; a ação vai na dica.
          accessibilityLabel={[title, detail, shown ? `${rotuloEstado(shown)}${childrenSpoken(children)}` : '', limited ? m.sessao_limite() : '', serverLabel, cwd].filter(Boolean).join(', ')}
          accessibilityHint={m.sessao_trocar_de()}
        >
          {/* Trabalhando, a marca do Hangar girando diz mais que o logo; parada, o agente aparece. */}
          {subagent
            ? <View style={state === 'dead' && styles.apagado}><ProviderGlyph provider={subagent.provider ?? 'claude'} size={26} /></View>
            : state === 'working'
            ? <View style={styles.marca} testID="chat-working-mark"><WorkingMark size={24} color={corEstado} /></View>
            : <View style={state === 'dead' && styles.apagado}><SessionAvatar session={{ provider, engine, limited, state: shown, subagents_running: subagents?.count, helper: children?.helper }} size={30} /></View>}
          <View style={styles.textos}>
            <Text style={[styles.name, { color: theme.tokens.text.primary }]} numberOfLines={1}>
              {title}
            </Text>
            {subagent ? (
              <Text style={[styles.destino, { color: theme.tokens.text.muted }]} numberOfLines={1}>
                {aviso ? <Text style={[styles.aviso, shown === 'awaiting_input' && { color: theme.tokens.status.waiting }]}>{aviso}</Text> : null}
                {aviso ? ' · ' : ''}{detail}
              </Text>
            ) : destino || aviso ? (
              <View style={styles.subtitle}>
                {aviso || pasta ? <Text style={[styles.destino, { color: theme.tokens.text.muted }]} numberOfLines={1}>
                  {aviso ? (
                    <Text testID="chat-state-word" style={[styles.aviso, shown === 'awaiting_input' && { color: theme.tokens.status.waiting }]}>
                      {aviso}
                    </Text>
                  ) : null}
                  {aviso && destino ? ' · ' : ''}
                  {pasta}{pasta && serverLabel ? ' @ ' : ''}
                </Text> : null}
                {serverLabel ? <>
                  <View style={styles.serverIcon} accessibilityElementsHidden importantForAccessibility="no">
                    <Icon name="Monitor" size={SPACE[3]} color={theme.tokens.text.muted} />
                  </View>
                  <Text style={[styles.destino, { color: theme.tokens.text.muted }]} numberOfLines={1}>{serverLabel}</Text>
                </> : null}
              </View>
            ) : null}
          </View>
        </Pressable>
        {!phone ? descriptionRow : null}
        {serverId ? <PairAccessChips serverId={serverId} name={name} /> : null}
        </View>
        {header === 'phone' && serverId ? <LiveVoiceChatButton serverId={serverId} name={name} /> : null}
        {header === 'tablet' ? (
          <Pressable onPress={onTogglePanel} hitSlop={8} style={styles.more}
                     accessibilityRole="button" accessibilityLabel={m.ctx_painel_titulo()} accessibilityState={{ expanded: panelOpen }}>
            <Icon name="PanelRight" size={18} color={theme.tokens.text.secondary} />
          </Pressable>
        ) : null}
        <TourAnchor id={canMove ? 'chat-machine-move' : null}><TourAnchor id="chat-more">
          <Pressable
            onPress={onMore}
            hitSlop={8}
            style={styles.more}
            accessibilityRole="button"
            accessibilityLabel={m.navbar_mais_acoes()}
          >
            <Icon name="Ellipsis" size={18} color={theme.tokens.text.secondary} />
          </Pressable>
        </TourAnchor></TourAnchor>
      </View>
      {phone ? descriptionRow : null}
      {chipLoop || subagents ? <View style={[styles.chips, header === 'tablet' && !subagent && styles.chipsTablet, header === 'phone' && onHome && !subagent && styles.chipsHome]}>
        {subagents ? <SubagentsButton testID="chat-subagents-pill" variant="outlined" count={subagents.count} since={subagents.since} onPress={onSubagents} /> : null}
        {chipLoop}
      </View> : null}
    </View>
  );
}

/** Linha da descrição sob o nome; com `onEdit`, ela é o botão de editar e, vazia, convida a escrever (escondida,
 * ninguém descobria que dava). A animação da novidade usa a mesma. */
export function SessionDescriptionLine({ text, onEdit, phone = false }: { text: string | null; onEdit?: () => void; phone?: boolean }) {
  const { theme } = useUnistyles();
  const numberOfLines = phone ? 2 : 1;
  const hitSlop = phone ? undefined : { bottom: 20 };
  if (!text) {
    if (!onEdit) return null;
    return (
      <Pressable onPress={onEdit} hitSlop={hitSlop}
                 style={({ pressed }) => [styles.description, phone && styles.phoneEdit, styles.descriptionAdd, pressed && styles.tocado]}
                 accessibilityRole="button" accessibilityLabel={m.session_description_add()}>
        <Icon name="Pencil" size={12} color={theme.tokens.text.muted} />
        <Text style={[styles.descriptionText, { color: theme.tokens.text.muted }]} numberOfLines={1}>{m.session_description_add()}</Text>
      </Pressable>
    );
  }
  const label = `${m.session_description_aria()}, ${text}`;
  return onEdit ? (
    <Pressable onPress={onEdit} hitSlop={hitSlop}
               style={({ pressed }) => [styles.description, phone && styles.phoneEdit, pressed && styles.tocado]}
               accessibilityRole="button" accessibilityLabel={label}>
      <Text style={[styles.descriptionText, { color: theme.tokens.text.muted }]} numberOfLines={numberOfLines}>{text}</Text>
    </Pressable>
  ) : (
    <Text style={[styles.descriptionText, { color: theme.tokens.text.muted }]} numberOfLines={numberOfLines}
          accessibilityLabel={label}>{text}</Text>
  );
}

const styles = StyleSheet.create((theme) => ({
  wrap: {
    borderBottomWidth: 1,
    borderBottomColor: theme.tokens.border.subtle,
  },
  bar: {
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[1],
    paddingHorizontal: theme.base.space[1],
    paddingVertical: theme.base.space[1],
    minHeight: 48,
  },
  barWithDescription: { paddingBottom: 0 },
  phoneDescription: { paddingHorizontal: theme.base.space[4], minHeight: 24, justifyContent: 'center' },
  // Linha discreta do loop, alinhada ao nome (depois do ‹ e da marca).
  chips: {
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[2],
    paddingLeft: theme.base.space[10] * 2 + theme.base.space[2] + theme.base.space[0.5], // coluna do nome: recuo + ‹ + avatar + vãos
    paddingRight: theme.base.space[2],
    paddingBottom: theme.base.space[1],
  },
  tituloCol: { flex: 1, minWidth: 0 },
  // Sob pasta e máquina, na coluna do nome: recuo do título + avatar + vão.
  descriptionSlot: { minWidth: 0, paddingLeft: theme.base.space[1] + 30 + theme.base.space[2], marginTop: -theme.base.space[1] },
  // A âncora do tour limita o hitSlop, então o botão do celular reserva o alvo todo.
  phoneEdit: { minHeight: 44, minWidth: 44 },
  description: { alignSelf: 'flex-start', maxWidth: '100%', minHeight: 24, justifyContent: 'center', borderRadius: theme.base.radius.sm },
  // Vazia: o convite fica mais apagado que uma descrição de verdade.
  descriptionAdd: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1], opacity: 0.7 },
  descriptionText: { fontSize: theme.base.text.xs },
  chipsTablet: { paddingLeft: theme.base.space[10] + theme.base.space[1] + theme.base.space[0.5] },
  chipsHome: { paddingLeft: theme.base.space[10] * 3 + theme.base.space[2] + theme.base.space[0.5] },
  marca: { width: 30, height: 30, alignItems: 'center', justifyContent: 'center' },
  titulo: {
    flexShrink: 1,
    minWidth: 0,
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[2],
    minHeight: 44,
    paddingHorizontal: theme.base.space[1],
    borderRadius: theme.base.radius.md,
  },
  textos: {
    flex: 1,
    minWidth: 0,
    justifyContent: 'center',
  },
  destino: {
    fontSize: theme.base.text.xxs,
    flexShrink: 1,
  },
  subtitle: { flexDirection: 'row', alignItems: 'center', minWidth: 0 },
  serverIcon: { flexShrink: 0, marginRight: theme.base.space[0.5] },
  tocado: {
    backgroundColor: theme.tokens.bg.hover,
  },
  back: {
    width: 40,
    height: 44,
    alignItems: 'center',
    justifyContent: 'center',
  },
  name: {
    fontSize: theme.base.text.base,
    fontWeight: theme.base.weight.semibold,
  },
  aviso: {
    fontWeight: theme.base.weight.medium,
  },
  apagado: {
    opacity: 0.5,
  },
  more: {
    width: 44,
    height: 44,
    alignItems: 'center',
    justifyContent: 'center',
  },
}));
