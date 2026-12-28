import * as SecureStore from 'expo-secure-store';
import { sha256 } from '@noble/hashes/sha2.js';
import { secureRandom } from '../../net/secureRandom';
import { toBase64 } from '../../ui/base64';

export const GOOGLE_REDIRECT = 'hangar://connect-login';
// No cofre: o sistema costuma fechar o app enquanto o navegador está na frente.
const KEY = 'cp_connect_google_v1';
// Depois disso o serviço já esqueceu o pedido.
const TTL_MS = 10 * 60_000;

function randomHex(): string | null {
  if (!globalThis.crypto?.getRandomValues) return secureRandom();
  return Array.from(globalThis.crypto.getRandomValues(new Uint8Array(32)), (b) => b.toString(16).padStart(2, '0')).join('');
}

/** Segredo do pedido e o resumo dele, que é o que o serviço recebe; `null` sem gerador seguro. */
export function newGooglePair(): { verifier: string; challenge: string } | null {
  const verifier = randomHex();
  if (!verifier) return null;
  const challenge = toBase64(sha256(Uint8Array.from(verifier, (char) => char.charCodeAt(0)))).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
  return { verifier, challenge };
}

export const savePendingGoogle = (verifier: string) => SecureStore.setItemAsync(KEY, JSON.stringify({ verifier, at: Date.now() }));

/** O segredo do pedido aberto, uma vez só: sai do cofre antes de ser usado. Vencido ou estragado é como não haver pedido. */
export async function takePendingGoogle(): Promise<string | null> {
  const raw = await SecureStore.getItemAsync(KEY);
  if (raw === null) return null;
  await SecureStore.deleteItemAsync(KEY);
  try {
    const { verifier, at } = JSON.parse(raw) as { verifier?: unknown; at?: unknown };
    return typeof verifier === 'string' && typeof at === 'number' && Date.now() - at < TTL_MS ? verifier : null;
  } catch {
    return null;
  }
}
