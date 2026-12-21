// Roteiros das animações do número de agente: o quadro de cada instante, sem React, para o teste conferir os degraus.

/** `numero-de-agente`: a aba do agente é escolhida já conectada; depois uma aprovação pelo código soma uma. */
export const NUMBER_CYCLE = 7;
export const NUMBER_PICK = 1.4;
export const NUMBER_APPROVE = 4;
/** Parada: o agente conectado, já com a aprovação contada. */
export const NUMBER_STILL = 5;
export const NUMBER_STEPS = [NUMBER_PICK, NUMBER_APPROVE];

export const numberFrame = (t: number) => ({ agent: t >= NUMBER_PICK, approved: t >= NUMBER_APPROVE });

/** `ligacao-do-assistente`: a voz passa de Gemini a Codex, com a conta, e o "Ligar para mim quando for urgente" liga. */
export const CALL_CYCLE = 6.5;
export const CALL_CODEX = 1.6;
export const CALL_URGENT = 3.4;
/** Parada: Codex escolhido e o urgente ligado. */
export const CALL_STILL = 5;
export const CALL_STEPS = [CALL_CODEX, CALL_URGENT];

export const callFrame = (t: number): { voice: 'gemini' | 'codex'; urgent: boolean } =>
  ({ voice: t >= CALL_CODEX ? 'codex' : 'gemini', urgent: t >= CALL_URGENT });
