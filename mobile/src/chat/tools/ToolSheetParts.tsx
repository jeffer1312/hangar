import { useMemo, useState, type ReactNode } from 'react';
import { Platform, Pressable, Text, View, type StyleProp, type ViewStyle } from 'react-native';
import Animated, { FadeIn, FadeOut, useReducedMotion } from 'react-native-reanimated';
import { EnrichedMarkdownText } from 'react-native-enriched-markdown';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { clipLongLines, DETAIL_LINE_MAX_CHARS, jsonItemEntries, type JsonEntry, type JsonListItem } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { mkMarkdownStyle } from '../AssistantBubble';
import { onMarkdownLinkPress } from '../openTextLink';
import { withAlpha } from '../../features/config/colors';
import { Tag, type TagTone } from '../../features/privateMemory/pageParts';
import { superficie } from '../../theme/superficie';
import { Icon } from '../../ui/Icon';

// Peças da folha de leitura de uma chamada (mock leitura-v7): rótulo da família, cartão com etiqueta,
// título com serifa, quadro de resumo e o corpo de cada ferramenta. Tudo nas cores do tema.
const SERIF = Platform.select({ ios: 'Georgia', default: 'serif' });

export function Kicker({ glyph, label, detail }: { glyph: ReactNode; label: string; detail?: string }) {
  const { theme } = useUnistyles();
  return (
    <View style={styles.kicker} accessibilityRole="header">
      {glyph}
      <Text style={[styles.kickerLabel, { color: theme.tokens.accent.base }]} numberOfLines={1}>{label.toLocaleUpperCase()}</Text>
      {detail ? <Text style={[styles.kickerDetail, { color: theme.tokens.text.muted }]} numberOfLines={1}>· {detail}</Text> : null}
    </View>
  );
}

export function Card({ children }: { children: ReactNode }) {
  const { theme } = useUnistyles();
  return <View style={[styles.card, { backgroundColor: superficie(theme, 0.8), borderColor: theme.tokens.border.subtle }]}>{children}</View>;
}

export function CardTop({ tag, tone = 'accent', meta }: { tag?: string; tone?: TagTone; meta?: string }) {
  const { theme } = useUnistyles();
  if (!tag && !meta) return null;
  return (
    <View style={styles.cardTop}>
      {tag ? <Tag text={tag} tone={tone} /> : null}
      {meta ? <Text style={[styles.meta, { color: theme.tokens.text.muted }]} numberOfLines={1}>{meta}</Text> : null}
    </View>
  );
}

export function Title({ children }: { children: string }) {
  const { theme } = useUnistyles();
  return <Text selectable style={[styles.title, { color: theme.tokens.text.primary }]} accessibilityRole="header">{children}</Text>;
}

/** Quadro com fio à esquerda na cor de destaque: "Em uma frase", "Resultado". */
export function Summary({ label, text }: { label: string; text: string }) {
  const { theme } = useUnistyles();
  if (!text) return null;
  const acc = theme.tokens.accent.base;
  // Cor do tema que não é hex fica sem fundo: o fundo opaco na cor do texto apagaria a letra.
  return (
    <View style={[styles.summary, { borderLeftColor: acc, backgroundColor: withAlpha(acc, 0.08, 'transparent') }]}>
      <Text style={[styles.summaryLabel, { color: acc }]}>{label.toLocaleUpperCase()}</Text>
      <Text selectable style={[styles.summaryText, { color: theme.tokens.text.primary }]}>{clipLongLines(text, DETAIL_LINE_MAX_CHARS)}</Text>
    </View>
  );
}

/** Texto corrido em markdown, maior e mais espaçado que o da conversa: a folha é para ler. `compact`: dentro de uma
 *  tela que tem mais do que ele, menor que o da conversa. */
export function Prose({ markdown, compact = false, color }: { markdown: string; compact?: boolean; color?: string }) {
  const { theme } = useUnistyles();
  const style = useMemo(() => {
    const base = mkMarkdownStyle(theme);
    const size = compact ? theme.base.text.sm : theme.base.text.base;
    const text = { fontSize: size, lineHeight: Math.round(size * (compact ? 1.45 : 1.65)), ...(color ? { color } : {}) };
    return { ...base, paragraph: { ...base.paragraph, ...text }, list: { ...base.list, ...text } };
  }, [theme, compact, color]);
  return <EnrichedMarkdownText markdown={clipLongLines(markdown, DETAIL_LINE_MAX_CHARS)} markdownStyle={style} flavor="github" onLinkPress={onMarkdownLinkPress} />;
}

