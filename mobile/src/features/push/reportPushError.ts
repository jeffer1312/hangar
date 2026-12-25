import { registrarDiag } from '@hangar/core';

export const reportPushError = (e: unknown) => {
  registrarDiag({ evento: 'push.register_failed', nivel: 'erro', codigo: 'expo_push_register_failed', detalhe: e instanceof Error ? e.message : String(e) });
};
