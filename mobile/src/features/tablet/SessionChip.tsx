import { Fragment, memo, useMemo, useState, type ReactNode } from 'react';
import { Alert, Pressable, ScrollView, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import {
  agentGlyph, alignTabs, currentActivity, cwdParts, intlLocale, isFallenSession, isOrq, loopBadge, pieceShown, providerName, relativeTime, rotuloEstado, rowReviewBadge, shownState, slotItems, subagentsCountLabel, tagHex, trimGroupPrefix, waitsForUser,
  type AggSession, type RowLook, type RowPiece, type RowSlots, type RowViewLayout,
} from '@hangar/core';
import { useRowOptions } from '../../stores/rowOptions';
import { useSessionSubagents } from '../../stores/openSubagents';
import { SessionSubagents } from '../sessions/SessionSubagents';
import { AskFill } from '../../ui/AskFill';
import { groupHex } from '../sessions/SessionSection';
import type { GroupLook } from './barRows';
import { SessionAvatar } from '../sessions/SessionAvatar';
import { HeadlessSignal } from '../sessions/HeadlessSignal';
import { Icon, type IconName } from '../../ui/Icon';
import { BotMark } from '../../ui/BotMark';
import { StateDot } from '../../ui/StateDot';
import { accountChip } from '../sessions/accountChip';
import { AccountGlyph } from '../sessions/SessionPlate';
import { Flash, lookOf, moreParts, nodeOf, RowLines, type Part, type Parts } from '../sessions/rowParts';
import { readSessionSummary, useCoordinationSummary } from '../sessions/keptSummary';
import { useRowLayoutNow, type RowFlash } from '../../stores/rowLayout';
import { Sheet } from '../../ui/Sheet';
import { MACHINE_ICON_NAME } from '../tags/tagVisuals';
import { superficie } from '../../theme/superficie';
import { useWorkReviewSummary } from '../workReview/summaries';
import { badgeColor } from '../workReview/tones';
import * as m from '@hangar/core/src/paraglide/messages';
import { MachineMovePhase } from '../machineMove/MachineMovePhase';

type Props = {
  session: AggSession;
  members?: AggSession[];
  label?: string | null;
  // Aparência do grupo da aba (cor, etiqueta, código do ticket).
  look?: GroupLook;
  full?: boolean;
  selected?: { serverId: string; name: string };
  onPick(session: AggSession): void;
  onWorkReview?(session: AggSession): void;
  /** Filhas ligadas contadas pela barra (a peça "Filhas" do editor das linhas). */
  childrenCount?: number;
  /** Prévia do editor: o layout desenhado no lugar do escolhido, e a peça que pisca. */
  layout?: RowViewLayout;
  flash?: RowFlash | null;
};

// O texto mede uns 16 pt: a folga completa os 44 do toque dentro dos 74 da barra.
const REVIEW_HIT_SLOP = { top: 14, bottom: 14, left: 6, right: 6 };

const keyOf = (s: { serverId: string; name: string }) => `${s.serverId}::${s.name}`;
const waits = (s: AggSession) => waitsForUser(s) || !!s.limited;
const description = (s: AggSession) => `${s.serverLabel}, ${rotuloEstado(shownState(s))}${s.limited ? `, ${m.sessao_limite()}` : ''}${s.asleep ? `, ${m.session_asleep_badge()}` : ''}${s.orphaned_from ? `, ${m.session_orphaned_from({ name: s.orphaned_from })}` : ''}`;

// O prefixo compartilhado sai só até um separador; o nome inteiro continua no toque longo.
function shortName(name: string, names: string[]): string {
  const cut = Math.max(0, ...names.filter(other => other !== name).map(other => {
    let common = 0;
    while (common < name.length && name[common]?.toLowerCase() === other[common]?.toLowerCase()) common++;
    const prefix = name.slice(0, common);
    return Math.max(prefix.lastIndexOf('-'), prefix.lastIndexOf('_')) + 1;
  }));
  const rest = Array.from(name.slice(cut) || name);
  return rest.length > 12 ? `${rest.slice(0, 11).join('')}…` : rest.join('');
}

export const SessionChip = memo(function SessionChip({ session, members = [], label, look, full = false, selected, onPick, onWorkReview, childrenCount = 0, layout, flash }: Props) {
  const { theme } = useUnistyles();
  const options = useRowOptions((o) => o.options);
  const tint = look && options.group_colors ? groupHex(look) : null;
  const tagLabel = look?.tag?.label ?? null;
  const shownName = look && options.group_rows_trim ? trimGroupPrefix(session.name, look.code) : session.name;
  const doing = currentActivity(session, options);
  const [open, setOpen] = useState(false);
  const children = [...members].sort((a, b) => Number(waits(b)) - Number(waits(a)));
  const selectedKey = selected && keyOf(selected);
  const on = [session, ...members].some(s => keyOf(s) === selectedKey);
  const grouped = members.length > 0;
  const pendingQuestions = (session.pending_questions ?? 0) + children.filter(waits).length;
  const reviewBadge = rowReviewBadge(useWorkReviewSummary(session.serverId, session.name));
  const { subagents, shown: avatarSession, childrenText } = useSessionSubagents(session);
  const subagentsCount = subagents?.count ?? 0;
  const subagentsLabel = subagentsCount > 0 ? subagentsCountLabel(subagentsCount) : null;
  const names = [session, ...members].map(s => s.name);
  const agents = new Map<AggSession['provider'], number>();
  for (const child of children) {
    const agent = agentGlyph(child);
    agents.set(agent, (agents.get(agent) ?? 0) + 1);
  }
  const counts = [...agents].map(([provider, count]) => `${providerName(provider)}: ${count}`).join(', ');
  const groupTitle = label?.trim() || session.name;
  const folder = cwdParts(session.git_cwd || session.cwd).base;
  const branch = session.branch && !['main', 'master'].includes(session.branch) ? session.branch : null;
  const ahead = session.git_ahead ?? 0;
  const behind = session.git_behind ?? 0;
  const meta = doing ?? (full ? [folder && folder !== session.name ? folder : null, branch, ahead > 0 || behind > 0 ? m.git_sync_titulo({ ahead, behind }) : null].filter(Boolean).join(', ') : '');
  const aria = `${session.name}, ${description(session)}${label ? `, ${label.trim()}` : ''}${meta ? `, ${meta}` : ''}${pendingQuestions > 0 ? `, ${m.ask_perguntas()}: ${pendingQuestions}` : ''}${subagentsLabel ? `, ${subagentsLabel}` : ''}${childrenText}${reviewBadge ? `, ${reviewBadge.text}` : ''}${full && session.headless ? `, ${m.criar_modo_exec_headless()}` : ''}`;
  const chosen = useRowLayoutNow();
  useCoordinationSummary(session);
  // O Completo/Compacto da barra manda na faixa sob o nome, como sempre mandou.
  const view = useMemo(() => layout ?? alignTabs(chosen, full).tabs, [layout, chosen, full]);
  const stateApart = view.state === 'end' || view.state === 'text';
  // Sem o estado a marca não sabe que a sessão morreu: o zero dos subagentes vai junto.
  const quiet = useMemo(() => ({ ...avatarSession, state: null }), [avatarSession]);
  const muted = theme.tokens.text.muted;
  const tiny = (value: string, color = muted): Part => ({ node: <Text numberOfLines={1} style={[styles.metaText, { color }]}>{value}</Text>, join: 'gap' });
  const labeled = (icon: IconName, value: string, look: RowLook | undefined): Part => ({
    node: look === 'icon_only' ? <View accessible accessibilityLabel={value}><Icon name={icon} size={11} /></View>
      // O ícone não encolhe: encolhido, ele passava por cima do vizinho.
      : <View style={styles.metaItem}>{look === 'name_only' ? null : <View style={styles.iconKeep}><Icon name={icon} size={11} /></View>}<Text numberOfLines={1} style={styles.metaText}>{value}</Text></View>,
    join: 'gap',
  });
  // O que cada peça desenha na aba; a que não tem dado nesta sessão não entra.
  const parts: Parts = {
    ...moreParts(session, view, theme, childrenCount, styles.metaText),
    name: { node: <Text numberOfLines={1} style={[styles.name, styles.titleName]}>{shownName}</Text>, join: 'gap' },
  };
  if (session.headless) parts.no_terminal = { node: <HeadlessSignal />, join: 'gap' };
  // Os subagentes vão na peça da revisão, como na lista: robô e quantos, no tom de destaque.
  if (subagentsLabel || reviewBadge) parts.review = { node: <View style={styles.reviewGroup}>
    {subagentsLabel ? <View testID="subagents-tag" style={styles.subagents}>
      <BotMark size={11} color={theme.tokens.accent.base} />
      <Text numberOfLines={1} style={[styles.review, { color: theme.tokens.accent.base }]}>{subagentsLabel}</Text>
    </View> : null}
    {reviewBadge ? (onWorkReview ? (
      // Toque no texto abre a sessão já na aba Revisão; no resto da aba, a sessão como sempre.
      <Pressable testID="review-chip" onPress={() => { setOpen(false); onWorkReview(session); }} hitSlop={REVIEW_HIT_SLOP}
        accessibilityRole="button" accessibilityLabel={reviewBadge.text} style={styles.reviewTarget}>
        <Text numberOfLines={1} style={[styles.review, { color: badgeColor(theme, reviewBadge.tone) }]}>{reviewBadge.text}</Text>
      </Pressable>
    ) : <Text numberOfLines={1} style={[styles.review, { color: badgeColor(theme, reviewBadge.tone) }]}>{reviewBadge.text}</Text>) : null}
  </View>, join: 'gap' };
  if (pendingQuestions > 0) parts.questions = { node: <Text style={[styles.pending, { color: [session, ...children].some(waitsForUser) ? theme.tokens.status.waiting : theme.tokens.status.warning }]}>{`? ${pendingQuestions}`}</Text>, join: 'gap' };
  if (folder && folder !== session.name) parts.folder = labeled('Folder', folder, lookOf(view, 'folder'));
  const branchLook = lookOf(view, 'branch');
  if (session.repo) parts.repo = labeled('BookMarked', session.repo, lookOf(view, 'repo'));
  if (branch) parts.branch = labeled('GitBranch', branch, branchLook === 'auto' ? (session.worktree ? 'icon_and_name' : 'name_only') : branchLook);
  if (ahead > 0 || behind > 0) {
    parts.sync = {
      node: <View style={styles.metaItem}>
        {ahead > 0 ? <Text style={[styles.metaText, styles.sync, { color: theme.tokens.accent.base }]}>{`↑${ahead}`}</Text> : null}
        {behind > 0 ? <Text style={[styles.metaText, styles.sync, { color: theme.tokens.status.warning }]}>{`↓${behind}`}</Text> : null}
      </View>,
      join: 'gap',
    };
  }
  // As outras peças que a pessoa pode trazer para a aba, em texto miúdo como o resto dela.
  const badges = [isOrq(session) ? m.orq_row_badge() : null, session.asleep ? m.session_asleep_badge() : null,
    session.hidden_from_list ? m.session_hidden_badge() : null, session.tracked === false ? m.sessao_sem_id() : null].filter(Boolean).join(' · ');
  if (badges) parts.badges = tiny(badges);
  if (session.pair_gid) parts.group = tiny(session.pair_task?.trim() || m.par_grupo_titulo({ n: (session.pair_peers?.length ?? 0) + 1 }));
  if (session.last_activity) {
    parts.time = tiny(lookOf(view, 'time') === 'clock'
      ? new Date(session.last_activity * 1000).toLocaleTimeString(intlLocale(), { hour: '2-digit', minute: '2-digit' })
      : relativeTime(session.last_activity));
  }
  const summary = pieceShown(view, 'summary') && !isFallenSession(session)
    ? (readSessionSummary(session, options)?.text ?? null)
    : null;
  if (summary) parts.summary = { node: <Text numberOfLines={lookOf(view, 'summary') === 'two_lines' ? 2 : 1} style={styles.metaText}>{summary}</Text>, join: 'gap' };
  if (session.orphaned_from) parts.orphan = tiny(m.session_orphaned_from({ name: session.orphaned_from }));
  if (session.provider === 'claude' && session.engine && !isOrq(session)) parts.engine = tiny(session.engine, theme.tokens.accent.base);
  const added = session.git_added ?? 0;
  const removed = session.git_removed ?? 0;
  if (added > 0 || removed > 0) parts.diff = tiny([added > 0 ? `+${added}` : '', removed > 0 ? `−${removed}` : ''].filter(Boolean).join(' '));
  if (session.limited) parts.limit = tiny(session.limit_reset ? m.sessao_limite_volta({ n: session.limit_reset }) : m.sessao_limite(), theme.tokens.status.warning);
  const loop = loopBadge(session.loop_status, session.loop_iter, session.loop_max);
  if (loop) parts.loop = tiny(loop.label, theme.tokens.accent.base);
  // Plaquinha em cima da aba: a máquina e, se a pessoa puser, a conta.
  const legacy = pieceShown(view, 'account') ? accountChip(session.conta) : null;
  const tag = session.accountTag;
  const account = tag ? { label: tag.name, color: tagHex(tag.color) ?? legacy?.color ?? muted, icon: tag.icon }
    : legacy ? { label: legacy.label, color: legacy.color, icon: null } : null;
  const machineLook = lookOf(view, 'machine');
  // Máquina e conta são peças como as outras: na plaquinha, na linha principal ou sob o nome.
  // Com a sessão mudando de máquina, a fase ocupa o lugar do nome da máquina.
  parts.machine = session.handoff?.machine ? { node: <MachineMovePhase session={session} plain />, join: 'gap' } : {
    node: <View style={styles.metaItem} accessible={machineLook === 'icon_only'} accessibilityLabel={machineLook === 'icon_only' ? session.serverLabel : undefined}>
      {/* Nome e cor já vêm da etiqueta da máquina pelo core; o ícone também. */}
      {machineLook === 'name_only' ? null : <View style={styles.iconKeep}>
        <Icon name={session.machineTag ? MACHINE_ICON_NAME[session.machineTag.icon] : 'Monitor'} size={11} color={session.serverColor} />
      </View>}
      {machineLook === 'icon_only' ? null : <Text numberOfLines={1} style={styles.metaText}>{session.serverLabel}</Text>}
    </View>,
    join: 'gap',
  };
  if (account) {
    parts.account = {
      node: <View style={styles.metaItem}>
        <View style={styles.iconKeep}>
          <AccountGlyph icon={account.icon} color={account.color} provider={legacy?.harness ?? session.provider ?? ''} size={11} />
        </View>
        {lookOf(view, 'account') === 'dot_only' ? null : <Text numberOfLines={1} style={styles.metaText}>{account.label}</Text>}
      </View>,
      join: 'gap',
    };
  }
  // A conta só no ponto continua dita no leitor de tela, pelo rótulo da aba.
  const tabLabel = [aria, session.repo && pieceShown(view, 'repo') ? session.repo : null,
    account && pieceShown(view, 'account') ? m.sessao_conta({ n: account.label }) : null].filter(Boolean).join(', ');
  // A linha principal: o que vem antes do nome e logo depois dele fica no título; depois do espaço, no fim da aba.
  const main = slotItems(view, 'main').filter((it) => it.piece === 'spacer' || parts[it.piece]);
  const spacerAt = main.findIndex((it, i) => it.piece === 'spacer' && i > main.findIndex((x) => x.piece === 'name'));
  const wrap = (piece: RowPiece, node: ReactNode) => flash?.piece === piece ? <Flash key={`${piece}-${flash.generation}`}>{node}</Flash> : <Fragment key={piece}>{node}</Fragment>;
  const titleNodes = (spacerAt < 0 ? main : main.slice(0, spacerAt)).filter((it) => it.piece !== 'spacer').map((it) => wrap(it.piece, nodeOf(parts[it.piece]!, null)));
  const plateNodes = slotItems(view, 'plate').filter((it) => parts[it.piece]).map((it) => wrap(it.piece, nodeOf(parts[it.piece]!, null)));
  const trailingNodes = spacerAt < 0 ? [] : main.slice(spacerAt + 1).filter((it) => it.piece !== 'spacer').map((it) => wrap(it.piece, nodeOf(parts[it.piece]!, null)));
  if (view.state === 'end') trailingNodes.push(<StateDot key="state" state={shownState(session)} size={6} />);
  if (view.state === 'text') trailingNodes.push(<Text key="state" numberOfLines={1} style={styles.metaText}>{session.limited ? m.sessao_limite() : rotuloEstado(shownState(session))}</Text>);
  const belowView = { ...view, slots: [['below', slotItems(view, 'below')]] as RowSlots };
  const pick = (s: AggSession) => { setOpen(false); onPick(s); };
  const showName = (s: AggSession) => Alert.alert(s.name, description(s));
  return (
    <View testID="session-tab" style={styles.slot}>
      <View testID={tint ? 'group-color' : undefined} style={[styles.tab, full && styles.fullTab, {
        backgroundColor: on || grouped ? superficie(theme, 0.8) : 'transparent',
        borderColor: on ? theme.tokens.accent.base : children.some(waitsForUser) ? theme.tokens.status.waiting : children.some(waits) ? theme.tokens.status.warning : tint ?? theme.tokens.border.default,
      }]}>
        <AskFill on={options.row_ask_fill && waitsForUser(session) && !on} />
        <View style={styles.body}>
          <Pressable onPress={() => pick(session)} onLongPress={() => showName(session)} accessibilityRole="button"
            accessibilityState={{ selected: on }} accessibilityLabel={tabLabel}
            style={({ pressed }) => [styles.main, { backgroundColor: pressed ? superficie(theme, 0.8) : 'transparent' }]}>
            {view.mark === 'none' ? null
              : <SessionAvatar session={stateApart ? quiet : avatarSession} size={view.mark === 'small' ? 16 : 22} ctxPct={view.ring ? undefined : null} />}
            <View style={styles.text}>
              <View style={styles.title}>{titleNodes}</View>
              {full && doing && !pieceShown(view, 'summary') ? <Text numberOfLines={1} style={[styles.metaText, { fontStyle: 'italic' }]}>{doing}</Text> : full ? <View style={styles.below}>
                <RowLines view={belowView} parts={parts} flash={flash} dotStyle={styles.metaText} emptyHeight={12} base={theme.base.space[1]} fair />
              </View> : null}
            </View>
            {trailingNodes}
          </Pressable>
          {grouped ? <Pressable testID="agent-count" onPress={() => setOpen(true)} accessibilityRole="button"
            accessibilityLabel={`${m.tab_group_children({ n: members.length })}, ${counts}`} accessibilityState={{ expanded: open }} style={styles.counter}>
            <View style={styles.agents}>{[...agents].map(([provider, count]) => <View key={provider ?? 'hangar'} style={styles.agent}>
              <SessionAvatar session={{ provider, state: null }} size={16} />
              <Text style={styles.count}>{count}</Text>
            </View>)}</View>
            <Icon name="ChevronDown" size={12} />
          </Pressable> : null}
        </View>
        {tagLabel && look ? <View pointerEvents="none" style={[styles.tagLegend, { borderColor: groupHex(look) }]}>
          <Text numberOfLines={1} style={[styles.metaText, { color: groupHex(look) }]}>{tagLabel}</Text>
        </View> : null}
        {plateNodes.length ? <View testID="machine-legend" pointerEvents="none" style={styles.machine}>{plateNodes}</View> : null}
      </View>
      {grouped ? <View style={styles.children}>
          {children.slice(0, 3).map(child => <SessionSubagents key={keyOf(child)} session={child}>{(shown, subagentsText) =>
            <Pressable testID="child-chip" accessibilityRole="button"
              accessibilityLabel={`${child.name}, ${description(child)}${subagentsText}`} accessibilityState={{ selected: keyOf(child) === selectedKey }}
              onPress={() => pick(child)} onLongPress={() => showName(child)} style={styles.childTarget}>
              <View style={[styles.child, { borderColor: keyOf(child) === selectedKey ? theme.tokens.accent.base : theme.tokens.border.default }]}>
                <SessionAvatar session={shown} size={10} />
                <Text numberOfLines={1} style={styles.childName}>{shortName(child.name, names)}</Text>
              </View>
            </Pressable>}</SessionSubagents>)}
          {children.length > 3 ? <Pressable onPress={() => setOpen(true)} style={styles.more} accessibilityRole="button"
            accessibilityLabel={m.tab_group_children({ n: members.length })}>
            <Text style={styles.count}>{`+${children.length - 3}`}</Text>
          </Pressable> : null}
      </View> : null}
      {open ? <Sheet open onDismiss={() => setOpen(false)} sizes={['medium', 'large']} scrollable>
        <ScrollView contentContainerStyle={styles.sheet}>
          <View style={styles.sheetHeader}>
            <Text style={styles.sheetTitle}>{groupTitle}</Text>
            <Pressable onPress={() => setOpen(false)} accessibilityRole="button" accessibilityLabel={m.git_fechar()} style={styles.more}>
              <Icon name="X" size={20} />
            </Pressable>
          </View>
          {[session, ...children].map(s => <SessionSubagents key={keyOf(s)} session={s}>{(shown, subagentsText) =>
            <Pressable onPress={() => pick(s)} onLongPress={() => showName(s)}
              accessibilityRole="button" accessibilityLabel={`${s.name}, ${description(s)}${subagentsText}`} accessibilityState={{ selected: keyOf(s) === selectedKey }} style={styles.member}>
              <SessionAvatar session={shown} size={30} />
              <View style={styles.text}><Text style={styles.name}>{s.name}</Text><Text style={styles.metaText}>{description(s)}</Text></View>
            </Pressable>}</SessionSubagents>)}
        </ScrollView>
      </Sheet> : null}
    </View>
  );
});

const styles = StyleSheet.create((theme) => ({
  slot: { position: 'relative', width: 240, flexShrink: 0, paddingTop: theme.base.space[2], paddingBottom: theme.base.space[2] + 14 },
  tab: { position: 'relative', height: 44, borderRadius: theme.base.radius.md, borderWidth: 1 },
  fullTab: { height: 52 },
  body: { flex: 1, flexDirection: 'row', alignItems: 'center', paddingHorizontal: theme.base.space[1] },
  main: { flex: 1, minWidth: 0, minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1], borderRadius: theme.base.radius.md },
  text: { flex: 1, minWidth: 0, gap: theme.base.space[0.5] },
  title: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1] },
  titleName: { flexShrink: 1 },
  pending: { flexShrink: 0, fontSize: theme.base.text.xxs },
  review: { flexShrink: 1, maxWidth: 96, fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.semibold },
  reviewTarget: { flexShrink: 1, maxWidth: 96 },
  subagents: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[0.5], flexShrink: 1, maxWidth: 96 },
  reviewGroup: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1], flexShrink: 1, minWidth: 0 },
  name: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  tagLegend: { position: 'absolute', top: -8, left: 8, maxWidth: 96, paddingHorizontal: theme.base.space[1], borderWidth: 1, borderRadius: theme.base.radius.full, backgroundColor: theme.tokens.bg.base },
  machine: { position: 'absolute', top: -8, right: 8, maxWidth: 160, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1], paddingHorizontal: theme.base.space[1], borderRadius: theme.base.radius.sm, backgroundColor: theme.tokens.bg.base },
  below: { overflow: 'hidden', minWidth: 0 },
  metaItem: { flexDirection: 'row', alignItems: 'center', flexShrink: 1, minWidth: 0, gap: theme.base.space[0.5] },
  metaText: { fontSize: theme.base.text.xxxs, color: theme.tokens.text.muted, flexShrink: 1 },
  iconKeep: { flexShrink: 0 },
  sync: { flexShrink: 0 },
  counter: { minWidth: 44, minHeight: 44, maxWidth: 96, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[0.5] },
  agents: { flexDirection: 'row', flexWrap: 'wrap', flexShrink: 1 },
  agent: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[0.5] },
  count: { fontSize: theme.base.text.xxxs, color: theme.tokens.accent.base },
  children: { position: 'absolute', bottom: 0, left: 6, right: 6, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1] },
  childTarget: { width: 56, minHeight: 44, justifyContent: 'center' },
  child: { minHeight: 16, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[0.5], borderRadius: theme.base.radius.full, borderWidth: 1, paddingHorizontal: theme.base.space[0.5], backgroundColor: theme.tokens.bg.base },
  childName: { flexShrink: 1, fontSize: theme.base.text.xxxs, color: theme.tokens.text.secondary },
  more: { minWidth: 44, minHeight: 44, alignItems: 'center', justifyContent: 'center' },
  sheet: { padding: theme.base.space[4], gap: theme.base.space[2] },
  sheetHeader: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  sheetTitle: { flex: 1, fontSize: theme.base.text.lg, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  member: { flexDirection: 'row', alignItems: 'center', minHeight: 44, paddingVertical: theme.base.space[2], gap: theme.base.space[2] },
}));
