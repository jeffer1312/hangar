<script lang="ts">
  import { linkedText } from './OptionButtons.svelte';
  import { untrack } from 'svelte';
  import * as m from '../paraglide/messages';
  import { questionImages, type AnswerItem, type AskQuestionPayload } from '@hangar/core';
  import FileAttachment from './FileAttachment.svelte';

  // Estado interno de cada pergunta: opção(ões), texto digitado ou "conversar"
  type PickState =
    | { kind: 'option'; indices: number[] }
    | { kind: 'text'; value: string }
    | { kind: 'chat' };

  // Passo-a-passo container-agnóstico: contém TODA a lógica de escolha (opções/multi/texto/conversar/
  // revisão). Sem shell próprio — quem monta (bottom-sheet no mobile, card inline no desktop) só embrulha.
  interface Props {
    open: boolean;
    payload: AskQuestionPayload | null;
    onSubmit: (answers: AnswerItem[], payload: AskQuestionPayload) => Promise<void>;
    onClose: (payload: AskQuestionPayload) => void;
    /** "Digitar resposta" e "Conversar sobre isso". Falso quando a pergunta não vem da ferramenta
     *  AskUserQuestion e sim de um seletor de TUI, onde só as opções existem: as duas saídas
     *  mandariam texto por um caminho que aquela sessão não tem, e falhariam calado. */
    escapes?: boolean;
    /** Sessão da pergunta, no chat dela: com ela, as imagens citadas na pergunta aparecem em miniatura. */
    sessionName?: string;
  }
  let { open, payload, onSubmit, onClose, escapes = true, sessionName }: Props = $props();

  let step = $state(0);
  let picks = $state<PickState[]>([]);
  let textOpen = $state(false);
  let textValue = $state('');
  let sending = $state(false);
  let error = $state('');

  const questions = $derived(payload?.questions ?? []);
  const requestKey = $derived(JSON.stringify([payload?.interaction_id, payload?.request_id, questions]));

  // Reseta tudo ao abrir; lê payload dentro de untrack p/ não reativar no mid-flow
  $effect(() => {
    if (!open) return;
    // Uma nova solicitação pode chegar sem desmontar o formulário anterior.
    void requestKey;
    untrack(() => {
      step = 0;
      picks = (payload?.questions ?? []).map(() => ({ kind: 'option' as const, indices: [] }));
      textOpen = false;
      textValue = '';
      sending = false;
      error = '';
    });
  });

  // Avança passo e limpa o campo de texto livre
  function advance() {
    step++;
    textOpen = false;
    textValue = '';
  }

  // Volta ao passo anterior (sem apagar a escolha já feita)
  function goBack() {
    step--;
    textOpen = false;
    textValue = '';
  }

  // Toca numa opção: single-select avança direto; multi-select só alterna a marcação
  function toggleOption(i: number) {
    const cur = picks[step];
    if (!cur || cur.kind !== 'option') return;
    const q = questions[step];
    if (!q) return;
    if (!q.multiSelect) {
      picks = picks.map((p, idx) => (idx === step ? { kind: 'option', indices: [i] } : p));
      advance();
    } else {
      const has = cur.indices.includes(i);
      const next = has ? cur.indices.filter((x) => x !== i) : [...cur.indices, i];
      picks = picks.map((p, idx) => (idx === step ? { kind: 'option', indices: next } : p));
    }
  }

  // Confirma o texto digitado e avança
  function confirmText() {
    const v = textValue.trim();
    if (!v) return;
    picks = picks.map((p, idx) => (idx === step ? { kind: 'text', value: v } : p));
    advance();
  }

  // Registra "conversar" e avança
  function setChat() {
    picks = picks.map((p, idx) => (idx === step ? { kind: 'chat' } : p));
    advance();
  }

  // Monta o payload exato que o backend espera em POST /answer
  function buildAnswers(): AnswerItem[] {
    return questions.map((q, qi) => {
      const p = picks[qi];
      const identity = q.id !== undefined ? { question_id: q.id } : {};
      if (p.kind === 'text')
        return { ...identity, kind: 'text', value: p.value, type_index: q.options.length, labels: [p.value] };
      if (p.kind === 'chat')
        return { ...identity, kind: 'chat', chat_index: q.options.length + 1 };
      return { ...identity, kind: 'option', indices: p.indices, multi: q.multiSelect, labels: p.indices.map((i) => q.options[i].label) };
    });
  }

  async function submit(answers: AnswerItem[], displayed: AskQuestionPayload, key: string) {
    if (requestKey === key) { sending = true; error = ''; }
    try {
      await onSubmit(answers, displayed);
    } catch (e) {
      if (requestKey === key) error = e instanceof Error ? e.message : m.askq_erro_envio();
    } finally {
      if (requestKey === key) sending = false;
    }
  }

  // Texto legível da resposta escolhida numa pergunta (para a tela de revisão)
  function pickLabel(qi: number): string {
    const p = picks[qi];
    if (!p) return '—';
    if (p.kind === 'text') return questions[qi]?.isSecret ? '••••••' : p.value;
    if (p.kind === 'chat') return m.askq_conversar();
    const q = questions[qi];
    if (!q) return '—';
    return p.indices.map((i) => q.options[i]?.label ?? '').filter(Boolean).join(', ') || '—';
  }

  // Índices selecionados no passo atual (para realçar botões de multi-select)
  const currentPick = $derived(picks[step] as PickState | undefined);
  const selectedIndices = $derived(currentPick?.kind === 'option' ? currentPick.indices : []);
