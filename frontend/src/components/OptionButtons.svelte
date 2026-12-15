<script module lang="ts">
  import { httpTextParts, questionParts } from '@hangar/core';
  export { linkedText };

  function openLink(event: MouseEvent) {
    event.stopPropagation();
    if (window.getSelection()?.isCollapsed === false) event.preventDefault();
  }
</script>

<script lang="ts">
  import * as m from '../paraglide/messages';
  import { kindOf, optionCheckbox, isPermission as isPermissionFn, planChoiceKey, type PlanChoiceKey } from '@hangar/core';
  interface Props {
    question: string;
    options: string[];
    interactionId?: string | null;
    onSelect: (index: number, interactionId: string | null | undefined, text?: string) => void | Promise<void>;
    onCancel: () => void;
    /** Envia as opções já marcadas (só múltipla escolha). Ausente = sem botão de enviar. */
    onSubmit?: (interactionId: string | null | undefined) => void;
    /** Diálogo de aprovação do plano: rótulos curtos e "o que mudar" abre um campo de texto. */
    planReview?: boolean;
  }
  let { question, options, interactionId, onSelect, onCancel, onSubmit, planReview = false }: Props = $props();

  const PLAN_LABEL: Record<PlanChoiceKey, () => string> = {
    approve: m.native_plan_review_approve,
    bypass: m.native_plan_review_bypass, auto_mode: m.native_plan_review_auto_mode,
    manual: m.native_plan_review_manual, auto: m.native_plan_review_auto,
    changes: m.native_plan_review_changes, keep: m.native_plan_review_keep,
  };
  function planKey(o: string): PlanChoiceKey | null { return planReview ? planChoiceKey(o) : null; }
  function label(o: string): string { const key = planKey(o); return key ? PLAN_LABEL[key]() : o; }
  // Campo do "o que mudar": o texto fica até o cartão sair, então um envio recusado não o perde.
  let feedbackOpen = $state(false);
  let feedback = $state('');
  // O envio em voo é de um cartão só: a pergunta seguinte não herda o campo travado da anterior.
  let inFlight = $state.raw<object | null>(null);
  const sending = $derived(inFlight !== null);
  async function sendFeedback(index: number, id: string | null | undefined, select: Props['onSelect']) {
    const text = feedback.trim();
    if (!text || inFlight) return;
    const mine = {};
    inFlight = mine;
    try { await select(index, id, text); } finally { if (inFlight === mine) inFlight = null; }
  }
  $effect.pre(() => {
    void interactionId;
    feedbackOpen = false;
    feedback = '';
    inFlight = null;
  });

  // MÚLTIPLA ESCOLHA: o TUI desenha a caixinha antes do rótulo ("[ ] Alfa", "[✔] Alfa"), e é só
  // por ela que dá pra saber — o pane não diz de outro jeito. Aqui marcar e enviar são ações
  // DIFERENTES: cada toque alterna uma opção e o picker continua aberto; quem envia é o botão.
  // Sem isso dava pra marcar e não dava pra enviar, e a única saída era Cancelar (relatado com
  // print, 28/08/2026).
  const boxes = $derived(options.map(optionCheckbox));
  const multipla = $derived(boxes.some(Boolean));
  const marcadas = $derived(boxes.filter(box => box?.checked).length);

  const kinds = $derived(options.map(kindOf));
  const isPermission = $derived(!planReview && isPermissionFn(options));
</script>

