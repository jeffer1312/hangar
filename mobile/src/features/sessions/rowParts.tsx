import { Fragment, useContext, useEffect, useState, type ReactNode } from 'react';
import { Text, View, type StyleProp, type TextStyle, type ViewStyle } from 'react-native';
import Animated, { cancelAnimation, Easing, useAnimatedStyle, useReducedMotion, useSharedValue, withDelay, withTiming } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import {
  formatElapsed, parseStatusLine, pieceShown, rotuloModelo, sessionContextPct, timedState, visibleLines,
  type AggSession, type RowItem, type RowLook, type RowPiece, type RowSlot, type RowViewLayout,
} from '@hangar/core';
import { Icon } from '../../ui/Icon';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { withAlpha } from '../config/colors';
import type { RowFlash } from '../../stores/rowLayout';
import * as m from '@hangar/core/src/paraglide/messages';

/** Quanto dura o brilho da peça que acabou de mudar no editor (o mesmo do nativo). */
export const FLASH_MS = 1600;

/**
 * Como a peça encosta na anterior: `gap` é o vão comum; `dot` junta textos com " · ", como a pasta e a branch
 * sempre foram; `group` é o selo do grupo; `git` recua o bloco das setas e linhas; `plate` junta máquina e conta.
 */
export type Join = 'gap' | 'dot' | 'group' | 'git' | 'plate';
/**
 * Uma peça pronta. `node` em função recebe o recuo no próprio estilo (sem caixa a mais); `text` é texto puro que se
 * junta ao vizinho; `chip` é selo; `block` ocupa a faixa sozinha (o resumo).
 */
export interface Part {
  node?: ReactNode | ((lead: ViewStyle | null) => ReactNode);
  text?: string;
  join: Join;
  chip?: boolean;
  block?: boolean;
  /** Texto que encolhe com reticências na linha (resumo, modelo, contexto…); sem a marca, a peça guarda o tamanho. */
  shrink?: boolean;
}
export type Parts = Partial<Record<RowPiece, Part>>;

export const lookOf = (view: RowViewLayout, piece: RowPiece): RowLook | undefined => {
  for (const [, items] of view.slots) {
    const found = items.find((i) => i.piece === piece);
    if (found) return found.look;
  }
  return undefined;
};

// Desde quando cada sessão está no estado que os tempos contam. Quem grava é a lista nova (`trackStateSince`), com
// a linha à vista ou não; o desenho só lê.
const since = new Map<string, { state: string; at: number }>();

/**
 * A cada lista nova: a sessão que entrou num estado contado começa agora; a que trocou de estado ou sumiu sai do
 * mapa, para "trabalhando há" nunca contar do turno anterior. A que já trabalhava quando o app abriu conta dali.
 */
export function trackStateSince(rows: readonly AggSession[], now: number = Date.now()) {
  const seen = new Set<string>();
  for (const r of rows) {
    const key = `${r.serverId}::${r.name}`;
    const state = timedState(r);
    seen.add(key);
    if (!state) { since.delete(key); continue; }
    if (since.get(key)?.state !== state) since.set(key, { state, at: now });
  }
  // Servidor que não veio nesta lista (fora do ar, parado) guarda o início das sessões dele até voltar.
  const answered = new Set(rows.map((r) => r.serverId));
  for (const key of since.keys()) if (!seen.has(key) && answered.has(key.slice(0, key.indexOf('::')))) since.delete(key);
}

/** O início gravado do estado de agora; sessão fora da lista (a de exemplo da prévia) conta de quando apareceu. */
export function stateSince(key: string, state: string | null): number | null {
  if (!state) return null;
  const current = since.get(key);
  if (current?.state === state) return current.at;
  const at = Date.now();
  since.set(key, { state, at });
  return at;
}

const SECOND_MS = 1_000;
const MINUTE_MS = 60_000;

/**
 * Calcula a espera até a próxima mudança visível de `formatElapsed`: 1 s abaixo de 1 min e
 * 1 min a partir de 1 min (acima de 1 h o formato continua exibindo minutos como `1 h 30 min`).
 */
