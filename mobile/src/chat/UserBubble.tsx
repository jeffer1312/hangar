import { Suspense, lazy, memo, useMemo, useState, type ReactNode, type Ref } from 'react';
import { Pressable, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { InlineText } from './InlineText';
import type { MediaItem } from './ImageThumb';
import { THUMB_BOX, thumbWidth } from './thumbs';
import { AttachmentGallery, uploadedMedia } from './AttachmentGallery';
import { childRequest, fileKind, hasContextRefs, parseImageMessage, parsePeerMessage, parseRealtimeDelegation, transcriptImageUrlNative, uploadUrlNative, userMessageFiles, fileAuthHeader, withoutSubagentTag, type QuoteRef, type TaskCard } from '@hangar/core';
import { ContextRefView } from './ContextRefView';
import * as m from '@hangar/core/src/paraglide/messages';
import { BubbleActions } from './BubbleActions';
import { TaskCardBubble } from './TaskCardBubble';
import { superficie } from '../theme/superficie';
import { useServers } from '../stores/servers';
import { Icon } from '../ui/Icon';
import { useRouteBase } from '../net/routeBase';
import { voiceRequestOf } from '../stores/voiceRequest';

// Sob demanda: quase nenhuma bolha tem áudio, e o tocador nativo só carrega com a primeira que tem.
const VoiceMessageClip = lazy(async () => ({ default: (await import('./VoiceAttachments')).VoiceMessageClip }));

// Bolha do usuário: pequena, à direita, no fundo superficie(0.8) — o mesmo degrau da bolha do nativo,
// e por isso acompanha Transparência e Solidez. Se parseImageMessage(text) não nulo → legenda +
// miniaturas. As ações (copiar, compartilhar) não ficam à mostra: o toque longo abre a linha embaixo.
export const UserBubble = memo(function UserBubble({ text, sessionName, serverId, ts, eventId, imageCount = 0, onQuoteClick, bubbleRef, requestFrom, card }: {
  text: string;
  sessionName?: string;
  serverId?: string;
  ts?: number | null;
  eventId?: string;
  /** Imagens coladas no TERMINAL: vêm do transcript por /transcript-image, não do texto. */
  imageCount?: number;
  /** Toque numa citação: rola até a resposta de origem. */
  onQuoteClick?: (ref: QuoteRef) => void;
  /** A caixa da bolha, para quem precisa saber onde ela está na tela. */
  bubbleRef?: Ref<View>;
  /** Na conversa do subagente: quem o abriu, dono do primeiro pedido. */
  requestFrom?: string;
  /** `ChatEvent.task_card`: o pedido de uma tarefa agendada vira cartão. */
  card?: TaskCard | null;
}) {
  const { theme } = useUnistyles();
  const server = useServers((s) => s.servers.find((x) => x.id === serverId) ?? null);
  // Mesmo objeto entre renders: o `FileCard` é memo e o `run` dele depende dos headers.
  const authHeaders = useMemo(() => (server ? fileAuthHeader(server) : undefined), [server]);
  const voice = parseRealtimeDelegation(text);
  const [showOriginal, setShowOriginal] = useState(false);
  const [acoes, setAcoes] = useState(false);
  const parsed = parseImageMessage(text);
  const peer = parsePeerMessage(parsed?.caption ?? text);
  const peerColor = peer?.scope === 'external' ? theme.tokens.status.error
    : peer?.scope === 'group' ? theme.tokens.status.warning
      : peer?.scope === 'panel' ? theme.tokens.text.muted : theme.tokens.accent.base;
  const peerLabel = peer ? (peer.scope === 'group' ? m.board_peer_grupo({ n: peer.from })
    : peer.scope === 'panel' ? m.board_peer_painel({ n: peer.from })
      : peer.scope === 'external' ? m.board_peer_fora({ n: peer.from }) : m.board_peer_de({ n: peer.from })) : null;
  const peerAccessibilityLabel = peer ? (peer.scope === 'group' ? m.peer_message_group_sender({ name: peer.from })
    : peer.scope === 'panel' ? m.peer_message_panel_sender({ name: peer.from })
      : peer.scope === 'external' ? m.peer_message_external_sender({ name: peer.from }) : m.peer_message_sender({ name: peer.from })) : undefined;
  const emptyPeer = !!peer && !peer.text.trim();
  const body = peer ? (emptyPeer ? m.peer_message_empty() : withoutSubagentTag(peer.text)) : text;
  const doTerminal = imageCount > 0 && !!sessionName && !!eventId;
  const hasImages = (!!parsed && !!sessionName) || doTerminal;
  const caption = peer ? body : (parsed ? parsed.caption : doTerminal ? text : '');
  // A mesma separação que a galeria da conversa usa (core): a foto escrita e colada sai uma vez, e o
  // vídeo anexado como `arquivo:` é mídia que toca no visor.
  const attached = sessionName ? userMessageFiles(text, doTerminal ? imageCount : 0) : null;
  const filenames = attached?.images ?? [];
  // Recalcula as URLs quando a rota do servidor muda; o valor em si sai do `baseOf` dentro delas.
  useRouteBase(server);
  const videos = attached?.videos ?? [];
  const otherFiles = parsed?.files.filter((f) => fileKind(f) !== 'video') ?? [];
  // A fala que foi como áudio toca numa pílula; o áudio anexado pela pessoa continua no card, que o baixa.
  const spoken = otherFiles.flatMap((file) => {
    const said = voiceRequestOf(text, file);
    return said ? [{ file, ...said }] : [];
  });
  const cards = otherFiles.filter((f) => !spoken.some((x) => x.file === f));
  const uploadUrl = (fn: string, width?: number) => uploadUrlNative(sessionName!, fn, server ?? undefined, width);
  const galeria: MediaItem[] = hasImages && server ? [
    ...uploadedMedia(videos, filenames, uploadUrl, fileAuthHeader(server)),
    ...(doTerminal ? Array.from({ length: imageCount }, (_, i): MediaItem => ({
      uri: transcriptImageUrlNative(sessionName!, eventId!, i, server),
      thumbUri: transcriptImageUrlNative(sessionName!, eventId!, i, server, thumbWidth(THUMB_BOX)),
      headers: fileAuthHeader(server),
      name: m.anexos_imagem_enviada(),
      kind: 'image',
    })) : []),
  ] : [];
  const alternar = () => setAcoes((v) => !v);
  const linkProps = { plain: true, selectable: false, onLinkLongPress: alternar };
  // Legenda com citação ou elemento (bloco <hangar-ref>): segmentos no lugar do texto cru.
  const renderCaption = (t: string) => (hasContextRefs(t)
    ? <ContextRefView text={t} serverId={serverId} onLinkLongPress={alternar} onQuoteClick={onQuoteClick} />
    : <InlineText {...linkProps} style={[styles.txt, { color: theme.tokens.text.primary }]}>{t}</InlineText>);

  // O texto não é `selectable`: no Android a seleção come o toque longo que abre as ações, e copiar
  // já está lá.
  // `largo`: o card de arquivo tem width 100%; numa bolha que encolhe ao conteúdo, ele a esticava
  // além da coluna e ela vazava pela esquerda. Com card, a bolha ocupa a coluna inteira.
  const bolha = (conteudo: ReactNode, textoAcoes: string, voz = false, largo = false, isRequest = false) => (
    <View style={[styles.col, (voz || isRequest) && styles.colVoz, largo && styles.colLarga]}>
      <Pressable
        ref={bubbleRef}
        onLongPress={alternar}
        delayLongPress={350}
        style={[styles.bubble, voz && styles.voice, largo && styles.bubbleLarga, peer && { borderWidth: 1, borderColor: peerColor }]}
        accessibilityActions={[{ name: 'longpress', label: m.navbar_mais_acoes() }]}
        onAccessibilityAction={(e) => { if (e.nativeEvent.actionName === 'longpress') alternar(); }}
      >
        {peerLabel ? <View accessible accessibilityLabel={peerAccessibilityLabel} style={[styles.peerChip, { borderColor: peerColor }]}>
          <Text accessible={false} style={[styles.voiceLabel, { color: peerColor }]}>{peerLabel}</Text>
        </View> : null}
        {conteudo}
      </Pressable>
      {acoes ? <BubbleActions text={emptyPeer ? text : textoAcoes} ts={ts} ouvir={false} defaultOpen align={voz || isRequest ? 'start' : 'end'} /> : null}
    </View>
  );

  if (card) return <TaskCardBubble card={card} text={text} />;

  const request = requestFrom ? childRequest(text) : null;
  if (request !== null) {
    return (
      <View style={styles.request}>
        <View style={styles.requestFrom}>
          <Icon name="Bot" size={13} color={theme.tokens.text.muted} />
          <Text style={[styles.requestText, { color: theme.tokens.text.muted }]} numberOfLines={1}>{m.subagent_request_from({ name: requestFrom! })}</Text>
        </View>
        {bolha(renderCaption(request), request, false, false, true)}
      </View>
    );
  }

  if (voice) {
    return bolha(
      <>
        <Text style={[styles.voiceLabel, { color: theme.tokens.text.secondary }]}>{m.voice_message_origin()}</Text>
        <InlineText {...linkProps} style={[styles.txt, { color: theme.tokens.text.primary }]}>{voice.input}</InlineText>
        <Pressable accessibilityRole="button" accessibilityState={{ expanded: showOriginal }}
          onPress={() => setShowOriginal(value => !value)} style={styles.detailsButton}>
          <Text style={{ color: theme.tokens.text.secondary }}>{m.voice_message_original()}</Text>
        </Pressable>
        {showOriginal ? <InlineText {...linkProps} style={[styles.txt, { color: theme.tokens.text.secondary }]}>{text}</InlineText> : null}
      </>,
      voice.input,
      true,
    );
  }

  // Se há imagens válidas, exibe legenda + thumbnails; senão fallback texto cru
  if (hasImages) {
    if (!server) return bolha(<>
      {caption ? <InlineText {...linkProps} style={[styles.txt, { color: theme.tokens.text.primary }]}>{caption}</InlineText> : null}
      <Text style={[styles.txt, { color: theme.tokens.status.error }]} accessibilityRole="alert">{m.chat_servidor_removido()}</Text>
    </>, caption || body);
    // galeria vazia = foto única absorvida como anexo real: mostra só a legenda, ou o texto original
    if (galeria.length === 0 && otherFiles.length === 0) {
      const display = caption || body;
      return bolha(renderCaption(display), display);
    }
    return bolha(
      <>
        {caption ? renderCaption(caption) : null}
        {/* Anexo que não é foto (`📎 arquivo:`): o card de download, embaixo das miniaturas. */}
        <AttachmentGallery media={galeria} files={cards} url={uploadUrl} headers={authHeaders} galleryKey={eventId} />
        {spoken.map(({ file, durationMs }) => (
          <View key={file} style={styles.clip}>
            <Suspense fallback={null}><VoiceMessageClip clip={{ id: file, uri: uploadUrl(file), headers: authHeaders, durationMs }} /></Suspense>
          </View>
        ))}
      </>,
      caption || body,
      false,
      cards.length > 0,
    );
  }

  return bolha(renderCaption(body), body);
});

const styles = StyleSheet.create((theme) => ({
  col: {
    alignSelf: 'flex-end',
    alignItems: 'flex-end',
    maxWidth: '82%',
    gap: theme.base.space[1],
  },
  colVoz: { alignSelf: 'flex-start', alignItems: 'flex-start' },
  request: { gap: theme.base.space[2] },
  requestFrom: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5] },
  requestText: { flexShrink: 1, fontSize: theme.base.text.xs },
  colLarga: { width: '82%' },
  bubbleLarga: { alignSelf: 'stretch' },
  clip: { minHeight: 44, minWidth: 44, alignSelf: 'flex-start' },
  bubble: {
    backgroundColor: superficie(theme, 0.8),
    borderRadius: theme.base.radius.md,
    paddingHorizontal: theme.base.space[3],
    paddingVertical: theme.base.space[2],
    gap: theme.base.space[2],
  },
  txt: {
    fontSize: theme.base.text.base * theme.conversa.texto,
  },
  // Delegação por voz: borda fina em vez de cor, que fica para estado e aviso.
  voice: { borderWidth: 1, borderColor: theme.tokens.border.default },
  voiceLabel: { fontWeight: theme.base.weight.semibold, fontSize: theme.base.text.sm },
  peerChip: { alignSelf: 'flex-start', borderWidth: 1, borderRadius: theme.base.radius.full, paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[0.5] },
  detailsButton: { minHeight: 44, justifyContent: 'center' },
}));
