import { afterEach, vi } from 'vitest';
import { resetKept } from './features/config/keptState';

// Módulo nativo do app: o `expo` de verdade não carrega fora do Metro.
vi.mock('../modules/app-memory', () => ({ default: null }));

// O estado guardado das configurações sobrevive à tela de propósito; entre testes ele vazaria.
afterEach(() => resetKept());

// O aviso da IA abre uma folha e espera o toque. Fora do teste do próprio portão (aiConsent.test.ts,
// que o desfaz com vi.unmock), o aparelho já aceitou: os envios seguem como antes.
vi.mock('./features/aiConsent/aiConsent', () => ({
  hasAiConsent: () => true,
  ensureAiConsent: async () => true,
  requireAiConsent: async () => {},
  answerAiConsent: () => {},
  currentAiConsentRequest: () => null,
  subscribeAiConsent: () => () => {},
  registerAiConsentHost: () => () => {},
}));