export function nextElapsedTickMs(elapsedMs: number): number {
  if (!Number.isFinite(elapsedMs)) return MINUTE_MS;
  if (elapsedMs < 0) return Math.min(MINUTE_MS, Math.max(1, Math.ceil(-elapsedMs)));
  const step = elapsedMs < MINUTE_MS ? SECOND_MS : MINUTE_MS;
  const remainder = elapsedMs % step;
  return remainder === 0 ? step : step - remainder;
}

function elapsedText(at: number, now: number): string {
  return formatElapsed((now - at) / 1000);
}

export function Elapsed({ at, color, prefix, style }: { at: number; color: string; prefix?: string; style: StyleProp<TextStyle> }) {
  // Tela coberta (a lista por baixo da conversa ou aba oculta) para o relógio, como as outras marcas.
  const paused = useContext(WorkingMarkPaused);
  const [shown, setShown] = useState(() => ({ at, text: elapsedText(at, Date.now()) }));
  useEffect(() => {
    if (paused) return;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const sync = () => {
      const now = Date.now();
      const text = elapsedText(at, now);
      setShown((prev) => (prev.at === at && prev.text === text ? prev : { at, text }));
      timer = setTimeout(sync, nextElapsedTickMs(now - at));
    };
    sync();
    return () => { if (timer !== undefined) clearTimeout(timer); };
  }, [at, paused]);
  const text = shown.at === at ? shown.text : elapsedText(at, Date.now());
  return <Text style={[style, { color }]} numberOfLines={1}>{prefix}{text}</Text>;
}

type Theme = ReturnType<typeof useUnistyles>['theme'];

/** Modelo e esforço no mesmo texto da prévia e da lista: "Opus 5.5 · high". */
export const modelText = (model: string, effort?: string | null) => (effort ? `${model} · ${effort}` : model);

/**
 * As peças que só existem no layout escolhido: contexto, modelo, plano, git sujo, tempos, filhas, portas, custo e
 * fila. Só monta o que está à vista: com tudo oculto (o padrão), a linha não paga nada.
 */
export function moreParts(s: AggSession, view: RowViewLayout, theme: Theme, children: number, text: StyleProp<TextStyle>): Parts {
  const shown = (p: RowPiece) => pieceShown(view, p);
  const parts: Parts = {};
  const muted = theme.tokens.text.muted;
  const small = (value: string, color = muted, join: Join = 'gap'): Part => ({ node: <Text style={[text, styles.shrink, { color }]} numberOfLines={1}>{value}</Text>, join, shrink: true });
  if (shown('context')) {
    const pct = sessionContextPct(s);
    if (pct !== null) parts.context = small(`${Math.round(pct)}%`);
  }
  const status = shown('model') || shown('cost') ? parseStatusLine(s.status_line, s) : null;
  // O id da lista vira o rótulo de sempre ("Opus 5.5"); sem ele, o da barra de status ganha o espaço que ela não tem.
  const model = s.model?.trim() ? rotuloModelo(s.model.trim()) : status?.model?.replace(/^([A-Za-z]+)(\d)/, '$1 $2') ?? null;
  if (shown('model')) {
    if (model) parts.model = small(modelText(model, status?.effort), theme.tokens.text.secondary, 'dot');
  }
  if (shown('plan') && (s.plan_total ?? 0) > 0) {
    parts.plan = {
      node: <View style={styles.inline}>
        <Icon name="ListChecks" size={11} color={muted} />
        <Text style={[text, { color: muted }]} numberOfLines={1}>{`${s.plan_done ?? 0}/${s.plan_total}`}</Text>
      </View>,
      join: 'gap',
    };
  }
  if (shown('dirty') && (s.git_dirty ?? 0) > 0) parts.dirty = small(`● ${s.git_dirty}`, theme.tokens.status.warning);
  const timedNow = timedState(s);
  const working = timedNow === 'working';
  const waiting = timedNow === 'waiting';
  const at = stateSince(`${s.serverId}::${s.name}`, timedNow);
  if (at !== null && working && shown('working_time')) parts.working_time = { node: <Elapsed at={at} color={muted} style={text} />, join: 'gap' };
  if (at !== null && waiting && !working && shown('waiting')) {
    parts.waiting = { node: <Elapsed at={at} color={theme.tokens.status.waiting} prefix="? " style={text} />, join: 'gap' };
  }
  if (shown('children') && children > 0) parts.children = small(m.native_row_layout_children_n({ n: children }));
  if (shown('ports') && s.ports?.length) parts.ports = small(s.ports.slice(0, 2).map((p) => `:${p.port}`).join(' '), theme.tokens.accent.base);
  if (shown('cost') && (status?.costUsd ?? 0) > 0) parts.cost = small(`$${status!.costUsd!.toFixed(2)}`);
  if (shown('queue') && (s.queue_waiting ?? 0) > 0) parts.queue = small(`⏳ ${s.queue_waiting}`);
  return parts;
}

