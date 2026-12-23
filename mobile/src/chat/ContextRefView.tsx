import { useMemo, useState } from 'react';
import { Pressable, ScrollView, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { EnrichedMarkdownText, type MarkdownStyle } from 'react-native-enriched-markdown';
import { codeLabel, contextRefLabel, modelRefSpans, parseContextRefs, serverColor, sessionRefLabel, type ContextRef, type ModelRef, type QuoteRef } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { InlineText } from './InlineText';
import { onMarkdownLinkPress } from './openTextLink';
import { Icon } from '../ui/Icon';
import { ModelChip } from '../ui/ModelChip';
import { haptic } from '../ui/haptics';
import { SessionMentionPeekCard } from './SessionMentionSuggest';
import { mkMutedMarkdownStyle } from './AssistantBubble';
import { useIdentities } from '../features/pair/identities';
import { useServers } from '../stores/servers';
import { router } from 'expo-router';
import { sessionTarget } from '../features/assistant/suggestion';

// Mensagem do usuário com blocos <hangar-ref>: a citação em destaque (barra à esquerda) com o
// comentário fora dela, o elemento como cartão compacto, as linhas de arquivo com o nome, as linhas e o
// código em fonte monoespaçada, o modelo citado como etiqueta dentro da frase, e o texto digitado como sempre.
interface ContextActions {
  serverId?: string;
  onQuoteClick?: (ref: QuoteRef) => void;
  onLinkLongPress?: () => void;
}

export function ContextRefView({ text, serverId, onQuoteClick, onLinkLongPress }: ContextActions & { text: string }) {
  const { theme } = useUnistyles();
  const segments = useMemo(() => parseContextRefs(text), [text]);
  // Cada trecho digitado com os lugares em que um modelo citado aparece nele.
  const typed = useMemo(() => {
    const refs = segments.flatMap((s) => ('ref' in s ? [s.ref] : []));
    return segments.map((s) => {
      const body = 'text' in s ? s.text.trim() : '';
      return { body, spans: modelRefSpans(body, refs) };
    });
  }, [segments]);
  const inText = useMemo(() => new Set<ContextRef>(typed.flatMap((t) => t.spans.map((s) => s.ref))), [typed]);
  const hasSession = useMemo(() => segments.some((s) => 'ref' in s && s.ref.kind === 'session'), [segments]);
  const servers = useServers((s) => s.servers);
  const { identities } = useIdentities(hasSession ? servers : []);
  const openTarget = (target: string) => {
    if (!serverId) return;
    const resolved = sessionTarget(target, serverId, serverId, identities);
    if (resolved) router.push(`/s/${encodeURIComponent(resolved.serverId)}/${encodeURIComponent(resolved.name)}` as never);
  };
  // O trecho do nativo é a fonte Markdown; o do app e da web, o texto da tela. Os dois passam pelo
  // markdown para `**` nunca aparecer cru. Um estilo só para todas as citações da mensagem.
  const md = useMemo(() => mkMutedMarkdownStyle(theme), [theme]);
  return (
    <View style={styles.col}>
      {segments.map((seg, i) => {
        if ('ref' in seg) {
          if (seg.ref.kind === 'model') return inText.has(seg.ref) ? null : <ModelChip key={i} model={seg.ref} />;
          return <RefItem key={i} refItem={seg.ref} md={md} serverId={serverId} identities={identities} onQuoteClick={onQuoteClick} onOpenSession={openTarget} onLinkLongPress={onLinkLongPress} />;
        }
        const { body, spans } = typed[i];
        if (!body) return null;
        if (!spans.length) return <InlineText plain selectable={false} onLinkLongPress={onLinkLongPress} key={i} style={styles.txt}>{body}</InlineText>;
        return <TaggedText key={i} body={body} spans={spans} onLinkLongPress={onLinkLongPress} />;
      })}
    </View>
  );
}

/** A frase com cada modelo citado no lugar do nome dele. */
function TaggedText({ body, spans, onLinkLongPress }: {
  body: string; spans: ReturnType<typeof modelRefSpans>; onLinkLongPress?: () => void;
}) {
  const plain = (from: number, to: number) => (to > from
    ? <InlineText plain selectable={false} onLinkLongPress={onLinkLongPress} key={from}>{body.slice(from, to)}</InlineText> : null);
  return (
    // O leitor de tela não lê a etiqueta dentro do texto: a frase inteira vai no rótulo.
    <Text style={styles.txt} accessibilityLabel={body}>
      {spans.flatMap(({ start, end, ref }, i) => [
        plain(i ? spans[i - 1].end : 0, start),
        <ModelChip key={`m${start}-${end}`} model={ref} style={styles.inlineModel} />,
      ])}
      {plain(spans[spans.length - 1].end, body.length)}
    </Text>
  );
}

function RefItem({ refItem, md, serverId, identities, onQuoteClick, onOpenSession, onLinkLongPress }: ContextActions & {
  refItem: Exclude<ContextRef, ModelRef>; md: MarkdownStyle; identities: ReadonlyMap<string, string>; onOpenSession?: (target: string) => void;
}) {
  const { theme } = useUnistyles();
  const [html, setHtml] = useState(false);
  const [peekOpen, setPeekOpen] = useState(false);
  const comment = refItem.comment.trim();
  return (
    <>
      {refItem.kind === 'quote' ? (
        <View style={[styles.quote, { borderColor: theme.tokens.accent.base }]}>
          {onQuoteClick && refItem.source ? (
            <Pressable
              onPress={() => onQuoteClick(refItem)}
              hitSlop={6}
              style={styles.head}
              accessibilityRole="button"
              accessibilityLabel={m.cite_go_to_source()}
            >
              <Text style={[styles.headTxt, { color: theme.tokens.accent.base }]}>{m.cite_quoted()}</Text>
              <Icon name="CornerLeftUp" size={14} color={theme.tokens.accent.base} />
            </Pressable>
          ) : (
            <Text style={[styles.headTxt, { color: theme.tokens.accent.base }]}>{m.cite_quoted()}</Text>
          )}
          <EnrichedMarkdownText markdown={refItem.text} markdownStyle={md} flavor="github" onLinkPress={onMarkdownLinkPress} />
        </View>
      ) : refItem.kind === 'code' ? (
        <View style={[styles.quote, { borderColor: theme.tokens.accent.base }]}>
          <Text style={[styles.headTxt, { color: theme.tokens.accent.base }]}>{m.cite_code()}</Text>
          <Text style={[styles.codeName, { color: theme.tokens.text.primary }]} numberOfLines={1}>{codeLabel(refItem)}</Text>
          {codeLabel(refItem).startsWith(refItem.path)
            ? null
            : <Text style={[styles.url, { color: theme.tokens.text.muted }]} numberOfLines={1}>{refItem.path}</Text>}
          <ScrollView horizontal showsHorizontalScrollIndicator={false}>
            <Text style={[styles.code, { color: theme.tokens.text.secondary }]} selectable>{refItem.text}</Text>
          </ScrollView>
        </View>
      ) : refItem.kind === 'session' ? (
        <View style={styles.sessionWrap}>
          <Pressable
            onPress={() => { haptic.light(); setPeekOpen((v) => !v); }}
            hitSlop={6}
            style={({ pressed }) => [
              styles.sessionChip,
              {
                backgroundColor: theme.tokens.accent.dim,
                borderColor: peekOpen ? theme.tokens.accent.base : `${theme.tokens.accent.base}42`,
              },
              pressed && { opacity: 0.78 },
            ]}
            accessibilityRole="button"
            accessibilityLabel={m.mention_open_session({ name: sessionRefLabel(refItem) })}
          >
            <View style={[styles.sessionDot, { backgroundColor: refItem.machine || refItem.machineLabel ? serverColor(refItem.machine || refItem.machineLabel) : theme.tokens.accent.base }]} />
            <Text style={[styles.sessionChipName, { color: theme.tokens.accent.base }]} numberOfLines={1}>{refItem.name}</Text>
            {(refItem.machineLabel || refItem.machine) ? (
              <Text style={[styles.sessionChipPlace, { color: theme.tokens.text.secondary }]} numberOfLines={1}>{`· ${refItem.machineLabel || refItem.machine}`}</Text>
            ) : null}
            <Text style={[styles.sessionChipArrow, { color: theme.tokens.accent.base }]}>↗</Text>
          </Pressable>
          {peekOpen ? (
            <SessionMentionPeekCard
              mention={{
                target: refItem.target,
                name: refItem.name,
                machine: refItem.machine || null,
                machine_label: refItem.machineLabel || null,
              }}
              hostServerId={serverId}
              identities={identities}
              onOpen={onOpenSession}
              onClose={() => setPeekOpen(false)}
            />
          ) : null}
        </View>
      ) : (
        <View style={[styles.card, { borderColor: theme.tokens.border.subtle }]}>
          <Text style={[styles.headTxt, { color: theme.tokens.accent.base }]}>{m.cite_element()}</Text>
          <Text style={[styles.name, { color: theme.tokens.text.primary }]}>{contextRefLabel({ ...refItem, comment: '' })}</Text>
          {refItem.url ? <InlineText plain selectable={false} onLinkLongPress={onLinkLongPress} style={[styles.url, { color: theme.tokens.text.muted }]} numberOfLines={1}>{refItem.url}</InlineText> : null}
          {refItem.html ? (
            <>
              <Pressable onPress={() => setHtml((v) => !v)} hitSlop={6} style={styles.toggle} accessibilityRole="button" accessibilityState={{ expanded: html }}>
                <Text style={[styles.toggleTxt, { color: theme.tokens.text.secondary }]}>{m.cite_element_html()}</Text>
              </Pressable>
              {html ? <Text style={[styles.code, { color: theme.tokens.text.secondary }]} selectable>{refItem.html}</Text> : null}
            </>
          ) : null}
        </View>
      )}
      {comment ? <InlineText plain selectable={false} onLinkLongPress={onLinkLongPress} style={styles.txt}>{comment}</InlineText> : null}
    </>
  );
}

const styles = StyleSheet.create((theme) => ({
  col: { gap: theme.base.space[2] },
  txt: { fontSize: theme.base.text.base * theme.conversa.texto, color: theme.tokens.text.primary },
  // A etiqueta apoia o pé na linha do texto: desce para o nome dela ficar na altura das outras palavras.
  inlineModel: { transform: [{ translateY: 5 }] },
  quote: { borderLeftWidth: 3, paddingLeft: theme.base.space[2], gap: theme.base.space[0.5] },
  head: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1], minHeight: 28 },
  headTxt: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold },
  card: { borderWidth: 1, borderRadius: theme.base.radius.md, padding: theme.base.space[2], gap: theme.base.space[0.5] },
  name: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  url: { fontSize: theme.base.text.xs },
  toggle: { minHeight: 32, justifyContent: 'center' },
  toggleTxt: { fontSize: theme.base.text.xs },
  code: { fontFamily: theme.base.fontMono, fontSize: theme.base.text.xs },
  codeName: { fontFamily: theme.base.fontMono, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  sessionWrap: {
    gap: theme.base.space[1.5],
  },
  sessionChip: {
    alignSelf: 'flex-start',
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[1.5],
    height: 26,
    paddingHorizontal: theme.base.space[2],
    borderRadius: theme.base.radius.full,
    borderWidth: 1,
  },
  sessionDot: {
    width: 5,
    height: 5,
    borderRadius: theme.base.radius.full,
  },
  sessionChipName: {
    fontSize: theme.base.text.xs,
    fontWeight: theme.base.weight.medium,
  },
  sessionChipPlace: {
    fontSize: theme.base.text.xs,
  },
  sessionChipArrow: {
    fontSize: theme.base.text.xs,
    opacity: 0.7,
  },
}));
