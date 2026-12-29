import { expect, test, vi } from 'vitest';

const clearMemoryCache = vi.fn(() => Promise.resolve(true));
vi.mock('expo-image', () => ({ Image: { clearMemoryCache } }));

import { registerMemoryTrimmer, registerMemoryWarningTrimmer, trimMemoryOnBackground, trimMemoryOnWarning } from './memoryTrim';

test('executa todos os trimmers registrados e limpa cache de imagens sem interromper se um falhar', async () => {
  const ok = vi.fn();
  const boom = vi.fn(() => { throw new Error('falha'); });
  const unsub1 = registerMemoryTrimmer(boom);
  const unsub2 = registerMemoryTrimmer(ok);
  try {
    await trimMemoryOnBackground();
    expect(boom).toHaveBeenCalledTimes(1);
    expect(ok).toHaveBeenCalledTimes(1);
    expect(clearMemoryCache).toHaveBeenCalledTimes(1);

    unsub2();
    await trimMemoryOnBackground();
    expect(ok).toHaveBeenCalledTimes(1);
  } finally {
    unsub1();
    unsub2();
  }
});

test('trimMemoryOnWarning executa trimmers de aviso além da limpeza de segundo plano', async () => {
  const warn = vi.fn();
  const bg = vi.fn();
  const unsubWarn = registerMemoryWarningTrimmer(warn);
  const unsubBg = registerMemoryTrimmer(bg);
  try {
    await trimMemoryOnBackground();
    expect(warn).not.toHaveBeenCalled();
    expect(bg).toHaveBeenCalledTimes(1);

    await trimMemoryOnWarning();
    expect(warn).toHaveBeenCalledTimes(1);
    expect(bg).toHaveBeenCalledTimes(2);
  } finally {
    unsubWarn();
    unsubBg();
  }
});