export function Mono({ children, color, accent }: { children: string; color?: string; accent?: boolean }) {
  const { theme } = useUnistyles();
  return <Text selectable style={[styles.mono, { color: color ?? (accent ? theme.tokens.text.primary : theme.tokens.text.secondary) }]}>{clipLongLines(children, DETAIL_LINE_MAX_CHARS)}</Text>;
}

export function Caption({ children, color }: { children: string; color?: string }) {
  const { theme } = useUnistyles();
  return <Text style={[styles.caption, { color: color ?? theme.tokens.text.muted }]}>{children}</Text>;
}

/** `mobile › src › arquivo.ts` */
export function PathLine({ parts }: { parts: string[] }) {
  const { theme } = useUnistyles();
  if (!parts.length) return null;
  return <Text selectable style={[styles.path, { color: theme.tokens.text.muted }]} numberOfLines={2}>{parts.join(' › ')}</Text>;
}

/** Assinatura discreta no pé do cartão (data · versão). */
export function Signature({ text }: { text: string }) {
  const { theme } = useUnistyles();
  if (!text) return null;
  return <Text style={[styles.sig, { color: theme.tokens.text.muted, borderTopColor: theme.tokens.border.subtle }]}>{text}</Text>;
}

/** Linha que se toca: título e, embaixo, um detalhe curto. Sem `onPress`, fica parada e sem papel de botão. */
export function LinkRow({ title, subtitle, onPress, preview }: { title: string; subtitle?: string; onPress?: () => void; preview?: string }) {
  const { theme } = useUnistyles();
  // O leitor de tela lê a linha inteira como um item: só o título escondia o detalhe e a prévia.
  const label = [title, subtitle, preview].filter(Boolean).join(', ');
  const content = (
    <>
      <Text style={[styles.linkTitle, { color: theme.tokens.text.primary }]} numberOfLines={2}>{title}</Text>
      {subtitle ? <Text style={[styles.caption, { color: theme.tokens.text.muted }]} numberOfLines={1}>{subtitle}</Text> : null}
      {preview ? <Text style={[styles.preview, { color: theme.tokens.text.secondary }]} numberOfLines={2}>{preview}</Text> : null}
    </>
  );
  if (!onPress) return <View accessible accessibilityLabel={label} style={styles.linkRow}>{content}</View>;
  return (
    <Pressable onPress={onPress} accessibilityRole="button" accessibilityLabel={label}
      style={({ pressed }) => [styles.linkRow, pressed && { backgroundColor: theme.tokens.bg.hover }]}>
      {content}
    </Pressable>
  );
}

/** Rótulo pequeno de uma seção fora do cartão ("Ligada a"). */
export function SectionLabel({ children }: { children: string }) {
  const { theme } = useUnistyles();
  return <Text style={[styles.sectionLabel, { color: theme.tokens.text.muted }]}>{children}</Text>;
}

/** Bloco recolhido que abre com animação curta; com movimento reduzido, só aparece. O conteúdo só monta aberto.
 *  `header` troca o rótulo por uma linha própria, com a seta à direita; `openable` false deixa a linha parada. */
