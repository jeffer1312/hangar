import { useState, type ReactNode } from 'react';
import { Platform, Pressable, Text, View } from 'react-native';
import Animated, { FadeIn, FadeOut, useReducedMotion } from 'react-native-reanimated';
import { EnrichedMarkdownText } from 'react-native-enriched-markdown';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { hexParaRgb, type JsonEntry, type JsonListItem } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { mkMarkdownStyle } from '../AssistantBubble';
import { onMarkdownLinkPress } from '../openTextLink';
import { superficie } from '../../theme/superficie';
import { Icon } from '../../ui/Icon';

// Peças da folha de leitura de uma chamada (mock leitura-v7): rótulo da família, cartão com etiqueta,
// título com serifa, quadro de resumo e o corpo de cada ferramenta. Tudo nas cores do tema.
const SERIF = Platform.select({ ios: 'Georgia', default: 'serif' });

// Cor do tema que não é hex (tema do usuário) fica sem fundo: o fundo opaco na cor do texto apagaria a letra.
const tint = (color: string, alpha: number) => {
  const rgb = hexParaRgb(color);
  return rgb ? `rgba(${rgb.join(',')},${alpha})` : 'transparent';
};

export type TagTone = 'accent' | 'ok' | 'error' | 'plain' | 'warn';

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

export function Tag({ text, tone }: { text: string; tone: TagTone }) {
  const { theme } = useUnistyles();
  const color = tone === 'ok' ? theme.tokens.status.success : tone === 'error' ? theme.tokens.status.error
    : tone === 'warn' ? theme.tokens.status.warning : tone === 'plain' ? theme.tokens.text.secondary : theme.tokens.accent.base;
  return <Text style={[styles.tag, { color, backgroundColor: tone === 'accent' ? theme.tokens.accent.dim : tint(color, 0.15) }]}>{text}</Text>;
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
  return (
    <View style={[styles.summary, { borderLeftColor: acc, backgroundColor: tint(acc, 0.08) }]}>
      <Text style={[styles.summaryLabel, { color: acc }]}>{label.toLocaleUpperCase()}</Text>
      <Text selectable style={[styles.summaryText, { color: theme.tokens.text.primary }]}>{text}</Text>
    </View>
  );
}

/** Texto corrido em markdown, maior e mais espaçado que o da conversa: a folha é para ler. */
export function Prose({ markdown }: { markdown: string }) {
  const { theme } = useUnistyles();
  const base = mkMarkdownStyle(theme);
  const size = theme.base.text.base;
  const line = Math.round(size * 1.65);
  const style = { ...base, paragraph: { ...base.paragraph, fontSize: size, lineHeight: line }, list: { ...base.list, fontSize: size, lineHeight: line } };
  return <EnrichedMarkdownText markdown={markdown} markdownStyle={style} flavor="github" onLinkPress={onMarkdownLinkPress} />;
}

