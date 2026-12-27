import { act, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';

export const roots = new Set<Root>();
export function newRoot() {
  const container = document.createElement('div');
  const root = createRoot(container);
  roots.add(root);
  return { container, root };
}
export async function mountElement(element: ReactNode) {
  const { container, root } = newRoot();
  await act(async () => root.render(element));
  return container;
}
export async function unmountAll() {
  for (const root of roots) await act(async () => root.unmount());
  roots.clear();
}

// O React só vê a mudança pelo setter nativo do campo, não pela atribuição direta.
export function setFieldValue(field: HTMLInputElement | HTMLTextAreaElement, value: string) {
  const prototype = field.tagName === 'TEXTAREA' ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype;
  Object.getOwnPropertyDescriptor(prototype, 'value')!.set!.call(field, value);
  field.dispatchEvent(new Event('input', { bubbles: true }));
}
