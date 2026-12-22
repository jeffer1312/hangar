/** O texto do erro sem o "409: " que o cliente HTTP põe na frente: o número não ajuda quem lê. */
export const errorText = (e: unknown) => (e instanceof Error ? e.message : String(e)).replace(/^\d{3}: /, '');
