// @vitest-environment happy-dom
import { describe, it, expect, vi } from 'vitest';
import { mount, unmount, tick } from 'svelte';
import OptionButtons from './OptionButtons.svelte';
import AskQuestionStepper from './AskQuestionStepper.svelte';
import UserBubble from './UserBubble.svelte';

const url = 'http://127.0.0.1:51942/a_(b)?x=1&y=2#parte';

describe('HTTP(S) nas superfícies de texto', () => {
  it('rótulo de uma letra não cria uma opção marcada', async () => {
    const target = document.createElement('div');
    const comp = mount(OptionButtons, { target, props: {
      question: 'q', options: [`[A](${url})`], onSelect: vi.fn(), onSubmit: vi.fn(), onCancel: vi.fn(),
    } });
    try {
      await tick();
      expect(target.querySelector('.opt-text a')?.textContent).toBe('A');
      expect(target.querySelector('[aria-pressed]')).toBeNull();
    } finally { await unmount(comp); }
  });

  it('mensagem conserva a escrita literal de um link e abre apenas seu destino', async () => {
    const target = document.createElement('div');
    const text = `[https://example.test/origem](${url})`;
    const comp = mount(UserBubble, { target, props: { text } });
    try {
      await tick();
      expect(target.querySelector('.bubble-text')?.textContent).toBe(text);
      expect([...target.querySelectorAll('a')].map(a => a.getAttribute('href'))).toEqual([url]);
    } finally { await unmount(comp); }
  });
  it('link da opção abre sem marcar nem enviar a resposta', async () => {
    const target = document.createElement('div');
    const onSelect = vi.fn(); const onSubmit = vi.fn();
    const comp = mount(OptionButtons, { target, props: {
      question: `[guia](${url})`, options: [`[ ] Abrir ${url}.`], onSelect, onSubmit, onCancel: vi.fn(),
    } });
    try {
      await tick();
      expect(target.querySelector('.question a')?.getAttribute('href')).toBe(url);
      const link = target.querySelector<HTMLAnchorElement>('.opt-text a');
      expect(link?.getAttribute('href')).toBe(url);
      link!.addEventListener('click', e => e.preventDefault());
      link!.click();
      expect(onSelect).not.toHaveBeenCalled();
      expect(onSubmit).not.toHaveBeenCalled();
    } finally { await unmount(comp); }
  });

  it('enunciado, rótulo, descrição e prévia mantêm destinos sem avançar a pergunta', async () => {
    const target = document.createElement('div');
    const comp = mount(AskQuestionStepper, { target, props: {
      open: true, payload: { questions: [{ header: 'exemplo', question: `(${url}).`, multiSelect: false,
        options: [{ label: `[guia](${url})`, description: url, preview: url }] }] },
      onSubmit: vi.fn(), onClose: vi.fn(),
    } });
    try {
      await tick();
      for (const selector of ['.question-text', '.opt-label', '.opt-desc', '.opt-preview']) {
        const link = target.querySelector<HTMLAnchorElement>(`${selector} a`);
        expect(link?.getAttribute('href')).toBe(url);
        link!.addEventListener('click', e => e.preventDefault());
        link!.click();
        await tick();
        expect(target.querySelector('.question-text')).not.toBeNull();
      }
    } finally { await unmount(comp); }
  });

  it('mensagem digitada preserva texto e permite copiar a pontuação externa', async () => {
    const target = document.createElement('div');
    const text = `*literal* (${url}).`;
    const comp = mount(UserBubble, { target, props: { text } });
    try {
      await tick();
      expect(target.querySelector('.bubble-text')?.textContent).toBe(text);
      expect(target.querySelector('a')?.getAttribute('href')).toBe(url);
    } finally { await unmount(comp); }
  });
});
