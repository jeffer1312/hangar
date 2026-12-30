import { memo, useCallback, useEffect, useMemo, useState, type ReactNode } from 'react';
import { Platform, Pressable, View, Text } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import type { UnistylesThemes } from 'react-native-unistyles';
import { CitedFiles } from './CitedFiles';
import { openTextLink } from './openTextLink';
import { toast } from '../ui/Toast';
import { EnrichedMarkdownText } from 'react-native-enriched-markdown';
import type { MarkdownStyle } from 'react-native-enriched-markdown';
import { useRouter } from 'expo-router';
import {
  codeCitation, hideAttachmentPaths, lerTabelaMarkdown, linkCodeReferences, parseCodePaths, parseFileLink, parseFilePaths,
  parseMediaUrls, proposedPlan, planDisplayText, splitMermaidBlocks, buildQuoteRef, locateInMarkdown, quoteAffixes, quoteTooLong,
  hasMarkdownDefinitions, letteredComplete, letteredCuts, letteredPresentation, type LetteredPresentation, type LetteredQuestion, type MarkdownPart,
} from '@hangar/core';
import type { TextContextMenuItem, TextSelectionMenuConfig } from 'react-native-enriched-markdown';
import { MermaidBlock } from './MermaidBlock';
import { contextRefsKey } from '../stores/contextRefs';
import { openCiteDialog } from '../stores/citeDialog';
import { useQuoteFlash } from '../stores/quoteFlash';
import * as m from '@hangar/core/src/paraglide/messages';
import { TableChart } from './TableChart';
import { ArquivoChip } from './ArquivoChip';
import { BubbleActions } from './BubbleActions';
import { getTableChartPref, setTableChartPref } from './tableChartPref';
import { superficie } from '../theme/superficie';
import { useAparencia } from '../stores/aparencia';
import { useServers } from '../stores/servers';
import { LetteredLine, LetteredSend } from './LetteredLine';
import { useComposerSend } from './composerSend';
import { pickLetter } from './pickLetter';
import { letteredRoute, useLetteredPicks } from '../stores/letteredPicks';
import { haptic } from '../ui/haptics';

// Tema completo do unistyles (tokens + base) — UnistylesTheme não é exportado na raiz.
type TemaApp = UnistylesThemes[keyof UnistylesThemes];

// Entrelinha de fábrica de cada bloco da lib (normalizeMarkdownStyle): a escala da Aparência anda
// em cima dela, para 100% continuar igual ao que era.
const ios = Platform.OS === 'ios';
const LH = {
  p: ios ? 24 : 26, h1: ios ? 36 : 38, h2: ios ? 30 : 32, h3: ios ? 26 : 28, h4: ios ? 24 : 26,
  h5: ios ? 22 : 24, h6: ios ? 20 : 22, quote: ios ? 24 : 26, list: ios ? 22 : 26, code: ios ? 20 : 22,
};
const CODIGO_FABRICA = 14;

