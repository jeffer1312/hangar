// @vitest-environment happy-dom
import React, { act } from 'react';
import { afterEach, expect, it } from 'vitest';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

import { HelpChat } from './HelpScreen';
import { HELP_ANSWERS } from './helpAnswers';
import { mountElement, unmountAll } from '../../tests/dom';

afterEach(unmountAll);

it('tocar a pergunta mostra a resposta e a tira das sugestões', async () => {
  const el = await mountElement(<HelpChat />);
  const suggestions = () => [...el.querySelectorAll('button')].map((button) => button.getAttribute('aria-label'));
  expect(suggestions()).toEqual(HELP_ANSWERS.map((item) => item.question()));
  const [, picked] = HELP_ANSWERS;
  expect(el.textContent).not.toContain(picked.answer());

  await act(async () => el.querySelector<HTMLButtonElement>(`button[aria-label="${picked.question()}"]`)!.click());

  expect(el.textContent).toContain(picked.answer());
  expect(suggestions()).toEqual(HELP_ANSWERS.filter((item) => item !== picked).map((item) => item.question()));
});

it('sem campo de texto: só perguntas prontas', async () => {
  const el = await mountElement(<HelpChat />);
  expect(el.querySelector('input, textarea')).toBeNull();
});
