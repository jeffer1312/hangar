import { View } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import { fileKind } from '@hangar/core';
import { ImageThumb, type MediaItem } from './ImageThumb';
import { FileCard } from './FileCard';
import { thumbWidthFor } from './thumbs';
import { superficie } from '../theme/superficie';

/** De onde vem cada anexo publicado (sessão ou Assistente); `width` pede a miniatura. */
export type UploadUrl = (file: string, width?: number) => string;

/** Vídeos e depois imagens, com a miniatura reduzida pelo servidor quando o formato tem uma. */
export function uploadedMedia(videos: readonly string[], images: readonly string[], url: UploadUrl, headers?: Record<string, string>): MediaItem[] {
  return [
    ...videos.map((name): MediaItem => ({ uri: url(name), headers, name, kind: 'video' })),
    ...images.map((name): MediaItem => {
      const width = thumbWidthFor(name);
      return { uri: url(name), thumbUri: width ? url(name, width) : undefined, headers, name, kind: 'image' };
    }),
  ];
}

/** Separa os anexos publicados: vídeo e imagem vão ao visor, o resto vira cartão de arquivo. */
export function splitUploaded(files: readonly string[]): { videos: string[]; images: string[]; others: string[] } {
  const out = { videos: [] as string[], images: [] as string[], others: [] as string[] };
  for (const f of files) {
    const kind = fileKind(f);
    (kind === 'video' ? out.videos : kind === 'image' ? out.images : out.others).push(f);
  }
  return out;
}

/**
 * As miniaturas que abrem no visor e, embaixo, os cartões de arquivo de uma mensagem. `galleryKey` (o id do evento)
 * deixa o visor passar pela conversa inteira; `filesStyle` embrulha os cartões numa coluna própria.
 */
export function AttachmentGallery({ media, files, url, headers, galleryKey, thumbsStyle, filesStyle, onMediaFailed, onFileMissing }: {
  media: MediaItem[]; files: readonly string[]; url: UploadUrl; headers?: Record<string, string>; galleryKey?: string;
  thumbsStyle?: object; filesStyle?: object;
  /** A miniatura que não carregou e o arquivo que o servidor não tem mais (404), pelo nome publicado. */
  onMediaFailed?: (name: string) => void; onFileMissing?: (name: string) => void;
}) {
  const cards = files.map((f) => <FileCard key={f} uri={url(f)} headers={headers} name={f} onMissing={onFileMissing && (() => onFileMissing(f))} />);
  return <>
    {media.length ? <View style={[styles.thumbs, thumbsStyle]}>
      {/* A URI muda com a rota (LAN ↔ Tailscale); como chave, remontaria a miniatura e fecharia o visor. */}
      {media.map((item, i) => <ImageThumb key={i} items={media} index={i} style={styles.thumb}
        galleryKey={galleryKey ? `${galleryKey}#${i}` : undefined} onFailed={onMediaFailed && (() => onMediaFailed(item.name))} />)}
    </View> : null}
    {cards.length && filesStyle ? <View style={filesStyle}>{cards}</View> : cards}
  </>;
}

const styles = StyleSheet.create((theme) => ({
  thumbs: {
    flexDirection: 'row',
    flexWrap: 'wrap',
    gap: theme.base.space[2],
  },
  thumb: {
    width: 96,
    height: 96,
    borderRadius: theme.base.radius.md,
    backgroundColor: superficie(theme, 0.8),
  },
}));
