import type { ReactNode } from 'react';
import { ActionSheetIOS, Platform, Pressable, ScrollView, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { Icon } from '../../ui/Icon';
import { superficie } from '../../theme/superficie';
import { GroupGlyph } from '../pair/GroupGlyph';
import { MACHINE_ICON_NAME } from '../tags/tagVisuals';
import { withAlpha } from '../config/colors';
import { groupColor, shownState, TAG_COLOR_HEX, type AggSession, type RowMark, type RowViewLayout } from '@hangar/core';
import { StateDot } from '../../ui/StateDot';
import { useTourAnchor } from '../tour/TourAnchor';
import { haptic } from '../../ui/haptics';
import { groupLineOf, HIDDEN_SECTION_ID, type GroupHead, type GroupLine, type SessionSection } from './sessionSections';
import type { ListChip } from './listChips';
import * as m from '@hangar/core/src/paraglide/messages';

/** Quantas esperam a pessoa, no cabeçalho da seção e do grupo. */
function WaitingCount({ n }: { n: number }) {
  const { theme } = useUnistyles();
  const color = theme.tokens.status.waiting;
  return <View testID="waiting-count" style={[styles.badge, styles.waitingCount, { backgroundColor: withAlpha(color, 0.16) }]}>
    <Icon name="MessageCircle" size={11} color={color} filled />
    <Text style={[styles.count, styles.tagText, { color }]}>{n}</Text>
  </View>;
}

export type HeaderAction = { id: 'machine-up' | 'machine-down'; title: string; image?: string; attributes?: { disabled: boolean } };

// `move`: no cabeçalho de máquina, se ela pode subir e descer; o toque longo abre "Mover para cima/baixo" (`onMove`).
// `menu` embrulha o cabeçalho no menu nativo do Android; vem de fora para esta peça, que as animações reaproveitam, não carregar o módulo nativo.
export function SessionSectionHeader({ section, onToggle, move = null, onMove, menu, home = false }: {
  home?: boolean;
  section: SessionSection; onToggle: (id: string) => void; move?: readonly [boolean, boolean] | null; onMove?: (id: string, step: -1 | 1) => void;
  menu?: (header: ReactNode, actions: HeaderAction[], act: (id: string) => void) => ReactNode;
}) {
  const { theme } = useUnistyles();
  if (!section.label) return null;
  const color = section.id === 'state:awaiting_input' ? theme.tokens.status.waiting
    : section.id === 'state:working' ? theme.tokens.pill.working.fg
      : section.color ?? theme.tokens.text.muted;
  const actions: HeaderAction[] = move && onMove ? [
    { id: 'machine-up', title: m.mobile_machine_order_up(), image: Platform.select({ ios: 'arrow.up' }), ...(move[0] ? {} : { attributes: { disabled: true } }) },
    { id: 'machine-down', title: m.mobile_machine_order_down(), image: Platform.select({ ios: 'arrow.down' }), ...(move[1] ? {} : { attributes: { disabled: true } }) },
  ] : [];
  const act = (id: string) => {
    if (id === 'machine-up') onMove?.(section.id, -1);
    else if (id === 'machine-down') onMove?.(section.id, 1);
  };
  // iOS: a folha de ações abre pelo toque longo, como na linha da sessão; Android usa o menu nativo.
  const openIOS = () => {
    haptic.selection();
    ActionSheetIOS.showActionSheetWithOptions({
      title: section.label,
      options: [...actions.map((a) => a.title), m.comum_cancelar()],
      cancelButtonIndex: actions.length,
      disabledButtonIndices: actions.flatMap((a, i) => (a.attributes?.disabled ? [i] : [])),
    }, (i) => { if (i < actions.length) act(actions[i].id); });
  };
  const awaiting = section.awaiting > 0 ? `, ${section.awaiting} ${m.estado_aguardando()}` : '';
  const toggleHint = section.collapsed ? m.sessao_expandir() : m.sessao_recolher();
  const header = (
    <Pressable onPress={() => onToggle(section.id)} style={[styles.group, home && styles.homeGroup]}
      // no-op no Android: soltar o dedo depois do toque longo que abriu o menu não recolhe a seção
      onLongPress={actions.length ? (Platform.OS === 'ios' ? openIOS : () => {}) : undefined}
      accessibilityRole="button" accessibilityLabel={`${section.label}, ${section.total} ${m.lista_sessoes_plural()}${awaiting}`}
      accessibilityState={{ expanded: !section.collapsed }}
      accessibilityHint={actions.length ? `${toggleHint}. ${m.mobile_machine_order_hint()}` : toggleHint}
      accessibilityActions={actions.length ? actions.filter((a) => !a.attributes?.disabled).map((a) => ({ name: a.id, label: a.title })) : undefined}
      onAccessibilityAction={actions.length ? ({ nativeEvent }) => act(nativeEvent.actionName) : undefined}>
      <View style={[styles.dot, { backgroundColor: color }]} />
      <Text accessibilityRole="header" style={[styles.label, home && styles.homeLabel, { color: home ? theme.tokens.text.secondary : theme.tokens.text.primary }]} numberOfLines={1}>{section.label}</Text>
      {awaiting ? <WaitingCount n={section.awaiting} /> : null}
      {/* "Ocultas (N)" já traz a contagem no nome. */}
      {section.id === HIDDEN_SECTION_ID ? null : <View style={[styles.badge, { backgroundColor: superficie(theme, 0.5) }]}>
        <Text style={[styles.count, { color: theme.tokens.text.muted }]}>{section.total}</Text>
      </View>}
      <View style={styles.arrow}>
        <Icon name={section.collapsed ? 'ChevronRight' : 'ChevronDown'} size={12} color={theme.tokens.text.muted} />
      </View>
    </Pressable>
  );
  if (!actions.length || Platform.OS === 'ios' || !menu) return header;
  return menu(header, actions, act);
}

/** Cor do grupo como hex: a da etiqueta, senão a automática pelo gid. */
export const groupHex = (head: Pick<GroupHead, 'gid' | 'tag'>) => TAG_COLOR_HEX[groupColor(head.gid, head.tag)];

// Abre o bloco do grupo dentro da seção: rótulo (tarefa ou nomes) e, entre máquinas, quantas são.
// Recolhido, quem espera resposta continua contado no cabeçalho. `colored`: "Cor por grupo" no ícone e no código;
// `summary`: uma bolinha por membro no recolhido; `onLongPress`: abre a etiqueta do grupo.
export function GroupBlockHeader({ head, onToggle, colored = false, summary = false, onLongPress, anchorId = null, home = false }: {
  home?: boolean;
  head: GroupHead; onToggle: (id: string) => void; colored?: boolean; summary?: boolean; onLongPress?: () => void; anchorId?: string | null;
}) {
  const { theme } = useUnistyles();
  const anchor = useTourAnchor(anchorId);
  const muted = theme.tokens.text.muted;
  const tint = colored ? groupHex(head) : null;
  const tagLabel = head.tag?.label ?? null;
  const tagHexColor = groupHex(head);
  const code = tint && head.code && head.label.startsWith(head.code) ? head.code : null;
  const states = head.members.map((r) => shownState(r));
  const count = (state: AggSession['state']) => states.filter((s) => s === state).length;
  const summaryLabel = m.group_collapsed_summary({ working: count('working'), waiting: count('awaiting_input'), idle: count('idle') });
  const machines = head.machines > 1 ? m.grupo_selo_maquinas({ n: head.machines }) : null;
  const awaiting = head.awaiting > 0 ? `${head.awaiting} ${m.estado_aguardando()}` : null;
  const showSummary = summary && head.collapsed;
  // Quando o título lista sessões de várias máquinas, a última divide a linha com os contadores.
  const split = home && machines && !head.code && !head.members.some((row) => row.pair_task?.trim()) ? head.label.lastIndexOf(', ') : -1;
  const prefix = split > 0 ? head.label.slice(0, split + 1) : null;
  const title = (
    <Text accessibilityRole="header" style={[styles.groupHeadLabel, home && styles.homeGroupLabel, { color: home ? muted : theme.tokens.text.primary }]} numberOfLines={home ? undefined : 2}>
      {code ? <Text style={{ color: tint ?? undefined }}>{code}</Text> : null}{prefix ? head.label.slice(split + 2) : code ? head.label.slice(code.length) : head.label}
    </Text>
  );
  const counters = (
    <>
      {tagLabel ? <View style={[styles.tag, { borderColor: tagHexColor }]}>
        <Text style={[styles.count, styles.tagText, { color: tagHexColor }]} numberOfLines={1}>{tagLabel}</Text>
      </View> : null}
      {/* O resumo é dito no rótulo do cabeçalho; as bolinhas não viram um foco à parte. */}
      {showSummary ? <View style={styles.summary} accessible={false} importantForAccessibility="no-hide-descendants">
        {states.map((state, i) => state ? <StateDot key={i} state={state} size={6} /> : null)}
      </View> : null}
      {machines ? <Text style={[styles.count, { color: muted }]} numberOfLines={1}>{machines}</Text> : null}
      {head.awaiting > 0 ? <WaitingCount n={head.awaiting} /> : null}
      <View style={[styles.badge, { backgroundColor: superficie(theme, 0.5) }]}>
        <Text style={[styles.count, { color: muted }]}>{head.size}</Text>
      </View>
    </>
  );
  return (
    <View ref={anchor.ref} onLayout={anchor.onLayout} collapsable={false}>
    <Pressable onPress={() => onToggle(head.id)} onLongPress={onLongPress} style={[styles.groupHead, home && styles.homeHead]} accessibilityRole="button"
      accessibilityLabel={[m.par_grupo_titulo({ n: head.size }), head.label, tagLabel, showSummary ? summaryLabel : null, machines, awaiting].filter(Boolean).join(', ')}
      accessibilityState={{ expanded: !head.collapsed }}
      accessibilityHint={head.collapsed ? m.sessao_expandir() : m.sessao_recolher()}
      accessibilityActions={onLongPress ? [{ name: 'tag', label: m.group_tag_menu() }] : undefined}
      onAccessibilityAction={onLongPress ? ({ nativeEvent }) => { if (nativeEvent.actionName === 'tag') onLongPress(); } : undefined}>
      <GroupGlyph size={14} color={tint ?? muted} />
      {home ? <View style={styles.homeTitle}>
        {prefix ? <Text style={[styles.homeGroupLabel, { color: muted }]}>{prefix}</Text> : null}
        <View style={styles.homeTitleBottom}>
          {title}
          <View style={styles.homeCounters}>{counters}</View>
        </View>
      </View> : <>{title}{counters}</>}
      <View style={styles.arrow}>
        <Icon name={head.collapsed ? 'ChevronRight' : 'ChevronDown'} size={12} color={muted} />
      </View>
    </Pressable>
    </View>
  );
}

// `stripe`: cor do grupo do membro; cada cartão pinta a sua parte e a faixa sai contínua do cabeçalho ao último.
// `nested`: a linha é recuada (`GroupLineRow`), e o separador recua junto.
export function SessionSectionCard({ index, total, children, stripe = null, nested = false, homeMark }: { homeMark?: RowMark; index: number; total: number; children: ReactNode; stripe?: string | null; nested?: boolean }) {
  const { theme } = useUnistyles();
  return (
    <View style={[styles.card, { backgroundColor: superficie(theme, 0.4) }, index === 0 && styles.first,
      index === total - 1 && styles.last]}>
      {stripe ? <View testID="group-stripe" pointerEvents="none" style={[styles.stripe, { backgroundColor: stripe }]} /> : null}
      {index > 0 ? <View style={[styles.divider, nested && styles.dividerNested, homeMark && { marginLeft: HOME_TEXT_START[homeMark] }, { backgroundColor: theme.tokens.border.subtle }]} /> : null}
      {children}
    </View>
  );
}

/** Como a linha `index` da seção se liga ao grupo dela: o que vai no cartão (`SessionSectionCard`) e na árvore (`GroupLineRow`). */
export function groupEdge(section: SessionSection, index: number, view: Pick<RowViewLayout, 'groupLines'>, colored: boolean) {
  const session = section.data[index];
  const key = `${session.serverId}::${session.name}`;
  const first = section.heads.has(key);
  const own = section.rowGroups.get(key)?.head;
  const line = groupLineOf(section, index);
  const strip = view.groupLines === 'strip';
  return {
    card: { nested: !!line && !first && !strip, stripe: strip && colored && own ? groupHex(own) : null },
    line: { line: line?.line ?? null, first, color: colored && line ? groupHex(line.head) : null },
  };
}

const GROUP_INDENT = 24;
const HOME_TEXT_START: Record<RowMark, number> = { large: 60, small: 48, none: 12 };
// O eixo do ícone do cabeçalho do grupo: a linha desce dele.
const LINE_LEFT = 18;
const LINE_WIDTH = 1.5;
const LINE_CURVE = 7;
/** Do alto do conteúdo da linha ao meio da marca (ou do nome, sem marca): é onde a curva chega. */
const MARK_MIDDLE: Record<RowMark, number> = { large: 19, small: 12, none: 11 };

/**
 * Membro do grupo recuado, com a parte dele da árvore: cada linha da lista virtualizada desenha só o próprio trecho, e
 * os trechos se encontram na emenda. `first`: logo abaixo do cabeçalho, a linha sobe até perto do ícone dele.
 * Em `strip` ou fora de grupo (`line` nulo), a linha sai como veio.
 */
export function GroupLineRow({ line, view, color = null, first = false, compact = false, children, home = false }: {
  home?: boolean;
  line: GroupLine | null; view: Pick<RowViewLayout, 'groupLines' | 'mark'>; color?: string | null; first?: boolean; compact?: boolean; children: ReactNode;
}) {
  const { theme } = useUnistyles();
  if (!line || view.groupLines === 'strip') return <>{children}</>;
  const tree = view.groupLines === 'tree';
  const ink = color ?? theme.tokens.border.strong;
  // O separador entre as linhas fica no meio do caminho: a curva começa por cima dele.
  const top = first ? -theme.base.space[2] : -StyleSheet.hairlineWidth;
  const middle = theme.base.space[home ? 1 : compact ? 1.5 : 2] + MARK_MIDDLE[view.mark];
  return (
    <View style={home ? styles.homeMember : styles.member}>
      {tree && line !== 'through' ? <View testID="group-tree-elbow" pointerEvents="none" style={[styles.elbow, home && styles.homeElbow, { borderColor: ink, top, height: middle - top }]} /> : null}
      {/* Começa onde a curva se separa: a cor neutra é translúcida e escureceria na sobreposição. */}
      {tree && line !== 'last' ? <View testID="group-tree-line" pointerEvents="none" style={[styles.trunk, home && styles.homeTrunk, { backgroundColor: ink, top: line === 'through' ? top : middle - LINE_CURVE }]} /> : null}
      {children}
    </View>
  );
}

/** Chips embaixo da busca: tocar filtra, tocar de novo limpa. */
export function FilterChips({ chips, active, onPick, anchorId = null }: {
  chips: ListChip[]; active: string | null; onPick: (id: string | null) => void; anchorId?: string | null;
}) {
  const { theme } = useUnistyles();
  const anchor = useTourAnchor(chips.length ? anchorId : null);
  if (!chips.length) return null;
  return (
    <View ref={anchor.ref} onLayout={anchor.onLayout} collapsable={false}>
    <ScrollView horizontal showsHorizontalScrollIndicator={false} contentContainerStyle={styles.chips} keyboardShouldPersistTaps="handled">
      {chips.map((chip) => {
        const on = chip.id === active;
        return (
          <Pressable key={chip.id} onPress={() => { haptic.selection(); onPick(on ? null : chip.id); }} hitSlop={{ top: 6, bottom: 6 }}
            accessibilityRole="button" accessibilityLabel={m.chips_filter_by({ name: chip.label })} accessibilityState={{ selected: on }}
            style={[styles.chip, { borderColor: on ? chip.color : theme.tokens.border.subtle, backgroundColor: on ? superficie(theme, 0.8) : 'transparent' }]}>
            {chip.kind === 'tag' ? <View style={[styles.chipDot, { backgroundColor: chip.color }]} />
              : <Icon name={chip.icon ? MACHINE_ICON_NAME[chip.icon] : 'Monitor'} size={12} color={chip.color} />}
            <Text style={[styles.count, { color: theme.tokens.text.primary }]} numberOfLines={1}>{chip.label}</Text>
          </Pressable>
        );
      })}
    </ScrollView>
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  group: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], minHeight: 44, paddingTop: theme.base.space[3], paddingBottom: theme.base.space[1.5], paddingHorizontal: theme.base.space[1.5], backgroundColor: 'transparent' },
  homeGroup: { paddingVertical: theme.base.space[1.5] },
  homeLabel: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold },
  homeHead: { paddingVertical: theme.base.space[1], minHeight: 44 },
  homeTitle: { flex: 1, minWidth: 0 },
  homeGroupLabel: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
  homeTitleBottom: { flexDirection: 'row', flexWrap: 'wrap', alignItems: 'center', columnGap: theme.base.space[1.5] },
  homeCounters: { flexDirection: 'row', flexWrap: 'wrap', alignItems: 'center', gap: theme.base.space[1.5], maxWidth: '100%', marginLeft: 'auto' },
  homeMember: { paddingLeft: theme.base.space[3] },
  homeElbow: { left: theme.base.space[1.5], width: theme.base.space[2] },
  homeTrunk: { left: theme.base.space[1.5] },
  label: { flexShrink: 1, fontSize: theme.base.text.lg, fontWeight: theme.base.weight.bold },
  dot: { width: 7, height: 7, borderRadius: theme.base.radius.xs },
  badge: { paddingHorizontal: theme.base.space[1.5], paddingVertical: theme.base.space[0.5], borderRadius: theme.base.radius.full },
  waitingCount: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[0.5] },
  count: { fontSize: theme.base.text.xs, fontVariant: ['tabular-nums'] },
  arrow: { marginLeft: 'auto' },
  groupHead: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5], minHeight: 44, paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[2] },
  groupHeadLabel: { flexShrink: 1, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  card: { overflow: 'hidden' },
  first: { borderTopLeftRadius: theme.base.radius.lg, borderTopRightRadius: theme.base.radius.lg },
  last: { borderBottomLeftRadius: theme.base.radius.lg, borderBottomRightRadius: theme.base.radius.lg },
  // O separador começa na coluna do texto, como nas listas do iOS.
  divider: { height: StyleSheet.hairlineWidth, marginLeft: theme.base.space[10] + theme.base.space[1.5] },
  dividerNested: { marginLeft: theme.base.space[10] + theme.base.space[1.5] + GROUP_INDENT },
  stripe: { position: 'absolute', left: 0, top: 0, bottom: 0, width: 3 },
  member: { paddingLeft: GROUP_INDENT },
  elbow: { position: 'absolute', left: LINE_LEFT, width: 13, borderLeftWidth: LINE_WIDTH, borderBottomWidth: LINE_WIDTH, borderBottomLeftRadius: LINE_CURVE },
  trunk: { position: 'absolute', left: LINE_LEFT, bottom: 0, width: LINE_WIDTH },
  tag: { borderWidth: 1, borderRadius: theme.base.radius.full, paddingHorizontal: theme.base.space[1.5], maxWidth: 120, flexShrink: 1 },
  tagText: { fontWeight: theme.base.weight.semibold },
  summary: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[0.5], flexShrink: 1 },
  chips: { gap: theme.base.space[1.5], paddingBottom: theme.base.space[2], paddingHorizontal: theme.base.space[1] },
  chip: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1], minHeight: 32, paddingHorizontal: theme.base.space[3], borderRadius: theme.base.radius.full, borderWidth: 1 },
  chipDot: { width: 8, height: 8, borderRadius: theme.base.radius.full },
}));