// Tema do markdown mapeado dos tokens do app (cores/links/code) — a lib recebe um
// MarkdownStyle plano; sem ele usa defaults pretos que somem no tema escuro.
// Tamanho, entrelinha e código vêm de Aparência › Texto da conversa (`theme.conversa`).
export function mkMarkdownStyle(t: TemaApp, conversation = false): MarkdownStyle {
  const { texto, linha, codigo } = t.conversa;
  const spacing = conversation ? { marginBottom: t.base.space[3] } : undefined;
  const bloco = (size: number, lh: number) => ({ fontSize: size * texto, lineHeight: Math.round(lh * texto * linha) });
  return {
    paragraph: { color: t.tokens.text.primary, ...bloco(t.base.text.base, LH.p), ...spacing },
    h1: { color: t.tokens.text.primary, ...bloco(t.base.text.xl, LH.h1), fontWeight: t.base.weight.bold },
    h2: { color: t.tokens.text.primary, ...bloco(t.base.text.lg, LH.h2), fontWeight: t.base.weight.bold },
    h3: { color: t.tokens.text.primary, ...bloco(t.base.text.base, LH.h3), fontWeight: t.base.weight.semibold },
    h4: { color: t.tokens.text.primary, ...bloco(t.base.text.base, LH.h4), fontWeight: t.base.weight.semibold },
    h5: { color: t.tokens.text.primary, ...bloco(t.base.text.sm, LH.h5), fontWeight: t.base.weight.semibold },
    h6: { color: t.tokens.text.secondary, ...bloco(t.base.text.sm, LH.h6), fontWeight: t.base.weight.semibold },
    link: { color: t.tokens.accent.base, underline: true },
    strong: { color: t.tokens.text.primary },
    em: { color: t.tokens.text.primary },
    // Código inline é pílula na cor de destaque, sem contorno: sem `borderColor` a lib desenha a
    // borda rosa de fábrica, que corta a frase em caixinhas.
    code: {
      fontFamily: t.base.fontMono,
      fontSize: codigo,
      color: t.tokens.accent.base,
      backgroundColor: t.tokens.accent.dim,
      borderColor: 'transparent',
    },
    codeBlock: {
      fontFamily: t.base.fontMono,
      fontSize: codigo,
      lineHeight: Math.round((LH.code * codigo) / CODIGO_FABRICA),
      color: t.tokens.text.primary,
      backgroundColor: superficie(t),
      borderColor: t.tokens.border.subtle,
      borderWidth: 1,
      borderRadius: t.base.radius.sm,
      padding: t.base.space[2],
      syntaxColors: {
        keyword: t.tokens.accent.base,
        string: t.tokens.status.success,
        number: t.tokens.status.warning,
        constant: t.tokens.status.warning,
        function: t.tokens.accent.base,
        type: t.tokens.accent.base,
        property: t.tokens.text.secondary,
        tag: t.tokens.accent.base,
        attribute: t.tokens.text.secondary,
        comment: t.tokens.text.muted,
      },
    },
    blockquote: { borderColor: t.tokens.border.default, backgroundColor: 'transparent', color: t.tokens.text.secondary, ...bloco(t.base.text.base, LH.quote) },
    list: {
      bulletColor: t.tokens.text.muted, color: t.tokens.text.primary, ...bloco(t.base.text.base, LH.list),
      ...spacing, ...(conversation && { itemSpacing: t.base.space[2] }),
    },
    table: {
      headerBackgroundColor: superficie(t, 0.8),
      headerTextColor: t.tokens.text.primary,
      // Sem estas duas a biblioteca pinta as linhas de branco, e o texto claro do tema some nelas.
      rowEvenBackgroundColor: 'transparent',
      rowOddBackgroundColor: superficie(t, 0.3),
      borderColor: t.tokens.border.subtle,
      borderWidth: 1,
      color: t.tokens.text.primary,
    },
  };
}

// Markdown secundário (prévia em voo, trecho citado): o mesmo estilo com o parágrafo esmaecido.
export function mkMutedMarkdownStyle(t: TemaApp, conversation = false): MarkdownStyle {
  const base = mkMarkdownStyle(t, conversation);
  return { ...base, paragraph: { ...base.paragraph, color: t.tokens.text.secondary } };
}

type Part = MarkdownPart | { question: LetteredQuestion } | { layout: LetteredPresentation };
type Span = LetteredPresentation['prompt'];

