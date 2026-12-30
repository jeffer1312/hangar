import { expect, it, vi } from 'vitest';

vi.mock('../ui/attachmentPicker', () => ({}));
vi.mock('../ui/AttachmentPreview', () => ({ AttachmentPreview: () => null }));
vi.mock('../chat/draftAttachments', () => ({}));

import { createAttachmentSlot, updateSlot } from '../features/attachments/composerAttachments';
import { restartHeld } from './restartHold';

it('anexo ainda não enviado segura o reinício até sair do campo', () => {
  const slot = createAttachmentSlot();
  updateSlot(slot, { copying: 1 });
  expect(restartHeld()).toBe(true);
  updateSlot(slot, { copying: 0, attachments: [{ uri: 'file:///foto.jpg', name: 'foto.jpg', mime: 'image/jpeg', kind: 'image' }] });
  expect(restartHeld()).toBe(true);
  updateSlot(slot, { attachments: [] });
  expect(restartHeld()).toBe(false);
});