/** O brilho da peça que acabou de mudar, de forte a nada; na prévia do editor e na animação da novidade. */
export function Flash({ children }: { children: ReactNode }) {
  const { theme } = useUnistyles();
  const reduced = useReducedMotion();
  const fade = useSharedValue(1);
  useEffect(() => {
    // Movimento reduzido: o realce aparece e some de uma vez, no mesmo tempo.
    fade.value = reduced ? withDelay(FLASH_MS, withTiming(0, { duration: 0 })) : withTiming(0, { duration: FLASH_MS, easing: Easing.out(Easing.quad) });
    return () => cancelAnimation(fade);
  }, [fade, reduced]);
  const style = useAnimatedStyle(() => ({ opacity: fade.value }));
  const ink = theme.tokens.text.primary;
  return <View style={styles.flash}>
    <Animated.View pointerEvents="none" style={[styles.glow, { borderColor: withAlpha(ink, 0.7), backgroundColor: withAlpha(ink, 0.22) }, style]} />
    {children}
  </View>;
}

// A quebra é visual. A largura natural dos blocos decide se cabem juntos, inclusive com fonte maior.
function wrapPoint(items: RowItem[], flow: 'details' | 'scheduled' | undefined) {
  if (!flow) return -1;
  const name = items.findIndex((it) => it.piece === 'name');
  if (name !== -1) {
    if (flow !== 'scheduled' || name !== 0) return -1;
    const badge = items.findIndex((it) => it.piece === 'badges');
    return badge > name && items.slice(0, badge).every((it) => ['name', 'no_terminal', 'questions'].includes(it.piece))
      && items.slice(badge).every((it) => ['badges', 'review', 'spacer', 'time'].includes(it.piece)) ? badge : -1;
  }
  if (items.some((it) => it.piece === 'spacer' || it.piece === 'summary')) return -1;
  return items.findIndex((it) => it.piece === 'group' || it.piece === 'machine' || it.piece === 'account');
}

const EXTRA: readonly RowSlot[] = ['line4', 'line5'];

export const nodeOf = (part: Part, lead: ViewStyle | null): ReactNode => (typeof part.node === 'function' ? part.node(lead) : part.node ?? null);

/**
 * As faixas à vista, na ordem da pessoa. Faixa só de peças comuns usa o vão da linha; faixa com metadados (pasta,
 * branch, git, placa) encosta cada peça como sempre: textos seguidos viram um texto só com " · ", e a placa fecha.
 * `plate` desenha máquina e conta juntas quando estão lado a lado; `extras` entra antes da 4ª linha, onde o celular
 * sempre pôs a worktree apagada e o par pendente.
 */