export const AssistantBubble = memo(function AssistantBubble({
  text,
  sessionName,
  serverId,
  ts,
  eventId,
  canQuote = false,
  lettered = false,
}: {
  text: string;
  sessionName?: string;
  serverId?: string;
  ts?: number | null;
  /** `ChatEvent.id` da resposta: com ele, e `canQuote`, o menu da seleção oferece "Citar". */
  eventId?: string;
  /** A tela tem campo de mensagem para enviar a citação. */
  canQuote?: boolean;
  /** Última resposta com o turno encerrado: as opções em letras viram botões logo abaixo de cada pergunta. */
  lettered?: boolean;
}) {
  const { theme } = useUnistyles();
  const router = useRouter();
  const server = useServers((s) => s.servers.find((x) => x.id === serverId) ?? null);
  const paths = useMemo(() => parseFilePaths(text), [text]);
  const proposed = useMemo(() => proposedPlan(text), [text]);
  // O caminho que vira prévia logo abaixo some do texto (fica no transcript, que é o que autoriza o arquivo).
  const drawsLocal = !!sessionName && !!server;
  const display = useMemo(() => {
    const d = planDisplayText(text);
    return drawsLocal ? hideAttachmentPaths(d, paths) : d;
  }, [text, drawsLocal, paths]);
  const inConversation = !!sessionName;
  const classic = inConversation && theme.palette === 'classic';
  const md = useMemo(() => mkMarkdownStyle(theme, inConversation), [theme, inConversation]);
  // Anexos: mídia/pdf/html citados por caminho (precisam da sessão) + mídia remota por URL, que o web desenha igual.
  const remote = useMemo(() => parseMediaUrls(text), [text]);
  const abrirArquivo = useCallback(
    (path: string) => router.push(`/s/${serverId}/${sessionName}/files?path=${encodeURIComponent(path)}` as never),
    [router, serverId, sessionName],
  );
  const podeAbrirArquivo = !!sessionName && !!serverId;
  // Citação `caminho:linha` vira link no markdown (a lib só devolve toque em link); o toque abre a
  // aba Arquivos. URL de verdade sai pro sistema.
  // A biblioteca não intercepta bloco por linguagem: a resposta é partida nos ```mermaid e cada
  // diagrama vira imagem entre dois trechos de texto. Esta bolha já é a resposta pronta (a do
  // streaming é a PreviewBubble), então nenhum diagrama é pedido pela metade.
  const parts = useMemo((): Part[] => {
    const highlight = classic && display.includes('?') && !hasMarkdownDefinitions(display);
    if (!lettered && !highlight) return splitMermaidBlocks(display);
    // Só os cortes decidem onde há botões. No histórico, o Markdown fica inteiro até um destaque seguro.
    const out: Part[] = [];
    let from = 0, pending = 0;
    for (const [end, question] of letteredCuts(display)) {
      const layout = highlight && letteredPresentation(display, from, end, question);
      from = end;
      if (!lettered && !layout) continue;
      const piece = display.slice(pending, layout ? layout.prompt[0] : end).trimEnd();
      if (piece.trim()) out.push(...splitMermaidBlocks(piece));
      if (layout) out.push({ layout });
      if (lettered) out.push({ question });
      pending = end;
    }
    if (!pending && !lettered) return splitMermaidBlocks(display);
    const tail = display.slice(pending).trimEnd();
    if (tail.trim()) out.push(...splitMermaidBlocks(tail));
    return out;
  }, [display, classic, lettered]);
  const firstQuestion = parts.findIndex((p) => 'question' in p);
  const picksKey = lettered && serverId && sessionName ? letteredRoute(serverId, sessionName) : null;
  const picks = useLetteredPicks((s) => {
    const entry = picksKey ? s[picksKey] : undefined;
    return entry && entry.message === eventId ? entry.picks : undefined;
  });
  const prominent = useAparencia((s) => s.answerButtons) !== 'subtle';
  const complete = useMemo(() => letteredComplete(parts.flatMap((p) => ('question' in p ? [p.question] : [])), picks), [parts, picks]);
  const [sendingAnswers, setSendingAnswers] = useState(false);
  const onSendAnswers = useCallback(() => {
    const composer = picksKey ? useComposerSend.getState()[picksKey] : undefined;
    if (!composer) return;
    setSendingAnswers(true);
    // Sem envio (ditado pendente, envio já em curso), o campo de mensagem diz o porquê; erro inesperado vira aviso.
    void composer.send().then((sent) => { if (sent) haptic.success(); },
      (e: unknown) => toast.erro(e instanceof Error ? e.message : String(e)))
      .finally(() => setSendingAnswers(false));
  }, [picksKey]);
  const onPick = useCallback((number: number | null, letter: string) => {
    if (!serverId || !sessionName || !eventId) return;
    try { if (pickLetter(serverId, sessionName, eventId, number, letter)) haptic.selection(); } catch (e) {
      toast.erro(e instanceof Error ? e.message : String(e));
    }
  }, [serverId, sessionName, eventId]);
  // "Citar" no menu da seleção: abre o modal de resposta ao trecho; a bandeja só recebe ao confirmar.
  // A seleção é do texto desenhado (sem `**`); prefixo e sufixo saem da fonte, achada sem os marcadores.
  const quotable = !!eventId && canQuote;
  const cite = useCallback((selected: string, source: string, near?: number, offset?: number) => {
    if (!eventId) return;
    if (quoteTooLong(selected)) {
      toast.erro(m.cite_too_long_aria());
      return;
    }
    // O mesmo título pode aparecer em duas opções. O contexto da citação inclui a letra e o texto ao redor.
    const at = locateInMarkdown(source, selected, '', '', near);
    const context = at && quoteAffixes(offset === undefined ? source : display, (offset ?? 0) + at.start, (offset ?? 0) + at.end);
    const ref = buildQuoteRef({ source: eventId, text: selected, ...context });
    if (ref) openCiteDialog(contextRefsKey(serverId, sessionName), ref);
  }, [eventId, serverId, sessionName, display]);
  // Os itens da biblioteca no menu da seleção ("Copy", "Copy as Markdown") no idioma da tela.
  const selectionMenu = useMemo<TextSelectionMenuConfig>(() => ({
    copy: { label: m.selection_copy() },
    copyAsMarkdown: { label: m.selection_copy_markdown() },
    copyImageUrl: {
      label: m.selection_copy_image_url(),
      pluralLabels: { other: m.selection_copy_image_urls({ count: '{count}' }) },
    },
  }), []);
  const flashing = useQuoteFlash((st) => !!eventId && st.eventId === eventId);
  const onLinkPress = useCallback(({ url }: { url: string }) => {
    const arquivo = parseFileLink(url);
    // ponytail: a aba Arquivos ainda não rola até a linha; o arquivo abre no topo.
    if (arquivo) {
      if (podeAbrirArquivo) abrirArquivo(arquivo.path);
      return;
    }
    openTextLink(url);
  }, [abrirArquivo, podeAbrirArquivo]);
  const content = useMemo(() => {
    const render = (piece: string | Span, style: MarkdownStyle, key?: number) => {
      const source = typeof piece === 'string' ? piece : display.slice(...piece);
      const offset = typeof piece === 'string' ? undefined : piece[0];
      const menu: TextContextMenuItem[] | undefined = quotable ? [{
        text: m.cite_action(), icon: 'quote.opening',
        onPress: ({ text, selection }) => cite(text, source, selection?.start, offset),
      }] : undefined;
      return <EnrichedMarkdownText key={key} markdown={podeAbrirArquivo ? linkCodeReferences(source) : source}
        markdownStyle={style} flavor="github" onLinkPress={onLinkPress} contextMenuItems={menu} selectionMenuConfig={selectionMenu} />;
    };
    return parts.map((p, i) => {
      if ('markdown' in p) return render(p.markdown, md, i);
      if ('layout' in p) return <LetteredMarkdown key={i} layout={p.layout} md={md} render={render} />;
      return null;
    });
  }, [parts, md, display, podeAbrirArquivo, quotable, cite, onLinkPress, selectionMenu]);
  // Arquivo de CÓDIGO citado na prosa (o parseFilePaths acima só pega mídia/pdf/html, que viram
  // miniatura). Só vira chip quando dá pra abrir na aba Arquivos. O `codeCitation` tira a mídia daqui:
  // com extensão aberta no absoluto o `parseCodePaths` casa `.png` e o arquivo saía nos dois.
  const codigos = useMemo(() => parseCodePaths(text).filter((p) => codeCitation(p)), [text]);
  const hasCodigos = codigos.length > 0 && !!sessionName && !!serverId;
  const tabelas = useMemo(() => lerTabelaMarkdown(display), [display]);
  const [pref, setPref] = useState(() => getTableChartPref());
  // Aparência › Gráfico nas tabelas: desligado, nem o botão aparece.
  const grafico = useAparencia((s) => s.graficoTabela);
  const [colIndices, setColIndices] = useState<number[]>(() => tabelas.map(() => 0));
  useEffect(() => {
    if (colIndices.length !== tabelas.length) setColIndices(tabelas.map(() => 0));
  }, [tabelas.length, colIndices.length]);

  return (
    <View style={[styles.wrap, flashing && { backgroundColor: theme.tokens.accent.dim, borderRadius: theme.base.radius.md }]}>
      {proposed ? <Text style={styles.planLabel}>{m.chat_plan_proposto()}</Text> : null}
      {parts.map((p, i) => ('question' in p
        ? <LetteredLine key={i} question={p.question} picked={picks?.get(p.question.number)} onPick={onPick} prominent={prominent} tour={i === firstQuestion} />
        : 'mermaid' in p
        ? <MermaidBlock key={i} source={p.mermaid} serverId={serverId} md={md} />
        : content[i]))}
      {complete && picksKey
        ? <LetteredSendLive route={picksKey} onSend={onSendAnswers} prominent={prominent} busy={sendingAnswers} />
        : null}
      {grafico && tabelas.length > 0 ? (
        <View style={styles.tableBlock}>
          <Pressable
            onPress={() => {
              const next = pref === 'chart' ? 'table' : 'chart';
              setPref(next);
              setTableChartPref(next);
            }}
            style={[styles.chartBtn, { borderColor: theme.tokens.border.subtle, backgroundColor: superficie(theme) }]}
            accessibilityRole="button"
          >
            <Text style={[styles.chartBtnText, { color: theme.tokens.accent.base }]}>
              {pref === 'chart' ? m.tabela_botao_tabela() : m.tabela_botao_grafico()}
            </Text>
          </Pressable>
          {pref === 'chart'
            ? tabelas.map((t, idx) => (
                <TableChart
                  key={idx}
                  tabela={t}
                  coluna={colIndices[idx] ?? 0}
                  onColuna={(c) =>
                    setColIndices((prev) => {
                      const copy = [...prev];
                      copy[idx] = c;
                      return copy;
                    })
                  }
                />
              ))
            : null}
        </View>
      ) : null}
      {paths.length > 0 || remote.length > 0 ? (
        // Mesma ordem do `messageAttachments` do core (citados, depois remotos): a chave casa com a galeria da conversa.
        <CitedFiles refs={paths} remote={remote} sessionName={sessionName} serverId={serverId} ts={ts}
          eventId={drawsLocal ? eventId : undefined} />
      ) : null}
      {hasCodigos ? (
        <View style={styles.atts}>
          {codigos.map((p) => (
            <ArquivoChip
              key={p}
              caminho={p}
              onPress={() => abrirArquivo(p)}
            />
          ))}
        </View>
      ) : null}
      <View style={styles.meta}><BubbleActions text={text} ts={ts} serverId={serverId} /></View>
    </View>
  );
});

