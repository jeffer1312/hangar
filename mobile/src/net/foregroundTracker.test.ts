import { describe, expect, it } from 'vitest';
import { createForegroundReturnTracker } from './foregroundTracker';

describe('createForegroundReturnTracker', () => {
  it('ignora inactive -> active sem passagem por background (Central de Controle, Face ID, alerta)', () => {
    const tracker = createForegroundReturnTracker('active');
    expect(tracker.isForeground()).toBe(true);
    expect(tracker.wasInBackground()).toBe(false);

    expect(tracker.onChange('inactive')).toEqual({
      foreground: true,
      returnedFromBackground: false,
      enteredBackground: false,
    });
    expect(tracker.isForeground()).toBe(true);

    expect(tracker.onChange('active')).toEqual({
      foreground: true,
      returnedFromBackground: false,
      enteredBackground: false,
    });
    expect(tracker.isForeground()).toBe(true);
  });

  it('detecta ida e volta reais no iOS (active -> inactive -> background -> inactive -> active)', () => {
    const tracker = createForegroundReturnTracker('active');

    expect(tracker.onChange('inactive')).toEqual({
      foreground: true,
      returnedFromBackground: false,
      enteredBackground: false,
    });
    expect(tracker.onChange('background')).toEqual({
      foreground: false,
      returnedFromBackground: false,
      enteredBackground: true,
    });
    expect(tracker.wasInBackground()).toBe(true);

    // No iOS, o retorno passa por `inactive` antes de `active`: não pode perder a marca de fundo.
    expect(tracker.onChange('inactive')).toEqual({
      foreground: false,
      returnedFromBackground: false,
      enteredBackground: false,
    });
    expect(tracker.wasInBackground()).toBe(true);

    expect(tracker.onChange('active')).toEqual({
      foreground: true,
      returnedFromBackground: true,
      enteredBackground: false,
    });
    expect(tracker.wasInBackground()).toBe(false);

    // Segundo `active` seguido não repete o retorno.
    expect(tracker.onChange('active')).toEqual({
      foreground: true,
      returnedFromBackground: false,
      enteredBackground: false,
    });
  });

  it('detecta ida e volta diretas no Android (active -> background -> active) sem duplicar entrada em fundo', () => {
    const tracker = createForegroundReturnTracker('active');

    expect(tracker.onChange('background')).toEqual({
      foreground: false,
      returnedFromBackground: false,
      enteredBackground: true,
    });
    expect(tracker.onChange('background')).toEqual({
      foreground: false,
      returnedFromBackground: false,
      enteredBackground: false,
    });
    expect(tracker.onChange('active')).toEqual({
      foreground: true,
      returnedFromBackground: true,
      enteredBackground: false,
    });
  });

  it('trata abertura inicial já em background como retorno quando chega em active', () => {
    const tracker = createForegroundReturnTracker('background');
    expect(tracker.isForeground()).toBe(false);
    expect(tracker.wasInBackground()).toBe(true);

    expect(tracker.onChange('active')).toEqual({
      foreground: true,
      returnedFromBackground: true,
      enteredBackground: false,
    });
  });
});
