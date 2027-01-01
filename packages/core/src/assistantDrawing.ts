// O personagem que a pessoa cria para o Assistente: a imagem que ela já tem e o desenho feito pela IA (`ASSISTANT_CHARACTER_API`).
import { apiFetchForServer, uploadTimeoutMs } from './api';
import type { AssistantLookView } from './assistantLook';
import { baseOf } from './rota';
import type { Server } from './servers';

/** O desenho da máquina, um por vez. `available`: há conta do Codex para desenhar. `description`: a do pedido, para desenhar de novo. */
export interface AssistantDrawing {
  state: 'idle' | 'drawing' | 'ready' | 'failed';
  id: string | null;
  source: 'photo' | 'description' | null;
  description: string | null;
  error: { code: string; msg: string } | null;
  available: boolean;
}
/** `send`: o `fetch` que lê a imagem do disco do aparelho. */
export interface AssistantImageUpload { type: string; size?: number; send: typeof fetch }

/** O teto do servidor, em caracteres. */
export const ASSISTANT_DRAWING_DESCRIPTION_MAX = 500;
/** Começar, usar e largar um desenho mexem em conta e arquivo: a demora não quer dizer que a máquina caiu. */
const START_MS = 30_000;

const look = '/api/assistant/look';
const drawing = `${look}/drawing`;
// Pelo `apiFetchForServer`, e não pelo `postUpload`: a tela decide pelo `code` da recusa.
const upload = <T>(server: Server, path: string, { type, size, send }: AssistantImageUpload) =>
  apiFetchForServer<T>(server, path, { method: 'POST', headers: { 'Content-Type': type } }, uploadTimeoutMs(size), false, send, 'network');
const post = <T>(server: Server, path: string, body: unknown, probe = false) =>
  apiFetchForServer<T>(server, path, { method: 'POST', body: JSON.stringify(body) }, START_MS, probe, undefined, 'network');

/** Guarda a imagem entre os personagens da pessoa, sem a pôr em uso. */
export const addAssistantCharacter = (server: Server, image: AssistantImageUpload) => upload<{ file: string }>(server, `${look}/characters`, image);

export const getAssistantDrawing = (server: Server) => apiFetchForServer<AssistantDrawing>(server, drawing);
/** Com outro em andamento, 409 `look_drawing_busy`; sem conta do Codex, 409 `look_drawing_no_codex`. O pronto que não foi usado se perde. */
export const drawAssistantPhoto = (server: Server, photo: AssistantImageUpload) => upload<AssistantDrawing>(server, drawing, photo);
export const drawAssistantDescription = (server: Server, description: string) => post<AssistantDrawing>(server, drawing, { description });
/** Cancela ou descarta o desenho `id`. Se o da máquina já é outro, nada muda e volta o estado dele. */
export const dropAssistantDrawing = (server: Server, id: string) =>
  apiFetchForServer<AssistantDrawing>(server, `${drawing}?id=${encodeURIComponent(id)}`, { method: 'DELETE' }, START_MS, false, undefined, 'network');
/** Põe o desenho pronto em uso. Com outro `rev` na aparência, 409 `look_changed`, e ele continua pronto. Repetir o mesmo pedido não o usa duas
 * vezes. `again`: a repetição do que ficou sem resposta, que sai mesmo com a máquina em espera pela falha de rede. */
export const applyAssistantDrawing = (server: Server, id: string, rev: string, again = false) =>
  post<AssistantLookView>(server, `${drawing}/use`, { id, rev }, again);
/** O token vai no cabeçalho (`fileAuthHeader`), nunca na URL. */
export const assistantDrawingUrl = (server: Server, id: string): string => `${baseOf(server)}${drawing}/image?id=${encodeURIComponent(id)}`;
