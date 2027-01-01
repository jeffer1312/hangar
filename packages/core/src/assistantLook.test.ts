import { describe, expect, it } from 'vitest';
import fixtures from './assistantLook.fixtures.json';
import { ASSISTANT_AGENDA_API } from './assistant';
import {
  assistantLookColors, assistantLookLink, defaultLookChange, knownLookPieces, moveLookPiece, parseAssistantLookView, personalityLength, shownLookPieces, toggleLookPiece,
  type AssistantLook, type AssistantLookPiece, type AssistantLookTone,
} from './assistantLook';

const OLD = ASSISTANT_AGENDA_API - 1;
const piece = (id: string, on = true): AssistantLookPiece => ({ id, on, side: 'left' });
const ids = (pieces: readonly AssistantLookPiece[]) => pieces.map((p) => p.id);
const look: AssistantLook = { version: 1, character: 'owl', accent: '#2ec4b6', surface: 'dark', background: 'noite.webp', personality: 'calm',
  pieces: [{ ...piece('agenda', false), pinned: 1 }, piece('reply'), piece('needs_you', false), piece('to_open')] };

describe('cores da aparência', () => {
  it.each(fixtures.colors)('$accent no $tone dá as mesmas cores do Rust', ({ accent, tone, button_text, ...colors }) => {
    expect(assistantLookColors(accent, tone as AssistantLookTone)).toEqual({ ...colors, buttonText: button_text });
  });

  const light = (color: string) => [1, 3, 5].map((at) => parseInt(color.slice(at, at + 2), 16) / 255)
    .map((v) => (v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4)).reduce((sum, v, i) => sum + v * [0.2126, 0.7152, 0.0722][i], 0);
  const contrast = (a: string, b: string) => (Math.max(light(a), light(b)) + 0.05) / (Math.min(light(a), light(b)) + 0.05);
  it.each(fixtures.colors)('o link em $accent no $tone se lê sobre a peça', ({ accent, tone, background }) => {
    expect(contrast(assistantLookLink(accent, tone as AssistantLookTone), background)).toBeGreaterThanOrEqual(4.5);
  });

  it('o destaque que já se lê fica como a pessoa escolheu', () => {
    expect(assistantLookLink('#f0b429', 'dark')).toBe('#f0b429');
    expect(assistantLookLink('#f0b429', 'light')).not.toBe('#f0b429');
  });
});

describe('peças', () => {
  it('a movida troca de lugar só entre as que estão na tela', () => {
    const pieces = [piece('needs_you'), piece('agenda'), piece('to_open', false), piece('reply')];
    expect(ids(moveLookPiece(pieces, 'reply', 0, OLD))).toEqual(['reply', 'agenda', 'to_open', 'needs_you']);
    expect(ids(moveLookPiece(pieces, 'reply', 0, ASSISTANT_AGENDA_API))).toEqual(['reply', 'needs_you', 'to_open', 'agenda']);
  });

  it('passada da ponta, para na ponta; no mesmo lugar ou fora da tela, nada muda', () => {
    const pieces = [piece('needs_you'), piece('to_open'), piece('reply', false)];
    expect(ids(moveLookPiece(pieces, 'needs_you', 9, OLD))).toEqual(['to_open', 'needs_you', 'reply']);
    expect(moveLookPiece(pieces, 'needs_you', -1, OLD)).toBe(pieces);
    expect(moveLookPiece(pieces, 'reply', 0, OLD)).toBe(pieces);
  });

  it('desligar tira da tela e guarda o lugar', () => {
    const pieces = toggleLookPiece([piece('reply'), piece('to_open')], 'reply', false);
    expect(ids(shownLookPieces(pieces, OLD))).toEqual(['to_open']);
    expect(ids(pieces)).toEqual(['reply', 'to_open']);
  });

  it('a Agenda só aparece com a máquina que a lê', () => {
    expect(ids(knownLookPieces(look.pieces, OLD))).toEqual(['reply', 'needs_you', 'to_open']);
    expect(ids(knownLookPieces(look.pieces, ASSISTANT_AGENDA_API))).toEqual(['agenda', 'reply', 'needs_you', 'to_open']);
  });

  it('o padrão religa a Agenda, à esquerda, com a máquina que a lê', () => {
    const change = defaultLookChange({ ...look, pieces: [{ ...piece('agenda', false), side: 'right' }, piece('reply')] }, ASSISTANT_AGENDA_API);
    expect(change.pieces).toEqual([{ id: 'reply', on: true, side: 'right' }, { id: 'agenda', on: true, side: 'left' }]);
  });

  it('o padrão religa as peças na ordem de fábrica e não mexe na que não aparece', () => {
    const change = defaultLookChange(look, OLD);
    expect(change).toMatchObject({ character: 'orb', accent: '#7c87e8', surface: 'auto', background: null, personality: 'direct' });
    expect(ids(change.pieces!)).toEqual(['needs_you', 'to_open', 'reply', 'agenda']);
    expect(shownLookPieces(change.pieces!, OLD)).toHaveLength(3);
    expect(change.pieces![3]).toBe(look.pieces[0]);
  });
});

it('o texto da personalidade conta caracteres como o servidor', () => {
  expect(personalityLength('olá 🎉')).toBe(5);
});

describe('aparência guardada no aparelho', () => {
  it('volta como foi gravada', () => {
    const view = { look, rev: 'r1', error: null, characters: ['orb'], images: [], undo: null };
    expect(parseAssistantLookView(JSON.parse(JSON.stringify(view)))).toEqual(view);
  });

  it.each([null, {}, { rev: 'r1', look: { ...look, accent: 'azul' } }, { rev: 'r1', look: { ...look, pieces: [{}] } }])('torta, vira nenhuma: %j', (raw) => {
    expect(parseAssistantLookView(raw)).toBeNull();
  });
});
