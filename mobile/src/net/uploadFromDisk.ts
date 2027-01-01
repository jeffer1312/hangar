import { AppState, Platform } from 'react-native';
import * as m from '@hangar/core/src/paraglide/messages';

const INTERRUPTED = /Unable to upload a file: (?!File does not exist)/;
const STALL_SECONDS = 30;

/** Tamanho do arquivo no disco, para o prazo do upload; ilegível, o prazo fica no mínimo. */
export async function diskFileSize(uri: string): Promise<number | undefined> {
  try {
    const { File } = await import('expo-file-system');
    return new File(uri).size ?? undefined;
  } catch {
    return undefined;
  }
}

/** O arquivo escolhido no aparelho, pronto para o core subir. */
export const diskUpload = async ({ uri, mime, size }: { uri: string; mime: string; size?: number }) =>
  ({ type: mime, size: size ?? await diskFileSize(uri), send: sendFromDisk(uri) });

// O iOS sobe poucos arquivos por vez: o que está na fila só anda quando os outros andam.
let activity = 0;

// Em segundo plano o iOS espera a rede voltar em vez de falhar, e o prazo corrido de quem chamou venceria na volta
// ao app, com o envio ainda vivo. Quem desiste é a falta de progresso, contada só com o app na frente.
function watchStall() {
  const controller = new AbortController();
  let idle = 0;
  let seen = activity;
  const timer = setInterval(() => {
    idle = AppState.currentState === 'active' && seen === activity ? idle + 1 : 0;
    seen = activity;
    if (idle >= STALL_SECONDS) controller.abort();
  }, 1000);
  return { signal: controller.signal, end: () => { clearInterval(timer); activity += 1; } };
}

// `fetch` que sobe o arquivo do disco pelo envio nativo, ignorando o `body`. O fetch do Expo lê o
// arquivo inteiro para o JS e o reconverte por base64 ao enviar: um zip grande estoura o Hermes.
export function sendFromDisk(uri: string): typeof fetch {
  return async (input, init) => {
    const signal = init?.signal ?? undefined;
    const url = typeof input === 'string' ? input : input instanceof URL ? input.href : input.url;
    const headers = init?.headers as Record<string, string>;
    const watch = Platform.OS === 'ios' ? watchStall() : null;
    try {
      // Carregado só no envio: a tela que importa este módulo não arrasta o módulo nativo junto.
      const { File } = await import('expo-file-system');
      const file = new File(uri);
      // No iOS, a sessão de segundo plano fecha o app quando o arquivo não existe.
      if (watch && !file.exists) throw new Error(m.native_attach_read_failed({ name: decodeURIComponent(headers['X-Filename'] ?? file.name) }));
      const result = await file.upload(url, {
        httpMethod: 'POST',
        headers,
        // Em primeiro plano, sair do app no meio derruba o envio. Só o iOS lê esta opção.
        sessionType: 'background',
        signal: watch?.signal ?? signal,
        ...(watch ? { onProgress: () => { activity += 1; } } : {}),
      });
      return new Response(result.body, { status: result.status, headers: result.headers });
    } catch (e) {
      // O envio nativo rejeita com AbortError genérico; o motivo do sinal diz que foi o prazo.
      if (!watch && signal?.aborted) throw signal.reason;
      if (watch?.signal.aborted || (e instanceof Error && INTERRUPTED.test(e.message))) throw new Error(m.attachment_upload_interrupted(), { cause: e });
      throw e;
    } finally {
      watch?.end();
    }
  };
}