{#snippet linkedText(text: string, plain = false)}
  {#each plain ? httpTextParts(text) : questionParts(text) as part}
    {#if part.kind === 'link'}
      <a class="q-link" href={part.href ?? part.text} target="_blank" rel="noopener noreferrer"
         onclick={openLink} onkeydown={(event) => event.stopPropagation()}>{part.text}</a>
    {:else if part.kind === 'code'}<code class="q-code">{part.text}</code>{:else}{part.text}{/if}
  {/each}
{/snippet}

{#each [{ interactionId, onSelect, onSubmit }] as displayed (displayed.interactionId)}
<div class="options-wrap">
  {#if isPermission}
    <span class="perm-chip">{m.permissao_pedido()}</span>
  {/if}
  <p class="question">
    {@render linkedText(question)}
  </p>
  <div class="options-list">
    {#each options as opt, i}
      <button
        class="option-btn"
        class:option-btn--allow={isPermission && kinds[i] === 'allow'}
        class:option-btn--always={isPermission && kinds[i] === 'always'}
        class:option-btn--deny={isPermission && kinds[i] === 'deny'}
        style="animation-delay: {i * 40}ms"
        onclick={() => planKey(opt) === 'changes' ? (feedbackOpen = !feedbackOpen) : displayed.onSelect(i + 1, displayed.interactionId)}
        aria-pressed={multipla ? !!boxes[i]?.checked : undefined}
        aria-expanded={planKey(opt) === 'changes' ? feedbackOpen : undefined}
        title={planKey(opt) ? opt : undefined}
        aria-label={planKey(opt) ? `${i + 1}. ${opt}` : undefined}
      >
        <span class="opt-num">{i + 1}.</span>
        {#if multipla}
          <!-- Decorativo: quem anuncia marcado/desmarcado e o aria-pressed do botao. -->
          <span class="opt-caixa" class:opt-caixa--on={!!boxes[i]?.checked} aria-hidden="true">
            {!!boxes[i]?.checked ? '✔' : ''}
          </span>
        {/if}
        <span class="opt-text">{@render linkedText(multipla ? boxes[i]?.label ?? opt : label(opt))}</span>
      </button>
      {#if feedbackOpen && planKey(opt) === 'changes'}
        <form class="plan-feedback" onsubmit={(e) => { e.preventDefault(); void sendFeedback(i + 1, displayed.interactionId, displayed.onSelect); }}>
          <!-- svelte-ignore a11y_autofocus -->
          <textarea bind:value={feedback} rows="3" autofocus disabled={sending}
                    placeholder={m.native_plan_review_changes_placeholder()}
                    aria-label={m.native_plan_review_changes_placeholder()}></textarea>
          <button type="submit" class="feedback-send" disabled={!feedback.trim() || sending} aria-busy={sending}>
            {m.native_send()}
          </button>
        </form>
      {/if}
    {/each}
    {#if multipla && onSubmit}
      <!-- Marcar não envia. Sem este botão a única saída era Cancelar. -->
      <button
        class="option-btn option-btn--enviar"
        style="animation-delay: {options.length * 40}ms"
        onclick={() => displayed.onSubmit?.(displayed.interactionId)}
        disabled={marcadas === 0}
      >
        <span class="opt-num">➤</span>
        <span class="opt-text">{m.opcoes_enviar_marcadas({ n: marcadas })}</span>
      </button>
    {/if}
    <button
      class="option-btn option-btn--cancel"
      style="animation-delay: {(options.length + 1) * 40}ms"
      onclick={onCancel}
    >
      <span class="opt-num">✕</span>
      <span class="opt-text">{m.comum_cancelar()}</span>
    </button>
  </div>
</div>
{/each}

<style>
  /* Mesmo material do cartão nativo (AskQuestionCard): os dois desenham a MESMA coisa — uma
     pergunta com opções — e antes um era um cartão e o outro, botões soltos sobre o papel de
     parede. Sem `--surface-raised` cru: quem tem papel de parede via retângulo chapado boiando. */
  .options-wrap {
    align-self: stretch;
    max-width: 600px;
    margin: var(--space-2) 0;
    background: var(--surface-raised);
    border: 1px solid var(--border-default);
    border-radius: var(--radius-lg);
    padding: var(--space-4) var(--space-4) var(--space-5);
  }

  .question {
    font-size: var(--text-lg);
    color: var(--text-primary);
    font-weight: 500;
    margin-bottom: var(--space-4);
    line-height: 1.4;
  }

  /* Pedido de permissao: chip + botoes com semantica visual (permitir/sempre/negar). */
  .perm-chip {
    display: inline-block;
    font-size: var(--text-xs);
    font-weight: 600;
    color: var(--accent);
    background: var(--accent-dim);
    border-radius: var(--radius-full);
    padding: 2px 10px;
    margin-bottom: var(--space-2);
  }
  .q-link { color: var(--accent); text-decoration: underline; overflow-wrap: anywhere; }
  .q-code { font-family: var(--font-mono); font-size: 0.85em; background: var(--surface-inset); padding: 2px 6px; border-radius: 4px; word-break: break-all; }
  .option-btn--allow {
    background: var(--accent);
    border-color: var(--accent);
  }
  .option-btn--allow .opt-text, .option-btn--allow .opt-num { color: #fff; }
  .option-btn--allow .opt-text :global(a) { color: inherit; }
  .option-btn--allow:active { background: var(--accent-press); }
  .option-btn--always {
    background: var(--accent-dim);
    border-color: var(--accent);
  }
  .option-btn--always .opt-text { color: var(--accent); }
  .option-btn--deny {
    border-color: var(--error);
  }
  .option-btn--deny .opt-text, .option-btn--deny .opt-num { color: var(--error); }

  .options-list {
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
  }

  .option-btn {
    width: 100%;
    min-height: 52px;
    /* Dentro do cartão, a opção precisa se destacar DELE: `--surface-inset` é o token de campo
       (o que recebe toque/entrada), e é ele que dá contraste sem virar segundo cartão. */
    background: var(--surface-inset);
    border: 1px solid var(--border-default);
    border-radius: var(--radius-lg);
    display: flex;
    align-items: center;
    gap: var(--space-3);
    padding: 0 var(--space-4);
    text-align: left;
    cursor: pointer;
    transition: background 180ms ease-out;
    animation: option-in 220ms ease-out both;
  }

  .option-btn:active {
    background: var(--bg-hover);
  }

  .option-btn--cancel {
    border-color: var(--error);
    color: var(--error);
  }

  /* Enviar as marcadas: é a ação POSITIVA da múltipla escolha, então tem o peso do acento —
     Cancelar continua sendo a saída, não o caminho. Sem marcação nenhuma ele desabilita: enviar
     zero opção é o mesmo que cancelar, e oferecer duas portas pro mesmo lugar confunde. */
  .option-btn--enviar {
    border-color: var(--accent);
    color: var(--accent);
    font-weight: 600;
  }
  .option-btn--enviar:disabled {
    opacity: 0.45;
    border-color: var(--border-subtle);
    color: var(--text-muted);
    font-weight: 400;
  }
  /* Caixinha: o estado vira desenho, e o rótulo fica só com o texto. */
  .opt-caixa {
    flex-shrink: 0;
    width: 18px; height: 18px;
    display: inline-flex; align-items: center; justify-content: center;
    border: 1px solid var(--border); border-radius: var(--radius-sm);
    font-size: 11px; line-height: 1;
  }
  .opt-caixa--on {
    background: var(--accent);
    border-color: var(--accent);
    color: var(--bg-base);
  }

  .plan-feedback { display: grid; gap: var(--space-2); }
  .plan-feedback textarea {
    width: 100%;
    resize: vertical;
    background: var(--surface-inset);
    border: 1px solid var(--border-default);
    border-radius: var(--radius-lg);
    padding: var(--space-2) var(--space-3);
    color: var(--text-primary);
    font: inherit;
  }
  .feedback-send {
    justify-self: end;
    min-height: 44px;
    padding: 0 var(--space-4);
    border-radius: var(--radius-md);
    background: var(--accent);
    color: var(--bg-base);
    font-weight: 600;
  }
  .feedback-send:disabled { opacity: 0.45; cursor: default; }

  .opt-num {
    font-family: var(--font-mono);
    font-size: var(--text-sm);
    color: var(--text-secondary);
    flex-shrink: 0;
    min-width: 20px;
  }

  .option-btn--cancel .opt-num {
    color: var(--error);
  }

  .opt-text {
    font-size: var(--text-base);
    color: var(--text-primary);
  }

  .option-btn--cancel .opt-text {
    color: var(--error);
  }
</style>