export function Collapsible({ label, header, openable = true, style, bodyStyle, children }: {
  label?: string; header?: ReactNode; openable?: boolean; style?: StyleProp<ViewStyle>; bodyStyle?: StyleProp<ViewStyle>; children: ReactNode;
}) {
  const { theme } = useUnistyles();
  const reduced = useReducedMotion();
  const [open, setOpen] = useState(false);
  return (
    <View style={style}>
      <Pressable onPress={openable ? () => setOpen((v) => !v) : undefined} disabled={!openable} accessibilityRole={openable ? 'button' : undefined}
        accessibilityState={openable ? { expanded: open } : undefined} accessibilityLabel={label}
        style={({ pressed }) => [header ? styles.itemHead : styles.toggle, pressed && { backgroundColor: theme.tokens.bg.hover }]}>
        {header ? (
          <>
            {header}
            {openable ? <Icon name={open ? 'ChevronDown' : 'ChevronRight'} size={14} color={theme.tokens.text.muted} /> : null}
          </>
        ) : (
          <>
            <Icon name={open ? 'ChevronDown' : 'ChevronRight'} size={14} color={theme.tokens.text.secondary} />
            <Text style={[styles.toggleText, { color: theme.tokens.text.secondary }]}>{label}</Text>
          </>
        )}
      </Pressable>
      {open ? (
        <Animated.View entering={reduced ? undefined : FadeIn.duration(180)} exiting={reduced ? undefined : FadeOut.duration(120)} style={bodyStyle}>
          {children}
        </Animated.View>
      ) : null}
    </View>
  );
}

/** Saída cortada nas primeiras `max` linhas; o resto atrás de "Mostrar todas as N linhas". `tail` guarda as últimas,
 *  com o aviso das ocultas em cima: a saída ao vivo é o fim do arquivo e o que importa é a linha mais nova. */
export function OutputBlock({ text, color, full, onFull, max = 20, tail }: {
  text: string; color?: string; full: boolean; onFull: () => void; max?: number; tail?: boolean;
}) {
  const { theme } = useUnistyles();
  const lines = text.split('\n');
  const cut = !full && lines.length > max;
  const more = cut ? (
    <Pressable onPress={onFull} accessibilityRole="button" style={styles.more}>
      <Text style={[styles.toggleText, { color: theme.tokens.accent.base }]}>
        {tail ? m.mobile_tool_sheet_hidden_lines_above({ n: lines.length - max }) : m.mobile_tool_sheet_show_all_lines({ n: lines.length })}
      </Text>
    </Pressable>
  ) : null;
  return (
    <View>
      {tail ? more : null}
      <Mono color={color}>{cut ? (tail ? lines.slice(-max) : lines.slice(0, max)).join('\n') : text}</Mono>
      {tail ? null : more}
    </View>
  );
}

/** JSON organizado: campo e valor lado a lado, texto longo à parte, listas em linhas que abrem. */
export function JsonView({ entries }: { entries: JsonEntry[] }) {
  return <View style={styles.json}>{entries.map((e, i) => <JsonRow key={`${e.key}-${i}`} entry={e} />)}</View>;
}

function JsonRow({ entry }: { entry: JsonEntry }) {
  const { theme } = useUnistyles();
  const key = entry.key ? <Text style={[styles.jsonKey, { color: theme.tokens.text.muted }]}>{clipLongLines(entry.key, DETAIL_LINE_MAX_CHARS)}</Text> : null;
  if (entry.type === 'field') {
    return (
      <View style={styles.field}>
        {key}
        <Text selectable style={[styles.jsonValue, { color: theme.tokens.text.primary }]}>{clipLongLines(entry.value, DETAIL_LINE_MAX_CHARS)}</Text>
      </View>
    );
  }
  // Valor com quebra de linha é texto da ferramenta (log, saída, código): em mono, sem virar markdown.
  if (entry.type === 'text') return <View style={styles.block}>{key}{entry.text.includes('\n') ? <Mono>{entry.text}</Mono> : <Prose markdown={entry.text} />}</View>;
  if (entry.type === 'group') {
    return (
      <View style={styles.block}>
        {key}
        <View style={[styles.nested, { borderLeftColor: theme.tokens.border.default }]}><JsonView entries={entry.entries} /></View>
      </View>
    );
  }
  return (
    <View style={styles.block}>
      {key ? <Text style={[styles.jsonKey, { color: theme.tokens.text.muted }]}>{clipLongLines(entry.key, DETAIL_LINE_MAX_CHARS)} · {entry.items.length}</Text> : null}
      {entry.items.map((item, i) => <JsonItem key={i} item={item} />)}
    </View>
  );
}