function LetteredMarkdown({ layout, md, render }: {
  layout: LetteredPresentation;
  md: MarkdownStyle;
  render: (span: Span, style: MarkdownStyle) => ReactNode;
}) {
  const { theme } = useUnistyles();
  const { base, tokens, conversa, accentText } = theme;
  const common = {
    ...md,
    link: { ...md.link, color: accentText },
    code: { ...md.code, color: tokens.text.secondary, backgroundColor: tokens.bg.surface },
  };
  // Um enunciado que começa em "1." é lista para o renderizador.
  const heading = {
    fontSize: base.text.xl * conversa.texto, lineHeight: Math.round(LH.h2 * conversa.texto * conversa.linha),
    fontWeight: base.weight.semibold, color: tokens.text.primary,
  };
  const prompt = { ...common, paragraph: heading, list: { ...heading, markerColor: heading.color } };
  const title = { ...common, paragraph: { ...md.paragraph, fontWeight: base.weight.semibold } };
  const explanation = { ...common, paragraph: { ...md.paragraph, color: tokens.text.secondary } };
  const label = {
    fontSize: base.text.xs * conversa.texto, lineHeight: Math.round(theme.type.meta.lineHeight * conversa.texto * conversa.linha),
    fontWeight: base.weight.semibold, color: tokens.text.secondary,
  };
  const letter = { ...common, paragraph: label };
  const marked = { ...common, paragraph: { ...label, color: accentText } };
  return <View style={styles.question}>
    {render(layout.prompt, prompt)}
    {layout.options.map((option) => (
      <View key={option.letter[0]} style={styles.option}>
        <View style={[styles.letter, option.recommendation && styles.recommended]}>
          {render(option.letter, option.recommendation ? marked : letter)}
        </View>
        <View style={styles.optionBody}>
          <View style={styles.optionTitle}>
            <View style={styles.titleText}>{render(option.title, title)}</View>
            {option.recommendation ? <View style={[styles.tag, styles.recommended]}>
              {render(option.recommendation, marked)}
            </View> : null}
          </View>
          {option.explanation[0] < option.explanation[1] ? render(option.explanation, explanation) : null}
        </View>
      </View>
    ))}
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  question: { gap: theme.base.space[3] },
  option: { flexDirection: 'row', alignItems: 'flex-start', gap: theme.base.space[3] },
  letter: {
    minWidth: theme.base.space[6], minHeight: theme.base.space[6], alignItems: 'center', justifyContent: 'center',
    backgroundColor: theme.tokens.bg.surface, borderRadius: theme.base.radius.xs,
  },
  optionBody: { flex: 1, gap: theme.base.space[0.5] },
  optionTitle: { flexDirection: 'row', flexWrap: 'wrap', alignItems: 'center', columnGap: theme.base.space[2], rowGap: theme.base.space[1] },
  titleText: { maxWidth: '100%' },
  tag: { maxWidth: '100%', paddingHorizontal: theme.base.space[1.5], paddingVertical: theme.base.space[0.5], borderRadius: theme.base.radius.xs },
  recommended: { backgroundColor: theme.selection },
  planLabel: {
    color: theme.tokens.accent.base,
    fontSize: theme.base.text.sm,
    fontWeight: theme.base.weight.semibold,
  },
  // Sem bolha, como no nativo: texto corrido na largura toda. Só tabela, código e anexo têm caixa,
  // e essa caixa vem da superficie() para seguir Transparência e Solidez.
  wrap: {
    alignSelf: 'stretch',
    gap: theme.base.space[2],
  },
  // Hora e ⋯ pertencem ao texto de cima: colados nele, longe da próxima linha da conversa.
  meta: { marginTop: -theme.base.space[1.5] },
  atts: {
    flexDirection: 'row',
    flexWrap: 'wrap',
    gap: theme.base.space[2],
    marginTop: theme.base.space[1],
  },
  tableBlock: {
    gap: theme.base.space[2],
    marginTop: theme.base.space[1],
  },
  chartBtn: {
    alignSelf: 'flex-start',
    paddingHorizontal: theme.base.space[3],
    paddingVertical: theme.base.space[1],
    borderRadius: theme.base.radius.full,
    borderWidth: 1,
  },
  chartBtnText: {
    fontSize: theme.base.text.sm,
    fontWeight: theme.base.weight.semibold,
  },
}));

/** Com uma letra em cada pergunta, o Enviar do campo de mensagem também aparece na bolha, com o que vai sair.
 *  Só esta peça acompanha o texto digitado: a bolha inteira não redesenha a cada tecla. */
const LetteredSendLive = memo(function LetteredSendLive({ route, onSend, prominent, busy }: {
  route: string; onSend: () => void; prominent: boolean; busy: boolean;
}) {
  const preview = useComposerSend((s) => s[route]?.text.trim() ?? '');
  return preview ? <LetteredSend preview={preview} onSend={onSend} prominent={prominent} busy={busy} /> : null;
});
