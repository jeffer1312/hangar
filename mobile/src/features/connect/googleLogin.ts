import * as SecureStore from 'expo-secure-store';
import { sha256 } from '@noble/hashes/sha2.js';
import { newSecret } from '@hangar/core';
import { toBase64 } from '../../ui/base64';

export const GOOGLE_REDIRECT = 'hangar://connect-login';
// No cofre: o sistema costuma fechar o app enquanto o navegador está na frente.
const KEY = 'cp_connect_google_v1';
// Depois disso o serviço já esqueceu o pedido.
const TTL_MS = 10 * 60_000;

/** Segredo do pedido e o resumo dele, que é o que o serviço recebe. Falha sem gerador seguro. */
export function newGooglePair(): { verifier: string; challenge: string } {
  const verifier = newSecret();
  const challenge = toBase64(sha256(Uint8Array.from(verifier, (char) => char.charCodeAt(0)))).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
  return { verifier, challenge };
}

/** iPhone: abre o Google por cima do app e devolve o endereço de retorno; `null` quando a pessoa fecha. */
export async function openGoogleSession(url: string): Promise<string | null> {
  const { openAuthSessionAsync } = await import('expo-web-browser');
  const result = await openAuthSessionAsync(url, GOOGLE_REDIRECT);
  return result.type === 'success' ? result.url : null;
}

/** Pedido aberto no navegador. `link`: o nome da conta que vai ganhar o Google; sem ele, é a entrada. */
export type PendingGoogle = { verifier: string; link?: string };

export const savePendingGoogle = ({ verifier, link }: PendingGoogle) =>
  SecureStore.setItemAsync(KEY, JSON.stringify({ verifier, link, at: Date.now() }));

let taking: Promise<unknown> = Promise.resolve();
/** O pedido aberto, uma vez só: sai do cofre antes de ser usado. Vencido ou estragado é como não haver pedido.
 *  Um de cada vez, senão dois retornos juntos leriam o mesmo antes de ele sair. */
export function takePendingGoogle(): Promise<PendingGoogle | null> {
  const mine = taking.then(take, take);
  taking = mine;
  return mine;
}

async function take(): Promise<PendingGoogle | null> {
  const raw = await SecureStore.getItemAsync(KEY);
  if (raw === null) return null;
  await SecureStore.deleteItemAsync(KEY);
  try {
    const { verifier, link, at } = JSON.parse(raw) as { verifier?: unknown; link?: unknown; at?: unknown };
    if (typeof verifier !== 'string' || typeof at !== 'number' || Date.now() - at >= TTL_MS) return null;
    return typeof link === 'string' ? { verifier, link } : { verifier };
  } catch {
    return null;
  }
}
