import { expect, test, vi } from 'vitest';

const clearMemoryCache = vi.fn(() => Promise.resolve(true));
vi.mock('expo-image', () => ({ Image: { clearMemoryCache } }));

import { registerMemoryTrimmer, trimMemoryOnBackground } from './memoryTrim';

test('executa todos os trimmers registrados e limpa cache de imagens sem interromper se um falhar', async () => {
  const ok = vi.fn();
  const boom = vi.fn(() => { throw new Error('falha'); });
  const unsub1 = registerMemoryTrimmer(boom);
  const unsub2 = registerMemoryTrimmer(ok);
  try {
    trimMemoryOnBackground();
    await Promise.resolve();
    expect(boom).toHaveBeenCalledTimes(1);
    expect(ok).toHaveBeenCalledTimes(1);
    expect(clearMemoryCache).toHaveBeenCalledTimes(1);

    unsub2();
    trimMemoryOnBackground();
    expect(ok).toHaveBeenCalledTimes(1);
  } finally {
    unsub1();
    unsub2();
  }
});
