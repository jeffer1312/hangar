import { memo, useMemo, useState } from 'react';
import { Pressable, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { sentFiles, sentFilesOf, type ChatEvent, type FileRef } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { ImageThumb, type MediaItem } from './ImageThumb';
import { AudioChip } from './AudioChip';
import { FileCard } from './FileCard';
import { DocumentViewer, type DocumentItem } from '../features/attachments/DocumentViewer';
import { attachmentHeaders, attachmentThumbUri, attachmentUri } from '../features/attachments/attachmentUrls';
import { Icon, type IconName } from '../ui/Icon';
import { superficie } from '../theme/superficie';
import { useServers } from '../stores/servers';
import { useRouteBase } from '../net/routeBase';

const NO_REFS: readonly FileRef[] = [];

type Shown = FileRef & { uri: string; thumbUri?: string; headers?: Record<string, string>; galleryIndex: number };

// Anexos de uma resposta: os caminhos citados (rota /file, que só serve caminho que aparece no transcript) e a mídia
// remota por URL. Imagem e vídeo formam UMA galeria no visor. Serve à bolha, ao SendUserFile e às imagens de uma pergunta.
export const CitedFiles = memo(function CitedFiles({ refs, remote = NO_REFS, sessionName, serverId, ts, eventId, galleryKeys }: {
  refs: readonly FileRef[];
  /** Mídia por URL http(s) (`parseMediaUrls`), depois dos citados; não precisa da sessão. */
  remote?: readonly FileRef[];
  sessionName?: string;
  serverId?: string;
  ts?: number | null;
  /** Com ele, a miniatura passa pela galeria da conversa (chave `<id do evento>#<posição>`, a do `messageAttachments`). */
  eventId?: string;
  /** Chave da galeria item a item, quando os arquivos vêm de mais de um evento. */
  galleryKeys?: readonly (string | undefined)[];
}) {
  const { theme } = useUnistyles();
  const server = useServers((s) => s.servers.find((x) => x.id === serverId) ?? null);
  // A URL leva o endereço da rota, que muda sem trocar o objeto do servidor.
  const routeBase = useRouteBase(server);
  const { shown, gallery } = useMemo(() => {
    const items: Omit<Shown, 'galleryIndex'>[] = [];
    if (sessionName && server) {
      const headers = attachmentHeaders({ source: 'cited' }, server);
      for (const r of refs) {
        const a = { source: 'cited' as const, ref: r.path, eventId: eventId ?? '', name: r.name, kind: r.kind };
        items.push({ ...r, uri: attachmentUri(a, sessionName, server), thumbUri: attachmentThumbUri(a, sessionName, server), headers });
      }
    }
    for (const r of remote) items.push({ ...r, uri: r.url ?? r.path });
    const gallery: MediaItem[] = [];
    const shown = items.map((a): Shown => ({
      ...a,
      galleryIndex: a.kind === 'image' || a.kind === 'video'
        ? gallery.push({ uri: a.uri, thumbUri: a.thumbUri, headers: a.headers, name: a.name, kind: a.kind }) - 1
        : -1,
    }));
    return { shown, gallery };
  }, [refs, remote, sessionName, server, routeBase, eventId]);
  const [doc, setDoc] = useState<DocumentItem | null>(null);
  const removed = !!sessionName && refs.length > 0 && !server;

  if (!shown.length && !removed) return null;
  return (
    <>
      {removed ? <Text style={{ color: theme.tokens.status.error }} accessibilityRole="alert">{m.chat_servidor_removido()}</Text> : null}
      {shown.length > 0 ? (
        <View style={styles.atts}>
          {shown.map((r, pos) => {
            if (r.kind === 'image' || r.kind === 'video') {
              const galleryKey = galleryKeys ? galleryKeys[pos] : eventId ? `${eventId}#${pos}` : undefined;
              return <ImageThumb key={r.path} items={gallery} index={r.galleryIndex} style={styles.thumb} revealTs={ts ?? null} galleryKey={galleryKey} />;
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
        </View>
      ) : null}
      {/* Servidor removido com o documento aberto: o que pedia o token dele fecha. */}
      <DocumentViewer doc={doc?.headers && !server ? null : doc} onClose={() => setDoc(null)} />
    </>
  );
});

// O que os SendUserFile de um trecho mandaram, abaixo do trecho: aberto ou fechado, o arquivo fica à vista.
export const SentFiles = memo(function SentFiles({ parts, sessionName, serverId }: {
  parts: ChatEvent[];
  sessionName: string;
  serverId?: string;
}) {
  const { refs, galleryKeys, ts } = useMemo(() => {
    // Cada arquivo leva a chave da galeria do primeiro envio dele, a do `messageAttachments` daquela chamada.
    const keyOf = new Map<string, string>();
    let ts: number | null = null;
    for (const ev of parts) {
      const sent = sentFiles(ev);
      if (sent.length) ts = ev.ts ?? ts;
      sent.forEach((r, i) => { if (!keyOf.has(r.path)) keyOf.set(r.path, `${ev.id}#${i}`); });
    }
    const refs = sentFilesOf(parts);
    return { refs, galleryKeys: refs.map((r) => keyOf.get(r.path)), ts };
  }, [parts]);
  return <CitedFiles refs={refs} sessionName={sessionName} serverId={serverId} ts={ts} galleryKeys={galleryKeys} />;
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
