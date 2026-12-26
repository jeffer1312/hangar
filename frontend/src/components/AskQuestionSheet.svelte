<script lang="ts">
  import BottomSheet from './BottomSheet.svelte';
  import { desktop } from '../lib/desktop.svelte';
  import * as m from '../paraglide/messages';
  import AskQuestionStepper from './AskQuestionStepper.svelte';
  import type { AskQuestionPayload, AnswerItem } from '@hangar/core';

  // Container mobile: bottom-sheet embrulhando o stepper compartilhado. No desktop usa-se
  // AskQuestionCard (inline no chat) — ambos rodam o mesmo AskQuestionStepper.
  interface Props {
    open: boolean;
    payload: AskQuestionPayload | null;
    onSubmit: (answers: AnswerItem[], payload: AskQuestionPayload) => Promise<void>;
    onClose: () => void;
    /** Botão Cancelar do passo a passo; Esc e o fundo só escondem (`onClose`). */
    onCancel?: (payload: AskQuestionPayload) => void;
    onFallback: () => void; // abre o espelho TUI se algo falhar (reservado)
    /** Repassado ao stepper: ver a prop lá. */
    sessionName?: string;
  }
  let { open, payload, onSubmit, onClose, onCancel, sessionName }: Props = $props();
</script>

<BottomSheet {open} {onClose} ariaLabel={m.ask_perguntas()} centered={desktop.atual}>
  <AskQuestionStepper {open} {payload} {onSubmit} onClose={onCancel ?? onClose} {sessionName} />
</BottomSheet>
