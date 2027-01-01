import { describe, expect, it } from 'vitest';
import fixtures from './assistantLook.fixtures.json';
import {
  assistantLookColors, defaultLookChange, moveLookPiece, parseAssistantLookView, shownLookPieces, toggleLookPiece,
  type AssistantLook, type AssistantLookPiece, type AssistantLookTone,
} from './assistantLook';

const piece = (id: string, on = true): AssistantLookPiece => ({ id, on, side: 'left' });
const ids = (pieces: readonly AssistantLookPiece[]) => pieces.map((p) => p.id);
const look: AssistantLook = { version: 1, character: 'owl', accent: '#2ec4b6', surface: 'dark', background: 'noite.webp', personality: 'calm',
  pieces: [{ ...piece('agenda', false), pinned: 1 }, piece('reply'), piece('needs_you', false), piece('to_open')] };

describe('cores da aparência', () => {
  it.each(fixtures.colors)('$accent no $tone dá as mesmas cores do Rust', ({ accent, tone, button_text, ...colors }) => {
    expect(assistantLookColors(accent, tone as AssistantLookTone)).toEqual({ ...colors, buttonText: button_text });
  });
});

describe('peças', () => {
  it('a movida troca de lugar só entre as que estão na tela', () => {
    const pieces = [piece('needs_you'), piece('agenda'), piece('to_open', false), piece('reply')];
    expect(ids(moveLookPiece(pieces, 'reply', 0))).toEqual(['reply', 'agenda', 'to_open', 'needs_you']);
  });

  it('passada da ponta, para na ponta; no mesmo lugar ou fora da tela, nada muda', () => {
    const pieces = [piece('needs_you'), piece('to_open'), piece('reply', false)];
    expect(ids(moveLookPiece(pieces, 'needs_you', 9))).toEqual(['to_open', 'needs_you', 'reply']);
    expect(moveLookPiece(pieces, 'needs_you', -1)).toBe(pieces);
    expect(moveLookPiece(pieces, 'reply', 0)).toBe(pieces);
  });

  it('desligar tira da tela e guarda o lugar', () => {
    const pieces = toggleLookPiece([piece('reply'), piece('to_open')], 'reply', false);
    expect(ids(shownLookPieces(pieces))).toEqual(['to_open']);
    expect(ids(pieces)).toEqual(['reply', 'to_open']);
  });

  it('o padrão religa as peças na ordem de fábrica e não mexe na que este app não desenha', () => {
    const change = defaultLookChange(look);
    expect(change).toMatchObject({ character: 'orb', accent: '#7c87e8', surface: 'auto', background: null });
    expect(ids(change.pieces!)).toEqual(['needs_you', 'to_open', 'reply', 'agenda']);
    expect(shownLookPieces(change.pieces!)).toHaveLength(3);
    expect(change.pieces![3]).toBe(look.pieces[0]);
  });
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
