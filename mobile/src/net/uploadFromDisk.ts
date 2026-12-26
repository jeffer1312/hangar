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

// Em segundo plano o iOS espera a rede voltar em vez de falhar, e o prazo corrido de quem chamou venceria na volta
// ao app, com o envio ainda vivo. Quem desiste é a falta de progresso, contada só com o app na frente.
function watchStall(signal: AbortSignal | undefined) {
  const controller = new AbortController();
  let idle = 0;
  let reason: unknown;
  const stop = (why: unknown) => { reason = why; controller.abort(); };
  const onAbort = () => { if (signal?.reason?.name !== 'TimeoutError') stop(signal?.reason); };
  const timer = setInterval(() => {
    if (AppState.currentState === 'active' && ++idle >= STALL_SECONDS) stop(new Error(m.attachment_upload_interrupted()));
  }, 1000);
  if (signal?.aborted) onAbort();
  signal?.addEventListener('abort', onAbort);
  return {
    signal: controller.signal,
    reason: () => reason,
    onProgress: () => { idle = 0; },
    end: () => { clearInterval(timer); signal?.removeEventListener('abort', onAbort); },
  };
}

// `fetch` que sobe o arquivo do disco pelo envio nativo, ignorando o `body`. O fetch do Expo lê o
// arquivo inteiro para o JS e o reconverte por base64 ao enviar: um zip grande estoura o Hermes.
export function sendFromDisk(uri: string): typeof fetch {
  return async (input, init) => {
    const signal = init?.signal ?? undefined;
    const url = typeof input === 'string' ? input : input instanceof URL ? input.href : input.url;
    const watch = Platform.OS === 'ios' ? watchStall(signal) : null;
    try {
      // Carregado só no envio: a tela que importa este módulo não arrasta o módulo nativo junto.
      const { File } = await import('expo-file-system');
      const file = new File(uri);
      // No iOS, a sessão de segundo plano fecha o app quando o arquivo não existe.
      if (watch && !file.exists) throw new Error(m.native_attach_read_failed({ name: file.name }));
      const result = await file.upload(url, {
        httpMethod: 'POST',
        headers: init?.headers as Record<string, string>,
        // Em primeiro plano, sair do app no meio derruba o envio. Só o iOS lê esta opção.
        sessionType: 'background',
        signal: watch?.signal ?? signal,
        ...(watch ? { onProgress: watch.onProgress } : {}),
      });
      return new Response(result.body, { status: result.status, headers: result.headers });
    } catch (e) {
      // O envio nativo rejeita com AbortError genérico; o motivo do sinal diz que foi o prazo.
      if (watch ? watch.signal.aborted : signal?.aborted) throw (watch ? watch.reason() : signal?.reason) ?? e;
      if (e instanceof Error && INTERRUPTED.test(e.message)) throw new Error(m.attachment_upload_interrupted(), { cause: e });
      throw e;
    } finally {
      watch?.end();
    }
  };
}