function JsonItem({ item }: { item: JsonListItem }) {
  const { theme } = useUnistyles();
  const header = (
    <View style={styles.itemText}>
      {/* Só corta o que abre: o resto não tem outro lugar para ser lido inteiro. */}
      <Text style={[styles.linkTitle, { color: theme.tokens.text.primary }]} numberOfLines={item.openable ? 2 : undefined}>{clipLongLines(item.title, DETAIL_LINE_MAX_CHARS)}</Text>
      {item.subtitle ? <Text style={[styles.caption, { color: theme.tokens.text.muted }]} numberOfLines={1}>{item.subtitle}</Text> : null}
    </View>
  );
  return (
    <Collapsible header={header} openable={item.openable} style={[styles.item, { borderTopColor: theme.tokens.border.subtle }]}
      bodyStyle={[styles.nested, { borderLeftColor: theme.tokens.border.default }]}>
      <JsonItemBody item={item} />
    </Collapsible>
  );
}

/** Só monta com a linha aberta: o objeto do item se organiza ao abrir, não ao desenhar a lista. */
function JsonItemBody({ item }: { item: JsonListItem }) {
  const entries = useMemo(() => jsonItemEntries(item), [item]);
  return <JsonView entries={entries} />;
}

const styles = StyleSheet.create((theme) => ({
  kicker: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5] },
  kickerLabel: { fontSize: theme.base.text.xxxs, fontWeight: theme.base.weight.semibold, letterSpacing: 1.3, flexShrink: 0 },
  kickerDetail: { fontSize: theme.base.text.xs, flexShrink: 1 },
  card: { borderRadius: theme.base.radius.lg, borderWidth: 1, paddingHorizontal: theme.base.space[4], paddingTop: theme.base.space[4], paddingBottom: theme.base.space[3], gap: theme.base.space[3] },
  cardTop: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], flexWrap: 'wrap' },
  meta: { fontSize: theme.base.text.xs, flexShrink: 1 },
  title: { fontFamily: SERIF, fontSize: theme.base.text.xl, fontWeight: theme.base.weight.semibold, lineHeight: 28, letterSpacing: -0.2 },
  summary: { borderLeftWidth: 2, borderTopRightRadius: theme.base.radius.md, borderBottomRightRadius: theme.base.radius.md, paddingVertical: theme.base.space[2], paddingHorizontal: theme.base.space[3], gap: theme.base.space[0.5] },
  summaryLabel: { fontSize: theme.base.text.xxxs, fontWeight: theme.base.weight.semibold, letterSpacing: 1.3 },
  summaryText: { fontSize: theme.base.text.sm, lineHeight: 23 },
  mono: { fontFamily: theme.base.fontMono, fontSize: theme.base.text.xs, lineHeight: 20 },
  caption: { fontSize: theme.base.text.xxs },
  path: { fontFamily: theme.base.fontMono, fontSize: theme.base.text.xxs },
  sig: { fontSize: theme.base.text.xxs, borderTopWidth: 1, paddingTop: theme.base.space[2], fontVariant: ['tabular-nums'] },
  sectionLabel: { fontSize: theme.base.text.xxs, marginTop: theme.base.space[2] },
  linkRow: { minHeight: 44, justifyContent: 'center', paddingVertical: theme.base.space[2], gap: theme.base.space[0.5], borderRadius: theme.base.radius.sm },
  linkTitle: { fontSize: theme.base.text.sm, lineHeight: 21 },
  preview: { fontSize: theme.base.text.xs, lineHeight: 18 },
  toggle: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5], minHeight: 44, borderRadius: theme.base.radius.sm },
  toggleText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold },
  more: { minHeight: 44, justifyContent: 'center' },
  json: { gap: theme.base.space[2] },
  field: { flexDirection: 'row', gap: theme.base.space[3], alignItems: 'baseline' },
  jsonKey: { fontSize: theme.base.text.xs, minWidth: 72 },
  jsonValue: { flex: 1, fontSize: theme.base.text.sm },
  block: { gap: theme.base.space[1] },
  nested: { borderLeftWidth: 1, paddingLeft: theme.base.space[3], marginTop: theme.base.space[1] },
  item: { borderTopWidth: 1 },
  itemHead: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], minHeight: 44, paddingVertical: theme.base.space[1.5] },
  itemText: { flex: 1, gap: theme.base.space[0.5] },
}));