</script>

{#each [{ key: requestKey, payload: payload ? { ...payload } : null }] as snapshot (snapshot.key)}
{@const displayedKey = snapshot.key}
{@const displayed = snapshot.payload}
{#if step < questions.length}
  {@const q = questions[step]}

  <div class="step-nav">
    {#if step > 0}
      <button class="back-link" onclick={goBack}>{'‹ '}{m.comum_voltar()}</button>
    {:else}
      <span></span>
    {/if}
    <span class="step-counter">{step + 1} / {questions.length}</span>
  </div>

  <h2 class="sheet-title">{@render linkedText(q.header)}</h2>
  <p class="question-text">{@render linkedText(q.question)}</p>
  {#if sessionName}
    {@const images = questionImages(q)}
    {#if images.length}<div class="question-images"><FileAttachment {sessionName} refs={images} /></div>{/if}
  {/if}

  <div class="options-list">
    {#each q.options as opt, i}
      <button
        class="option-btn"
        class:selected={selectedIndices.includes(i)}
        onclick={() => toggleOption(i)}
      >
        <span class="choice-mark" class:multiple={q.multiSelect} class:selected={selectedIndices.includes(i)} aria-hidden="true">
          {q.multiSelect && selectedIndices.includes(i) ? '✓' : ''}
        </span>
        <span class="opt-content">
          <span class="opt-label">{@render linkedText(opt.label)}</span>
          {#if opt.description}
            <span class="opt-desc">{@render linkedText(opt.description)}</span>
          {/if}
          {#if opt.preview}
            <!-- span com white-space:pre (nao <pre>: button so aceita phrasing content). Box
                 monospace rolavel — codigo/mockup nunca estoura a largura da opcao. -->
            <span class="opt-preview">{@render linkedText(opt.preview)}</span>
          {/if}
        </span>
      </button>
    {/each}
  </div>

  {#if q.multiSelect && !textOpen}
    <button class="primary-btn" onclick={advance} disabled={selectedIndices.length === 0}>
      {m.askq_proximo()}
    </button>
  {/if}

  <!-- `textOpen` PRIMEIRO: a caixa de texto é o estado aberto pelo "Digitar resposta", não o
       contrário de mostrar as saídas. Escrito como `{#if !textOpen && escapes}{:else}`, desligar
       as saídas caía no else e desenhava o campo de texto — exatamente o que a pergunta só-de-
       escolha não deve ter. -->
  {#if textOpen || (payload?.provider === 'codex' && q.options.length === 0)}
    <div class="text-escape">
      <!-- svelte-ignore a11y_autofocus -->
      <input
        type={q.isSecret ? 'password' : 'text'}
        class="field-input"
        bind:value={textValue}
        placeholder={m.askq_sua_resposta()}
        aria-label={q.question}
        autofocus
      />
      <div class="text-actions">
        <button class="primary-btn" onclick={confirmText} disabled={!textValue.trim()}>{m.comum_confirmar()}</button>
        <button class="ghost-btn" onclick={() => {
          if (q.options.length === 0) { if (displayed) onClose(displayed); }
          else { textOpen = false; textValue = ''; }
        }}>{m.comum_cancelar()}</button>
      </div>
    </div>
  {:else if escapes && (payload?.provider !== 'codex' || q.isOther)}
    <div class="escapes">
      <button class="ghost-btn" onclick={() => (textOpen = true)}>{m.askq_digitar_resposta()}</button>
      {#if payload?.provider !== 'codex'}
        <button class="ghost-btn" onclick={setChat}>{m.askq_conversar_sobre()}</button>
      {/if}
    </div>
  {/if}

{:else if questions.length > 0 && displayed}
  <!-- Revisão das respostas antes de enviar -->
  <!-- Escolha única avança sozinha ao tocar: sem esta volta, um toque errado na ÚLTIMA pergunta
       (ou na única) só tinha saída pelo cancelar, que descarta tudo. -->
  <div class="step-nav">
    <button class="back-link" onclick={goBack} disabled={sending}>{'‹ '}{m.comum_voltar()}</button>
    <span class="step-counter">{questions.length} / {questions.length}</span>
  </div>

  <h2 class="sheet-title">{m.askq_revisar()}</h2>

  <div class="review-list">
    {#each questions as q, qi}
      <div class="review-item">
        <span class="review-q">{@render linkedText(q.header)}</span>
        <span class="review-a">{@render linkedText(pickLabel(qi))}</span>
      </div>
    {/each}
  </div>

  {#if error}
    <p class="error-msg" role="alert">{error}</p>
  {/if}

  <!-- As respostas saem no clique: na troca A→B o render roda antes de o $effect zerar `picks`, e montar
       aqui as escolhas de A sobre as opções de B quebrava a tela. -->
  <button class="primary-btn" onclick={() => submit(buildAnswers(), displayed, displayedKey)} disabled={sending}>
    {sending ? m.askq_enviando() : m.lista_enviar()}
  </button>
  <button class="ghost-btn" onclick={() => onClose(displayed)}>{m.comum_cancelar()}</button>
{/if}
{/each}

<style>
  .step-nav {
    display: flex;
    justify-content: space-between;
    align-items: center;
    margin-bottom: var(--space-3);
  }

  .back-link {
    color: var(--accent);
    font-size: var(--text-sm);
    font-weight: 500;
    padding: var(--space-1) 0;
    min-height: 44px;
    display: flex;
    align-items: center;
  }

  .step-counter {
    font-size: var(--text-sm);
    color: var(--text-muted);
  }

  .sheet-title {
    display: inline-flex;
    width: fit-content;
    margin: 0 0 var(--space-2);
    padding: 3px 8px;
    border-radius: var(--radius-full);
    background: var(--accent-dim);
    color: var(--accent);
    font-size: var(--text-xs);
    font-weight: 650;
  }

  .question-text {
    font-size: var(--text-base);
    font-weight: 600;
    color: var(--text-primary);
    margin-bottom: var(--space-4);
    line-height: 1.5;
  }

  .question-images { margin: calc(-1 * var(--space-2)) 0 var(--space-4); }

  /* Lista de opções */
  .options-list {
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
    margin-bottom: var(--space-4);
  }

  .option-btn {
    display: flex;
    align-items: flex-start;
    gap: var(--space-3);
    width: 100%;
    min-height: 52px;
    padding: var(--space-3);
    background: var(--surface-card);
    border: 1px solid var(--border-default);
    border-radius: var(--radius-md);
    text-align: left;
    transition: border-color 160ms var(--ease-out), background 160ms var(--ease-out);
  }

  .option-btn.selected {
    border-color: var(--accent);
    background: var(--accent-dim);
  }

  .option-btn:active:not(:disabled) {
    background: var(--bg-hover);
  }

  .choice-mark {
    flex-shrink: 0;
    width: 18px;
    height: 18px;
    border: 1.5px solid var(--border-strong);
    border-radius: var(--radius-full);
    display: flex;
    align-items: center;
    justify-content: center;
    font-size: 11px;
    font-weight: 700;
    color: var(--accent);
    margin-top: 2px;
  }

  .choice-mark.selected:not(.multiple)::after {
    content: '';
    width: 8px;
    height: 8px;
    border-radius: var(--radius-full);
    background: var(--accent);
  }

  .choice-mark.multiple { width: 20px; height: 20px; border-radius: var(--radius-sm); margin-top: 1px; }
  .choice-mark.multiple.selected {
    border-color: var(--accent);
    background: var(--accent);
    color: var(--text-inverse);
  }

  .opt-content {
    display: flex;
    flex-direction: column;
    gap: 2px;
    flex: 1;
    min-width: 0;
  }

  .opt-label {
    font-size: var(--text-base);
    font-weight: 600;
    color: var(--text-primary);
  }

  .opt-desc {
    font-size: var(--text-sm);
    color: var(--text-secondary);
    line-height: 1.4;
  }

  /* Preview da opção (código/mockup do AskUserQuestion): box mono rolável dentro do botão.
     display:block + white-space:pre preservam as quebras; overflow próprio segura linha longa
     (a página nunca rola na horizontal — guarda do message-list). */
  .opt-preview {
    display: block;
    margin-top: var(--space-2);
    padding: var(--space-2) var(--space-3);
    background: var(--surface-raised);
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    line-height: 1.45;
    color: var(--text-secondary);
    white-space: pre;
    overflow-x: auto;
    max-height: 14em;
    overflow-y: auto;
    -webkit-overflow-scrolling: touch;
  }

  /* Escape hatches */
  .escapes {
    display: flex;
    flex-direction: column;
    gap: var(--space-1);
    margin-top: var(--space-2);
    border-top: 1px solid var(--border-subtle);
    padding-top: var(--space-3);
  }

  /* Input de texto livre */
  .text-escape {
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
    margin-top: var(--space-3);
    border-top: 1px solid var(--border-subtle);
    padding-top: var(--space-3);
  }

  .text-actions {
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
  }

  /* Campo de texto */
  .field-input {
    height: 44px;
    background: var(--surface-card);
    border: 1px solid var(--border-default);
    border-radius: var(--radius-md);
    color: var(--text-primary);
    font-family: var(--font-ui);
    font-size: 16px;
    padding: 0 var(--space-3);
    outline: none;
    transition: border-color 180ms var(--ease-out);
    width: 100%;
  }

  .field-input::placeholder {
    color: var(--text-muted);
  }

  .field-input:focus {
    border-color: var(--accent);
    box-shadow: 0 0 0 2px var(--accent-dim);
  }

  /* Revisão */
  .review-list {
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
    margin-bottom: var(--space-4);
  }

  .review-item {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: var(--space-3);
    background: var(--surface-card);
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
  }

  .review-q {
    font-size: var(--text-sm);
    color: var(--text-secondary);
    font-weight: 500;
  }

  .review-a {
    font-size: var(--text-base);
    color: var(--text-primary);
    font-weight: 600;
  }

  /* Botões (espelham CreateSessionSheet) */
  .primary-btn {
    width: 100%;
    height: 50px;
    background: var(--accent);
    border-radius: var(--radius-md);
    color: var(--text-inverse);
    font-size: var(--text-base);
    font-weight: 600;
    transition: background 180ms var(--ease-out);
  }

  .primary-btn:active:not(:disabled) {
    background: var(--accent-press);
  }

  .primary-btn:disabled {
    opacity: 0.5;
    cursor: default;
  }

  .ghost-btn {
    width: 100%;
    height: 44px;
    margin-top: var(--space-2);
    color: var(--text-secondary);
    font-size: var(--text-sm);
    border-radius: var(--radius-md);
  }

  .ghost-btn:active {
    background: var(--bg-hover);
  }

  .error-msg {
    font-size: var(--text-sm);
    color: var(--error);
    margin-bottom: var(--space-3);
  }

  @container (min-width: 500px) {
    .escapes, .text-actions { flex-direction: row; }
    .escapes .ghost-btn, .text-actions .primary-btn, .text-actions .ghost-btn { width: auto; flex: 1; margin-top: 0; }
  }
</style>
