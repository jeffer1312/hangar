import { beforeEach, expect, it, vi } from 'vitest';

const { memory, broken } = vi.hoisted(() => ({ memory: new Map<string, boolean>(), broken: { on: false } }));
vi.mock('../../stores/prefs', () => ({ prefs: {
  getBoolean: (key: string) => { if (broken.on) throw new Error('sem armazenamento'); return memory.get(key); },
  set: (key: string, value: boolean) => { if (broken.on) throw new Error('sem armazenamento'); memory.set(key, value); },
} }));

beforeEach(() => { memory.clear(); broken.on = false; vi.resetModules(); });

it('o cartão do vídeo aparece até a primeira abertura e continua compacto depois de reabrir o app', async () => {
  const { useMemoryVideoSeen } = await import('./memoryVideoSeen');
  expect(useMemoryVideoSeen.getState().seen).toBe(false);
  useMemoryVideoSeen.getState().markSeen();
  expect(useMemoryVideoSeen.getState().seen).toBe(true);
  expect(memory.get('memory.videoSeen')).toBe(true);
  vi.resetModules();
  const reopened = await import('./memoryVideoSeen');
  expect(reopened.useMemoryVideoSeen.getState().seen).toBe(true);
});

it('sem armazenamento, o visto vale só enquanto o app está aberto', async () => {
  broken.on = true;
  const { useMemoryVideoSeen } = await import('./memoryVideoSeen');
  expect(useMemoryVideoSeen.getState().seen).toBe(false);
  useMemoryVideoSeen.getState().markSeen();
  expect(useMemoryVideoSeen.getState().seen).toBe(true);
});

it('o visto do Assistente é guardado à parte do da Memória', async () => {
  const { useAssistantVideoSeen, useMemoryVideoSeen } = await import('./memoryVideoSeen');
  useAssistantVideoSeen.getState().markSeen();
  expect(memory.get('assistant.videoSeen')).toBe(true);
  expect(useMemoryVideoSeen.getState().seen).toBe(false);
});
