import { memo, useMemo, useState } from 'react';
import { Pressable, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { fileAuthHeader, fileUrlNative, sentFiles, type ChatEvent, type FileRef } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { ImageThumb, type MediaItem } from './ImageThumb';
import { AudioChip } from './AudioChip';
import { FileCard } from './FileCard';
import { DocumentViewer, type DocumentItem } from '../features/attachments/DocumentViewer';
import { Icon, type IconName } from '../ui/Icon';
import { superficie } from '../theme/superficie';
import { useServers } from '../stores/servers';
import { useRouteBase } from '../net/routeBase';
import { thumbWidthFor } from './thumbs';

// Arquivos citados por caminho fora do texto de uma resposta (o que o SendUserFile mandou, as imagens de uma pergunta),
// desenhados como os anexos da AssistantBubble. A rota /file só serve caminho que aparece no transcript.
export const CitedFiles = memo(function CitedFiles({ refs, sessionName, serverId, ts, eventId }: {
  refs: FileRef[];
  sessionName: string;
  serverId?: string;
  ts?: number | null;
  /** Com ele, a miniatura passa pela galeria da conversa (chave `<id do evento>#<posição>`, a do `messageAttachments`). */
  eventId?: string;
}) {
  const { theme } = useUnistyles();
  const server = useServers((s) => s.servers.find((x) => x.id === serverId) ?? null);
  // A URL leva o endereço da rota, que muda sem trocar o objeto do servidor.
  const routeBase = useRouteBase(server);
  const atts = useMemo(() => (server ? refs.map((r) => {
    const width = r.kind === 'image' ? thumbWidthFor(r.path) : undefined;
    return {
      ...r,
      uri: fileUrlNative(sessionName, r.path, server),
      thumbUri: width ? fileUrlNative(sessionName, r.path, server, width) : undefined,
      headers: fileAuthHeader(server) as Record<string, string> | undefined,
    };
  }) : []), [refs, sessionName, server, routeBase]);
  const galeria = useMemo<MediaItem[]>(
    () => atts.flatMap((a) => (a.kind === 'image' || a.kind === 'video' ? [{ uri: a.uri, thumbUri: a.thumbUri, headers: a.headers, name: a.name, kind: a.kind }] : [])),
    [atts],
  );
  const [doc, setDoc] = useState<DocumentItem | null>(null);

  if (!refs.length) return null;
  if (!server) return <Text style={{ color: theme.tokens.status.error }} accessibilityRole="alert">{m.chat_servidor_removido()}</Text>;
  return (
    <View style={styles.atts}>
      {atts.map((r, pos) => {
        if (r.kind === 'image' || r.kind === 'video') {
          const i = galeria.findIndex((g) => g.uri === r.uri);
          return <ImageThumb key={r.path} items={galeria} index={i} style={styles.thumb} revealTs={ts ?? null}
            galleryKey={eventId ? `${eventId}#${pos}` : undefined} />;
        }
        if (r.kind === 'audio') return <AudioChip key={r.path} uri={r.uri} headers={r.headers} name={r.name} />;
        const kind = r.kind;
        if (kind === 'document') return <FileCard key={r.path} uri={r.uri} headers={r.headers} name={r.name} />;
        const icon: IconName = kind === 'pdf' ? 'FileText' : 'Globe';
        return (
          <Pressable
            key={r.path}
            onPress={() => setDoc({ uri: r.uri, headers: r.headers, name: r.name, kind })}
            style={[styles.chip, { backgroundColor: superficie(theme), borderColor: theme.tokens.border.subtle }]}
            accessibilityRole="button"
            accessibilityLabel={m.anexos_visualizar({ nome: r.name })}
          >
            <Icon name={icon} size={14} color={theme.tokens.text.secondary} />
            <Text style={[styles.chipName, { color: theme.tokens.text.primary }]} numberOfLines={1}>{r.name}</Text>
            <Icon name="ChevronRight" size={14} color={theme.tokens.text.muted} />
          </Pressable>
        );
      })}
      <DocumentViewer doc={doc} onClose={() => setDoc(null)} />
    </View>
  );
});

// O que cada SendUserFile de um trecho mandou, abaixo do trecho: aberto ou fechado, o arquivo fica à vista.
export const SentFiles = memo(function SentFiles({ parts, sessionName, serverId }: {
  parts: ChatEvent[];
  sessionName: string;
  serverId?: string;
}) {
  const calls = useMemo(() => parts.flatMap((ev) => {
    const refs = sentFiles(ev);
    return refs.length ? [{ ev, refs }] : [];
  }), [parts]);
  return (
    <>
      {calls.map(({ ev, refs }) => (
        <CitedFiles key={ev.id} refs={refs} sessionName={sessionName} serverId={serverId} ts={ev.ts} eventId={ev.id} />
      ))}
    </>
  );
});

const styles = StyleSheet.create((theme) => ({
  atts: {
    flexDirection: 'row',
    flexWrap: 'wrap',
    gap: theme.base.space[2],
    marginTop: theme.base.space[1],
  },
  thumb: {
    width: 96,
    height: 96,
    borderRadius: theme.base.radius.md,
    backgroundColor: superficie(theme),
  },
  chip: {
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[1],
    paddingHorizontal: theme.base.space[2],
    paddingVertical: theme.base.space[1],
    borderRadius: theme.base.radius.md,
    borderWidth: 1,
    maxWidth: 220,
  },
  chipName: {
    fontSize: theme.base.text.xs,
    flexShrink: 1,
  },
}));