export function Mono({ children, color, accent }: { children: string; color?: string; accent?: boolean }) {
  const { theme } = useUnistyles();
  return <Text selectable style={[styles.mono, { color: color ?? (accent ? theme.tokens.text.primary : theme.tokens.text.secondary) }]}>{children}</Text>;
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

/** Linha que se toca: título e, embaixo, um detalhe curto. */
export function LinkRow({ title, subtitle, onPress, preview }: { title: string; subtitle?: string; onPress?: () => void; preview?: string }) {
  const { theme } = useUnistyles();
  return (
    <Pressable onPress={onPress} disabled={!onPress} accessibilityRole={onPress ? 'button' : undefined} accessibilityLabel={title}
      style={({ pressed }) => [styles.linkRow, pressed && { backgroundColor: theme.tokens.bg.hover }]}>
      <Text style={[styles.linkTitle, { color: theme.tokens.text.primary }]} numberOfLines={2}>{title}</Text>
      {subtitle ? <Text style={[styles.caption, { color: theme.tokens.text.muted }]} numberOfLines={1}>{subtitle}</Text> : null}
      {preview ? <Text style={[styles.preview, { color: theme.tokens.text.secondary }]} numberOfLines={2}>{preview}</Text> : null}
    </Pressable>
  );
}

/** Rótulo pequeno de uma seção fora do cartão ("Ligada a"). */
export function SectionLabel({ children }: { children: string }) {
  const { theme } = useUnistyles();
  return <Text style={[styles.sectionLabel, { color: theme.tokens.text.muted }]}>{children}</Text>;
}

/** Bloco recolhido que abre com animação curta; sem movimento reduzido, só aparece. */
export function Collapsible({ label, children, initiallyOpen = false }: { label: string; children: ReactNode; initiallyOpen?: boolean }) {
  const { theme } = useUnistyles();
  const reduced = useReducedMotion();
  const [open, setOpen] = useState(initiallyOpen);
  return (
    <View>
      <Pressable onPress={() => setOpen((v) => !v)} accessibilityRole="button" accessibilityState={{ expanded: open }} accessibilityLabel={label}
        style={({ pressed }) => [styles.toggle, pressed && { backgroundColor: theme.tokens.bg.hover }]}>
        <Icon name={open ? 'ChevronDown' : 'ChevronRight'} size={14} color={theme.tokens.text.secondary} />
        <Text style={[styles.toggleText, { color: theme.tokens.text.secondary }]}>{label}</Text>
      </Pressable>
      {open ? (
        <Animated.View entering={reduced ? undefined : FadeIn.duration(180)} exiting={reduced ? undefined : FadeOut.duration(120)}>
          {children}
        </Animated.View>
      ) : null}
    </View>
  );
}

/** Saída cortada nas primeiras `max` linhas; o resto atrás de "Mostrar todas as N linhas". */
export function OutputBlock({ text, color, full, onFull, max = 20 }: { text: string; color?: string; full: boolean; onFull: () => void; max?: number }) {
  const { theme } = useUnistyles();
  const lines = text.split('\n');
  const cut = !full && lines.length > max;
  return (
    <View>
      <Mono color={color}>{cut ? lines.slice(0, max).join('\n') : text}</Mono>
      {cut ? (
        <Pressable onPress={onFull} accessibilityRole="button" style={styles.more}>
          <Text style={[styles.toggleText, { color: theme.tokens.accent.base }]}>{m.mobile_tool_sheet_show_all_lines({ n: lines.length })}</Text>
        </Pressable>
      ) : null}
    </View>
  );
}

/** JSON organizado: campo e valor lado a lado, texto longo em markdown, listas em linhas que abrem. */
export function JsonView({ entries }: { entries: JsonEntry[] }) {
  return <View style={styles.json}>{entries.map((e, i) => <JsonRow key={`${e.key}-${i}`} entry={e} />)}</View>;
}

function JsonRow({ entry }: { entry: JsonEntry }) {
  const { theme } = useUnistyles();
  const key = entry.key ? <Text style={[styles.jsonKey, { color: theme.tokens.text.muted }]}>{entry.key}</Text> : null;
  if (entry.type === 'field') {
    return (
      <View style={styles.field}>
        {key}
        <Text selectable style={[styles.jsonValue, { color: theme.tokens.text.primary }]}>{entry.value}</Text>
      </View>
    );
  }
  if (entry.type === 'text') return <View style={styles.block}>{key}<Prose markdown={entry.text} /></View>;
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
      {key ? <Text style={[styles.jsonKey, { color: theme.tokens.text.muted }]}>{entry.key} · {entry.items.length}</Text> : null}
      {entry.items.map((item, i) => <JsonItem key={i} item={item} />)}
    </View>
  );
}

function JsonItem({ item }: { item: JsonListItem }) {
  const { theme } = useUnistyles();
  const reduced = useReducedMotion();
  const [open, setOpen] = useState(false);
  const openable = item.entries.length > 0;
  return (
    <View style={[styles.item, { borderTopColor: theme.tokens.border.subtle }]}>
      <Pressable onPress={openable ? () => setOpen((v) => !v) : undefined} disabled={!openable} accessibilityRole={openable ? 'button' : undefined}
        accessibilityState={openable ? { expanded: open } : undefined} style={({ pressed }) => [styles.itemHead, pressed && { backgroundColor: theme.tokens.bg.hover }]}>
        <View style={styles.itemText}>
          <Text style={[styles.linkTitle, { color: theme.tokens.text.primary }]} numberOfLines={2}>{item.title}</Text>
          {item.subtitle ? <Text style={[styles.caption, { color: theme.tokens.text.muted }]} numberOfLines={1}>{item.subtitle}</Text> : null}
        </View>
        {openable ? <Icon name={open ? 'ChevronDown' : 'ChevronRight'} size={14} color={theme.tokens.text.muted} /> : null}
      </Pressable>
      {open ? (
        <Animated.View entering={reduced ? undefined : FadeIn.duration(180)} exiting={reduced ? undefined : FadeOut.duration(120)}
          style={[styles.nested, { borderLeftColor: theme.tokens.border.default }]}>
          <JsonView entries={item.entries} />
        </Animated.View>
      ) : null}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  kicker: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5] },
  kickerLabel: { fontSize: theme.base.text.xxxs, fontWeight: theme.base.weight.semibold, letterSpacing: 1.3, flexShrink: 0 },
  kickerDetail: { fontSize: theme.base.text.xs, flexShrink: 1 },
  card: { borderRadius: theme.base.radius.lg, borderWidth: 1, paddingHorizontal: theme.base.space[4], paddingTop: theme.base.space[4], paddingBottom: theme.base.space[3], gap: theme.base.space[3] },
  cardTop: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], flexWrap: 'wrap' },
  meta: { fontSize: theme.base.text.xs, flexShrink: 1 },
  tag: { fontSize: theme.base.text.xxxs, fontWeight: theme.base.weight.semibold, borderRadius: theme.base.radius.full, overflow: 'hidden', paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[0.5] },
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
