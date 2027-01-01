// A aparência da tela do Assistente, guardada na máquina em que ele roda (`/api/assistant/look`): o personagem, a cor e as
// peças. Contrato de `crates/hangar-assistant-look/src/model.rs`; as cores são a conta do `color.rs`, com os mesmos exemplos.
import { apiFetchForServer } from './api';
import { ASSISTANT_AGENDA_API } from './assistant';
import { hexParaRgb } from './corTema';
import { baseOf } from './rota';
import type { Server } from './servers';

export type AssistantLookTone = 'dark' | 'light';
/** `auto` segue o claro ou escuro do app. */
export type AssistantLookSurface = 'auto' | AssistantLookTone;
/** As peças que este app desenha, na ordem de fábrica. A que ele não conhece fica no arquivo e não aparece. */
export const ASSISTANT_LOOK_PIECES = ['needs_you', 'to_open', 'reply', 'agenda'] as const;
export type AssistantLookPieceId = typeof ASSISTANT_LOOK_PIECES[number];
/** `side` só vale no computador. Os campos de um servidor mais novo voltam como vieram. */
export interface AssistantLookPiece { id: string; on: boolean; side: 'left' | 'right'; [extra: string]: unknown }
export interface AssistantLook {
  version: number;
  /** O id de um pronto ou `own:<arquivo>`. */
  character: string;
  accent: string;
  surface: AssistantLookSurface;
  /** O nome em `images/`. */
  background: string | null;
  personality: string;
  pieces: AssistantLookPiece[];
  [extra: string]: unknown;
}
/** `error`: o arquivo está quebrado, e `look` é a última aparência que funcionou. `own_characters`: as imagens que a pessoa criou como personagem,
 * da mais antiga à mais nova; a máquina anterior à `ASSISTANT_CHARACTER_API` não manda. */
export interface AssistantLookView {
  look: AssistantLook; rev: string; error: { line: number; message: string } | null;
  characters: string[]; images: string[]; own_characters?: string[]; undo: string | null;
}
/** O campo ausente fica como está; `pieces` vai inteira, na ordem nova. */
export type AssistantLookChange = Partial<Pick<AssistantLook, 'character' | 'accent' | 'surface' | 'background' | 'personality' | 'pieces'>>;
/** O texto do `personality.md`, que vale com a personalidade `own`. `rev` é só dele. */
export interface AssistantPersonalityText { text: string; rev: string }

/** As cores prontas da folha Aparência. */
export const ASSISTANT_LOOK_ACCENTS = ['#7c87e8', '#ff7a59', '#2ec4b6', '#f0b429', '#e86aa6'] as const;
/** As personalidades da folha Aparência, com a de fábrica na frente. */
export const ASSISTANT_PERSONALITIES = ['direct', 'cheerful', 'calm', 'own'] as const;
/** O teto do servidor (`PERSONALITY_MAX`), em caracteres. */
export const ASSISTANT_PERSONALITY_MAX = 2000;
/** Conta como o servidor: emoji é um caractere, e não dois. */
export const personalityLength = (text: string) => [...text].length;

const root = '/api/assistant/look';
const post = (method: string, body: unknown): RequestInit => ({ method, body: JSON.stringify(body) });
/** `ASSISTANT_LOOK_API`. */
export const getAssistantLook = (server: Server) => apiFetchForServer<AssistantLookView>(server, root);
/** `rev` é o da aparência lida; com outro no arquivo, 409 `look_changed`. */
export const patchAssistantLook = (server: Server, rev: string, change: AssistantLookChange) =>
  apiFetchForServer<AssistantLookView>(server, root, post('PATCH', { rev, ...change }));
/** Troca o arquivo quebrado pelo último que funcionou. */
export const restoreAssistantLook = (server: Server, rev: string) =>
  apiFetchForServer<AssistantLookView>(server, `${root}/restore`, post('POST', { rev }));
