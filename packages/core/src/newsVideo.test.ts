import { describe, expect, it } from 'vitest';
import { isHostedMedia, newsVideo } from './newsVideo';

const site = 'https://hangar.dev.br/assets/media/tutorials/v';
const video = { url: `${site}.mp4`, preview: `${site}-preview.mp4`, poster: `${site}.jpg`, duration: '1:23' };

describe('newsVideo', () => {
  it('aceita só arquivo no site do Hangar, com a mesma regra do servidor', () => {
    expect(isHostedMedia(`${site}.mp4`)).toBe(true);
    for (const url of ['http://hangar.dev.br/v.mp4', 'https://hangar.dev.br/', 'https://hangar.dev.br.evil.com/v.mp4',
      'https://evil.com/https://hangar.dev.br/v.mp4', 'https://hangar.dev.br/a b.mp4', 'https://hangar.dev.br/a"b.mp4',
      'https://hangar.dev.br/@x', 'https://hangar.dev.br/á.mp4']) {
      expect(isHostedMedia(url), url).toBe(false);
    }
  });

  it('um arquivo fora do site tira o vídeo do cartão', () => {
    expect(newsVideo(video)).toBe(video);
    expect(newsVideo({ ...video, poster: 'https://evil.com/c.jpg' })).toBeUndefined();
    expect(newsVideo(undefined)).toBeUndefined();
  });

  it('sem um dos quatro campos, ou com duração fora do formato, o cartão fica sem vídeo', () => {
    const { preview: _, ...noPreview } = video;
    expect(newsVideo(noPreview as typeof video)).toBeUndefined();
    const { duration: __, ...noDuration } = video;
    expect(newsVideo(noDuration as typeof video)).toBeUndefined();
    for (const duration of ['83', '1:2', '1:234', 'a:bc', '123:45']) expect(newsVideo({ ...video, duration }), duration).toBeUndefined();
    const long = { ...video, duration: '1:02:03' };
    expect(newsVideo(long)).toBe(long);
  });
});
