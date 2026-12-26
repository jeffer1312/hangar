import * as m from '@hangar/core/src/paraglide/messages';

// O envio nativo junta sob a mesma exceção a queda da rede e o arquivo que ele não conseguiu abrir.
const CONNECTION_LOST = /Unable to upload a file: (?!File does not exist|Failed to create)/;

/** Tamanho do arquivo no disco, para o prazo do upload; ilegível, o prazo fica no mínimo. */
export async function diskFileSize(uri: string): Promise<number | undefined> {
  try {
    const { File } = await import('expo-file-system');
    return new File(uri).size ?? undefined;
  } catch {
    return undefined;
  }
}

// `fetch` que sobe o arquivo do disco pelo envio nativo, ignorando o `body`. O fetch do Expo lê o
// arquivo inteiro para o JS e o reconverte por base64 ao enviar: um zip grande estoura o Hermes.
export function sendFromDisk(uri: string): typeof fetch {
  return async (input, init) => {
    const signal = init?.signal ?? undefined;
    const url = typeof input === 'string' ? input : input instanceof URL ? input.href : input.url;
    try {
      // Carregado só no envio: a tela que importa este módulo não arrasta o módulo nativo junto.
      const { File } = await import('expo-file-system');
      const result = await new File(uri).upload(url, {
        httpMethod: 'POST',
        headers: init?.headers as Record<string, string>,
        // No iOS, em primeiro plano, sair do app no meio derruba o envio.
        sessionType: 'background',
        signal,
      });
      return new Response(result.body, { status: result.status, headers: result.headers });
    } catch (e) {
      // O envio nativo rejeita com AbortError genérico; o motivo do sinal diz que foi o prazo.
      if (signal?.aborted) throw signal.reason;
      if (e instanceof Error && CONNECTION_LOST.test(e.message)) throw new Error(m.attachment_upload_connection_lost(), { cause: e });
      throw e;
    }
  };
}