/** Volta a mudança `id` (o `undo` da aparência), que precisa ser a última: depois de outra, 409 `look_changed`. */
export const undoAssistantLook = (server: Server, id: string) =>
  apiFetchForServer<AssistantLookView>(server, `${root}/undo`, post('POST', { id }));

/** Apaga uma imagem da pessoa. Em uso como personagem, a aparência volta ao orbe. */
export const deleteAssistantImage = (server: Server, file: string) =>
  apiFetchForServer<AssistantLookView>(server, `${root}/images/${encodeURIComponent(file)}`, { method: 'DELETE' });

export const getAssistantPersonality = (server: Server) => apiFetchForServer<AssistantPersonalityText>(server, `${root}/personality`);
/** Com outro `rev` no arquivo, 409 `look_changed`. */
export const putAssistantPersonality = (server: Server, rev: string, text: string) =>
  apiFetchForServer<AssistantPersonalityText>(server, `${root}/personality`, post('PUT', { rev, text }));

const imageUrl = (server: Server, file: string) => `${baseOf(server)}${root}/images/${encodeURIComponent(file)}`;
/** O desenho de um personagem pronto ou `own:<arquivo>`, uma imagem da pessoa. O token vai no cabeçalho (`fileAuthHeader`), nunca na URL. */
export const assistantCharacterUrl = (server: Server, character: string): string => (character.startsWith('own:') ? imageUrl(server, character.slice(4))
  : `${baseOf(server)}${root}/characters/${encodeURIComponent(character)}`);

/** A aparência guardada no aparelho; `null` quando ela não se lê. */
export function parseAssistantLookView(raw: unknown): AssistantLookView | null {
  const view = raw as Partial<AssistantLookView> | null;
  const look = view?.look as Partial<AssistantLook> | undefined;
  if (!view || !look || typeof view.rev !== 'string' || typeof look.character !== 'string' || !hexParaRgb(String(look.accent)) || !Array.isArray(look.pieces)) return null;
  if (!look.pieces.every((p) => typeof p?.id === 'string' && typeof p.on === 'boolean')) return null;
  return { ...view, look, error: view.error ?? null, characters: view.characters ?? [], images: view.images ?? [], undo: view.undo ?? null } as AssistantLookView;
}

/** `api`: a versão da máquina do Assistente. A anterior à Agenda a traz na lista, mas não tem de onde a encher. */
const isKnown = (api: number) => (piece: AssistantLookPiece): piece is AssistantLookPiece & { id: AssistantLookPieceId } =>
  (ASSISTANT_LOOK_PIECES as readonly string[]).includes(piece.id) && (piece.id !== 'agenda' || api >= ASSISTANT_AGENDA_API);
/** As peças que este app sabe desenhar com essa máquina, ligadas ou não, na ordem da pessoa. */
export const knownLookPieces = (pieces: readonly AssistantLookPiece[], api: number) => pieces.filter(isKnown(api));
/** As que estão na tela. */
export const shownLookPieces = (pieces: readonly AssistantLookPiece[], api: number) => knownLookPieces(pieces, api).filter((p) => p.on);

/** Leva a peça ao lugar `to` entre as que estão na tela; as desligadas e as desconhecidas ficam onde estavam. */
export function moveLookPiece(pieces: AssistantLookPiece[], id: string, to: number, api: number): AssistantLookPiece[] {
  const known = isKnown(api);
  const shown = shownLookPieces(pieces, api);
  const from = shown.findIndex((p) => p.id === id);
  const at = Math.max(0, Math.min(to, shown.length - 1));
  if (from < 0 || from === at) return pieces;
  const order = [...shown];
  order.splice(at, 0, ...order.splice(from, 1));
  let next = 0;
  return pieces.map((p) => (known(p) && p.on ? order[next++] : p));
}
export const toggleLookPiece = (pieces: readonly AssistantLookPiece[], id: string, on: boolean) => pieces.map((p) => (p.id === id ? { ...p, on } : p));

