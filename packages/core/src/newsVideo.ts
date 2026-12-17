import type { UpdateNewsVideo } from './types';

const SITE = 'https://hangar.dev.br/';

/** Arquivo no site do Hangar, a mesma regra do servidor (`crates/hangar-docs`) e do desktop. */
export function isHostedMedia(url: string): boolean {
  if (!url.startsWith(SITE)) return false;
  const path = url.slice(SITE.length);
  return path.length > 0 && [...path].every((c) => c > ' ' && c <= '~' && !'@\\"\'<>'.includes(c));
}

/** `m:ss` ou `h:mm:ss`, como a pílula mostra; a mesma regra do servidor. */
const CLOCK = /^\d{1,2}(:\d{2}){1,2}$/;

/** O vídeo da novidade só inteiro: os três arquivos no site e a duração. O JSON chega sem validação, e fora disso o
 *  cartão fica sem vídeo, como no desktop. */
export function newsVideo(video: UpdateNewsVideo | undefined): UpdateNewsVideo | undefined {
  if (!video) return undefined;
  const hosted = [video.url, video.preview, video.poster].every((url) => typeof url === 'string' && isHostedMedia(url));
  return hosted && typeof video.duration === 'string' && CLOCK.test(video.duration) ? video : undefined;
}
