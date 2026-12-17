import type { UpdateNewsVideo } from './types';

const SITE = 'https://hangar.dev.br/';

/** Arquivo no site do Hangar, a mesma regra do servidor (`crates/hangar-docs`) e do desktop. */
export function isHostedMedia(url: string): boolean {
  if (!url.startsWith(SITE)) return false;
  const path = url.slice(SITE.length);
  return path.length > 0 && [...path].every((c) => c > ' ' && c <= '~' && !'@\\"\'<>'.includes(c));
}

/** O vídeo da novidade só com os três arquivos no site; fora dele o cartão fica sem vídeo, como no desktop. */
export function newsVideo(video: UpdateNewsVideo | undefined): UpdateNewsVideo | undefined {
  return video && [video.url, video.preview, video.poster].every(isHostedMedia) ? video : undefined;
}