/** "Voltar ao padrão": o que a folha Aparência muda, como vem de fábrica. As peças que este app não desenha ficam como estão. */
export function defaultLookChange(look: AssistantLook, api: number): AssistantLookChange {
  const known = isKnown(api);
  const factory = ASSISTANT_LOOK_PIECES.flatMap((id) => look.pieces.filter((p) => p.id === id && known(p)))
    .map((p): AssistantLookPiece => ({ ...p, on: true, side: p.id === 'needs_you' || p.id === 'agenda' ? 'left' : 'right' }));
  return { character: 'orb', accent: ASSISTANT_LOOK_ACCENTS[0], surface: 'auto', background: null, personality: ASSISTANT_PERSONALITIES[0],
    pieces: [...factory, ...look.pieces.filter((p) => !known(p))] };
}

/** Cores opacas `#rrggbb`: `text`, `muted` e `warning` sobre `background`, e `buttonText` sobre `button`, ficam em 4,5:1 ou mais com qualquer destaque. */
export interface AssistantLookColors { background: string; border: string; text: string; muted: string; button: string; buttonText: string; warning: string }

const WHITE = 0xffffff;
const BLACK = 0x000000;
/** `share`% de `a` sobre `b`, em inteiros como no Rust. */
function mix(a: number, share: number, b: number): number {
  const channel = (shift: number) => Math.floor((((a >> shift) & 0xff) * share + ((b >> shift) & 0xff) * (100 - share) + 50) / 100) << shift;
  return channel(16) | channel(8) | channel(0);
}
function luminance(rgb: number): number {
  const linear = (shift: number) => {
    const value = ((rgb >> shift) & 0xff) / 255;
    return value <= 0.04045 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * linear(16) + 0.7152 * linear(8) + 0.0722 * linear(0);
}
function contrast(a: number, b: number): number {
  const [x, y] = [luminance(a), luminance(b)];
  return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05);
}
/** O primeiro passo de `color` para `goal`, de 5 em 5%, que serve. */
function toward(color: number, goal: number, fits: (color: number) => boolean): number {
  for (let share = 0; share <= 100; share += 5) {
    const step = mix(goal, share, color);
    if (fits(step)) return step;
  }
  return goal;
}
const hex = (rgb: number) => `#${rgb.toString(16).padStart(6, '0')}`;

/** As cores das peças, pelo destaque. `tone`: o claro ou escuro já resolvido. */
export function assistantLookColors(accentHex: string, tone: AssistantLookTone): AssistantLookColors {
  const accent = parseInt(accentHex.slice(1), 16);
  const dark = tone === 'dark';
  const base = dark ? 0x0f1117 : 0xffffff;
  const text = dark ? 0xf4f5f9 : 0x15171d;
  const background = mix(accent, dark ? 8 : 6, base);
  let button = toward(accent, dark ? WHITE : BLACK, (color) => contrast(color, background) >= 1.5);
  // Destaque médio: escurece um pouco para o texto branco se ler, em vez de trocar por preto.
  if (contrast(WHITE, button) >= 3) button = toward(button, BLACK, (color) => contrast(WHITE, color) >= 4.5);
  return {
    background: hex(background), border: hex(mix(text, 12, mix(accent, 30, base))), text: hex(text), muted: hex(mix(text, 62, background)),
    button: hex(button), buttonText: hex(contrast(WHITE, button) >= 4.5 ? WHITE : BLACK),
    warning: hex(toward(dark ? 0xff9f0a : 0xb25e00, dark ? WHITE : BLACK, (color) => contrast(color, background) >= 4.5)),
  };
}
/** O destaque como texto sobre a peça (link, ação sem fundo), também em 4,5:1 ou mais. */
export function assistantLookLink(accentHex: string, tone: AssistantLookTone): string {
  const background = parseInt(assistantLookColors(accentHex, tone).background.slice(1), 16);
  return hex(toward(parseInt(accentHex.slice(1), 16), tone === 'dark' ? WHITE : BLACK, (color) => contrast(color, background) >= 4.5));
}