export function RowLines({ view, parts, flash, extras, firstEnd, plate, textStyle, dotStyle, emptyHeight, base, fair, flow }: {
  flow?: 'details' | 'scheduled';
  view: RowViewLayout;
  parts: Parts;
  flash?: RowFlash | null;
  extras?: ReactNode;
  firstEnd?: ReactNode;
  /** Máquina e/ou conta, na ordem em que estão na faixa. */
  plate?: (pieces: readonly RowPiece[]) => ReactNode;
  /** Estilo do texto juntado dos metadados (pasta · branch). */
  textStyle?: StyleProp<TextStyle>;
  dotStyle: StyleProp<TextStyle>;
  emptyHeight: number;
  /** Vão comum entre as peças da linha. */
  base: number;
  /**
   * Faixa sob o nome da aba: toda peça encolhe com reticências, a mais longa mais, e nenhuma fica menor que o ícone e
   * um começo de texto; a faixa corta o que ainda sobrar, em vez de passar da aba.
   */
  fair?: boolean;
}) {
  const { theme } = useUnistyles();
  const lines = visibleLines(view, (p) => !!parts[p]);
  const out: ReactNode[] = [];
  let extrasPut = !extras;
  const flashing = (pieces: RowPiece[], key: string, node: ReactNode) =>
    flash && pieces.includes(flash.piece) ? <Flash key={`${key}-flash-${flash.generation}`}>{node}</Flash> : node;
  // O estado no fim vai na primeira faixa com conteúdo: com "mesma altura", a primeira pode estar vazia.
  const endAt = Math.max(0, lines.findIndex(([, items]) => items.length > 0));
  lines.forEach(([slot, items], index) => {
    if (!extrasPut && EXTRA.includes(slot)) { out.push(<Fragment key="extras">{extras}</Fragment>); extrasPut = true; }
    const end = index === endAt && firstEnd ? firstEnd : null;
    if (!items.length) {
      out.push(end ? <View key={slot} style={[styles.line, { height: emptyHeight }]}>{end}</View> : <View key={slot} style={{ height: emptyHeight }} />);
      return;
    }
    const only = items.length === 1 && !end ? parts[items[0].piece] : undefined;
    // Peça que ocupa a faixa toda (o resumo) fica direto na coluna, como sempre ficou.
    if (only?.block) { out.push(<Fragment key={slot}>{flashing([items[0].piece], slot, nodeOf(only, null))}</Fragment>); return; }
    const chips = items.every((i) => i.piece === 'spacer' || parts[i.piece]?.chip);
    const meta = items.some((i) => { const j = parts[i.piece]?.join; return j && j !== 'gap'; });
    const nodes: ReactNode[] = [];
    const split = wrapPoint(items, flow);
    const wrapped = (at: number, header: boolean) => (
      <View key={slot} style={[styles.line, styles.wrap, { columnGap: base, rowGap: theme.base.space[0.5] }]}>
        <View style={[styles.line, styles.cluster, header && { gap: base }]}>{nodes.slice(0, at)}</View>
        <View style={[styles.line, styles.cluster, header ? { gap: base, flexGrow: 1 } : styles.wrap]}>{nodes.slice(at)}</View>
      </View>
    );
    // A faixa sob o nome encolhe peça por peça mesmo com metadados (modelo, pasta, branch): ali não há texto juntado nem placa.
    if (!meta || fair) {
      for (const [i, it] of items.entries()) {
        if (it.piece === 'spacer') { nodes.push(<View key={`spacer-${i}`} style={styles.spacer} />); continue; }
        const node = flashing([it.piece], it.piece, nodeOf(parts[it.piece]!, null));
        nodes.push(fair ? <View key={it.piece} style={styles.fairPiece}>{node}</View> : <Fragment key={it.piece}>{node}</Fragment>);
      }
      if (end) nodes.push(<Fragment key="end">{end}</Fragment>);
      if (split > 0 && !fair) { out.push(wrapped(split, true)); return; }
      // A fileira de selos (sem pai, limite, loop) quebra linha como sempre.
      out.push(<View key={slot} style={[styles.line, { gap: chips ? theme.base.space[1] : base }, chips && styles.wrap, fair && styles.clip, chips && index > 0 && { marginTop: theme.base.space[1] }]}>{nodes}</View>);
      return;
    }
    let previous: Join | null = null;
    let tail = 0;
    // Textos de metadados seguidos (pasta, branch): o último cede primeiro, como o texto único da pasta · branch sempre
    // fez; os do começo cedem até a metade da linha. Nenhum tem mínimo, para a linha nunca passar da sessão.
    const runStyle = (from: number): TextStyle => {
      const next = items.slice(from + 1).find((x) => x.piece !== 'spacer');
      return next && parts[next.piece]?.join === 'dot' ? styles.runKeep : styles.runLast;
    };
    for (let i = 0; i < items.length; i++) {
      if (i === split && i > 0) { tail = nodes.length; previous = null; }
      const it = items[i];
      if (it.piece === 'spacer') { nodes.push(<View key={`spacer-${i}`} style={[styles.spacer, previous !== null && { marginLeft: base }]} />); previous = null; continue; }
      const part = parts[it.piece]!;
      const dotted = part.join === 'dot' && (previous === 'dot' || previous === 'group');
      const first = previous === null;
      // Textos seguidos de pasta e branch: um texto só, que encolhe inteiro antes do resto.
      if (part.text !== undefined) {
        const group: RowPiece[] = [it.piece];
        const words = [part.text];
        while (i + 1 < items.length && parts[items[i + 1].piece]?.text !== undefined) {
          i += 1;
          group.push(items[i].piece);
          words.push(parts[items[i].piece]!.text!);
        }
        const text = <Text key={group.join('-')} style={[textStyle, runStyle(i), !first && !dotted && { marginLeft: base }]} numberOfLines={1}>
          {dotted ? ' · ' : ''}{words.join(' · ')}
        </Text>;
        nodes.push(flashing(group, group.join('-'), text));
        previous = 'dot';
        continue;
      }
      if (part.join === 'plate' && plate) {
        const next = items[i + 1];
        const pair = next && parts[next.piece]?.join === 'plate' ? next.piece : null;
        const pieces = pair ? [it.piece, pair] : [it.piece];
        if (pair) i += 1;
        const node = plate(pieces);
        nodes.push(<Fragment key={pieces.join('-')}>{flashing(pieces, pieces.join('-'), node)}</Fragment>);
        previous = 'plate';
        continue;
      }
      if (dotted) nodes.push(<Text key={`dot-${it.piece}`} style={dotStyle}>{' · '}</Text>);
      const lead: ViewStyle | null = first || dotted ? (part.join === 'git' ? { paddingLeft: theme.base.space[2] } : null)
        : part.join === 'group' ? { marginLeft: theme.base.space[1] }
          : part.join === 'git' ? (previous === 'git' ? { marginLeft: base } : { paddingLeft: theme.base.space[2] })
            : { marginLeft: base };
      // Peça que recebe o recuo no próprio estilo vai direto; as outras ganham uma caixa com a margem.
      const own: ViewStyle | null = part.join === 'dot' && typeof part.node === 'function' ? { ...lead, ...runStyle(i) } : lead;
      const node = typeof part.node === 'function' || !lead ? nodeOf(part, own)
        : <View style={[styles.part, part.shrink && styles.partShrink, lead]}>{nodeOf(part, null)}</View>;
      nodes.push(<Fragment key={it.piece}>{flashing([it.piece], it.piece, node)}</Fragment>);
      previous = part.join;
    }
    if (end) nodes.push(<View key="end" style={[styles.part, { marginLeft: base }]}>{end}</View>);
    if (tail) { out.push(wrapped(tail, false)); return; }
    out.push(<View key={slot} style={[styles.line, split === 0 && styles.wrap, chips && index > 0 && { marginTop: theme.base.space[1] }]}>{nodes}</View>);
  });
  if (!extrasPut) out.push(<Fragment key="extras">{extras}</Fragment>);
  return <>{out}</>;
}

const styles = StyleSheet.create((theme) => ({
  line: { flexDirection: 'row', alignItems: 'center', minWidth: 0 },
  wrap: { flexWrap: 'wrap' },
  cluster: { maxWidth: '100%' },
  // O encolher é proporcional ao tamanho: o texto mais longo cede mais; o mínimo guarda o ícone e um começo de texto.
  fairPiece: { flexDirection: 'row', alignItems: 'center', flexShrink: 1, minWidth: 28, overflow: 'hidden' },
  // Sem encolher, o Android corta o texto seco na borda da peça em vez de pôr as reticências.
  shrink: { flexShrink: 1, minWidth: 0 },
  clip: { overflow: 'hidden' },
  // Na linha de metadados nada tem mínimo: a linha nunca passa da largura da sessão, como sempre foi.
  runKeep: { flexShrink: 1, minWidth: 0, maxWidth: '50%' },
  runLast: { flexShrink: 1, minWidth: 0 },
  part: { flexDirection: 'row', alignItems: 'center', flexShrink: 0 },
  // Texto posto numa linha de metadados cede como os outros textos dela, em vez de empurrar git e placa para fora.
  partShrink: { flexShrink: 1, minWidth: 0, overflow: 'hidden' },
  spacer: { flex: 1, minWidth: 0 },
  inline: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[0.5] },
  // A peça não encolhe enquanto brilha: encolhida, passaria por cima da vizinha.
  flash: { flexShrink: 0, borderRadius: theme.base.radius.xs, paddingHorizontal: theme.base.space[0.5] },
  glow: { position: 'absolute', top: 0, right: 0, bottom: 0, left: 0, borderRadius: theme.base.radius.xs, borderWidth: 1 },
}));
