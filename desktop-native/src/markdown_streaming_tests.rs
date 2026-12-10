use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use gpui::{AppContext as _, HighlightStyle, TestAppContext};
use gpui_kit::base::text::{
    CodeBlockHighlighterFn, MarkdownExtensions, MarkdownNode, MarkdownParseContext, MarkdownPlugin,
    TextViewState, code_highlight_cache_stats, markdown_ast,
};

struct TestMermaidPlugin;

impl MarkdownPlugin for TestMermaidPlugin {
    fn is_block(&self) -> bool {
        true
    }

    fn name(&self) -> &str {
        "mermaid"
    }

    fn parse(
        &self,
        node: &markdown_ast::Node,
        context: &MarkdownParseContext<'_>,
    ) -> Option<MarkdownNode> {
        let markdown_ast::Node::Code(code) = node else {
            return None;
        };
        code.lang
            .as_deref()
            .filter(|lang| lang.eq_ignore_ascii_case("mermaid"))?;
        if code.value.trim().is_empty() {
            return None;
        }
        Some(
            MarkdownNode::new(self.name(), code.value.clone())
                .text(code.value.clone())
                .markdown(context.node_source(node).unwrap_or_default().to_owned()),
        )
    }
}

fn split_utf8_chunks(text: &str, approx_bytes: usize) -> Vec<&str> {
    let mut chunks = Vec::new();
    let mut start = 0;
    while start < text.len() {
        let mut end = (start + approx_bytes).min(text.len());
        while end < text.len() && !text.is_char_boundary(end) {
            end += 1;
        }
        chunks.push(&text[start..end]);
        start = end;
    }
    chunks
}

fn build_large_streaming_markdown(sections: usize) -> String {
    let mut doc = String::with_capacity(sections * 1400);
    doc.push_str("# Relatório Técnico de Otimização\n\n");
    for idx in 0..sections {
        doc.push_str(&format!("## Seção {idx}: Revisão de Ação e Desempenho\n\n"));
        doc.push_str(&format!(
            "Nesta seção {idx}, validamos **formatação composta**, *ênfase em português com acentuação* (ação, coração, produção, 中文), `código_inline_{idx}`, ~~texto removido~~ e [referência direta](https://example.org/secao/{idx}).\n\n"
        ));
        doc.push_str(&format!(
            "```rust\nfn process_section_{idx}(items: &[usize]) -> usize {{\n    let mut total = 0;\n    for &value in items {{\n        total += value.saturating_mul({idx} + 1);\n    }}\n    total\n}}\n```\n\n"
        ));
        doc.push_str(&format!(
            "| Métrica | Antes | Depois | Delta |\n| :--- | :---: | :---: | ---: |\n| Latência {idx} | 42 ms | 3 ms | -93% |\n| Blocos | {} | 1 | ótimo |\n\n",
            idx + 4
        ));
        doc.push_str(&format!(
            "- Item principal {idx} com `trecho`\n  - Subitem aninhado A com **negrito**\n  - Subitem aninhado B com *itálico*\n- Segundo item da lista {idx}\n\n"
        ));
        doc.push_str(&format!(
            "> Nota técnica da seção {idx}: manter compatibilidade com UTF-8 e blocos fechados.\n\n"
        ));
    }
    doc
}

#[gpui::test]
fn streaming_chunks_match_full_parse_on_complex_document(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);

    let document = concat!(
        "# Título Principal\n\n",
        "Parágrafo inicial com **negrito**, *itálico*, `código`, ~~risco~~, acentuação (ação, produção, revisão) e CJK 中文.\n\n",
        "```rust\nfn main() {\n    // linha em branco dentro do bloco de código\n\n    println!(\"olá mundo\");\n}\n```\n\n",
        "~~~~python\ndef calcular(x: int) -> int:\n    return x * 2\n~~~~\n\n",
        "- item um\n  - subitem **aninhado**\n- item dois\n\n",
        "1. passo um\n3. passo três\n7. passo sete\n\n",
        "> Bloco citado com *ênfase*.\n>\n> Segundo parágrafo citado.\n\n",
        "| Coluna A | Coluna B | Valor |\n",
        "| :--- | :---: | ---: |\n",
        "| Produção | `ok` | 100 |\n",
        "| Diferença | **mínima** | 1 |\n\n",
        "```mermaid\ngraph TD\n    A[Início] --> B[Fim]\n```\n\n",
        "<hangar-ref kind=\"quote\" v=\"1\" source=\"s:1\">\n<hangar-text>\ntrecho **citado**\n</hangar-text>\n</hangar-ref>\n\n",
        "---\n\n",
        "Parágrafo final com [link](https://example.org/final).\n",
    );

    let make_extensions = || MarkdownExtensions::default().plugin(TestMermaidPlugin);
    let chunks = split_utf8_chunks(document, 37);
    let mut accumulated = String::from(chunks[0]);

    let streamed = cx.update(|cx| {
        cx.new(|cx| TextViewState::markdown_with_extensions(&accumulated, make_extensions(), cx))
    });
    cx.run_until_parked();

    for chunk in &chunks[1..] {
        accumulated.push_str(chunk);
        streamed.update(cx, |state, cx| state.set_streaming_text(&accumulated, cx));
        cx.run_until_parked();
    }

    let full = cx.update(|cx| {
        cx.new(|cx| TextViewState::markdown_with_extensions(document, make_extensions(), cx))
    });
    cx.run_until_parked();

    streamed.read_with(cx, |streamed, _| {
        full.read_with(cx, |full, _| {
            assert_eq!(streamed.rendered_text().as_str(), full.rendered_text().as_str());
            assert_eq!(streamed.parsed_blocks_snapshot(), full.parsed_blocks_snapshot());
            let stats = streamed.streaming_parse_stats();
            assert!(
                stats.incremental_parses > 0,
                "esperava parses incrementais durante o streaming: {stats:?}"
            );
            assert!(
                stats.reused_blocks > 0,
                "esperava blocos estáveis reaproveitados: {stats:?}"
            );
        });
    });
}

#[gpui::test]
fn streaming_with_close_hanging_reuses_settled_blocks(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);

    let full_raw = concat!(
        "# Cabeçalho\n\n",
        "Primeiro parágrafo fechado com detalhes de produção.\n\n",
        "```rust\nlet valor = 42;\n```\n\n",
        "Segundo parágrafo fechado.\n\n",
        "Terceiro parágrafo com **negrito crescendo aos poucos** e `código inline` e [documentação oficial](https://example.org/docs/guia).\n",
    );

    // Simula a saída do `mend::close_hanging` durante streaming: o final da string muda a cada
    // passo enquanto `**`, `` ` `` e `[link](...` ainda estão abertos, quebrando `strip_prefix`.
    let chunks = split_utf8_chunks(full_raw, 11);
    let mut raw = String::from(chunks[0]);
    let initial = crate::mend::close_hanging(&raw).into_owned();

    let streamed = cx.update(|cx| cx.new(|cx| TextViewState::markdown(&initial, cx)));
    cx.run_until_parked();

    let mut non_prefix_steps = 0usize;
    let mut prev_mended = initial;
    for chunk in &chunks[1..] {
        raw.push_str(chunk);
        let mended = crate::mend::close_hanging(&raw).into_owned();
        if !mended.starts_with(&prev_mended) {
            non_prefix_steps += 1;
        }
        streamed.update(cx, |state, cx| state.set_streaming_text(&mended, cx));
        cx.run_until_parked();
        prev_mended = mended;
    }

    assert!(
        non_prefix_steps > 0,
        "o cenário precisa exercer passos em que close_hanging reescreve a cauda"
    );

    let full = cx.update(|cx| cx.new(|cx| TextViewState::markdown(full_raw, cx)));
    cx.run_until_parked();

    streamed.read_with(cx, |streamed, _| {
        full.read_with(cx, |full, _| {
            assert_eq!(streamed.rendered_text().as_str(), full.rendered_text().as_str());
            assert_eq!(streamed.parsed_blocks_snapshot(), full.parsed_blocks_snapshot());
            let stats = streamed.streaming_parse_stats();
            assert!(
                stats.incremental_parses >= non_prefix_steps,
                "passos com close_hanging devem reutilizar o prefixo estável em vez de cair em full parse: {stats:?}"
            );
            assert!(
                stats.reused_blocks > 0,
                "blocos anteriores fechados devem ser reaproveitados: {stats:?}"
            );
        });
    });
}

#[gpui::test]
fn reference_definitions_and_footnotes_fall_back_safely_to_full_parse(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);

    let with_refs = concat!(
        "Veja o [guia completo][doc] e a referência implícita [api].\n\n",
        "Parágrafo intermediário com **ênfase**.\n\n",
        "```rust\nlet x = 1;\n```\n\n",
        "[doc]: https://example.org/guia \"Guia\"\n",
        "[api]: https://example.org/api\n",
    );

    let with_footnote = concat!(
        "Texto principal com nota de rodapé[^obs].\n\n",
        "Segundo parágrafo comum.\n\n",
        "[^obs]: Detalhe explicado apenas no final da resposta.\n",
    );

    let with_footnote_after_dollars_and_html = concat!(
        "Nota importante[^1].\n\n",
        "$$5 e $10 são válidos.\n\n",
        "<!--\n```\n-->\n\n",
        "[^1]: Detalhe após comentário e cifrões.\n",
    );

    for document in [with_refs, with_footnote, with_footnote_after_dollars_and_html] {
        let chunks = split_utf8_chunks(document, 29);
        let mut acc = String::from(chunks[0]);
        let streamed = cx.update(|cx| cx.new(|cx| TextViewState::markdown(&acc, cx)));
        cx.run_until_parked();

        for chunk in &chunks[1..] {
            acc.push_str(chunk);
            streamed.update(cx, |state, cx| state.set_streaming_text(&acc, cx));
            cx.run_until_parked();
        }

        let full = cx.update(|cx| cx.new(|cx| TextViewState::markdown(document, cx)));
        cx.run_until_parked();

        streamed.read_with(cx, |streamed, _| {
            full.read_with(cx, |full, _| {
                assert_eq!(
                    streamed.rendered_text().as_str(),
                    full.rendered_text().as_str(),
                    "texto renderizado divergiu em documento com referência/footnote"
                );
                assert_eq!(
                    streamed.parsed_blocks_snapshot(),
                    full.parsed_blocks_snapshot(),
                    "estrutura de blocos divergiu em documento com referência/footnote"
                );
            });
        });
    }
}

#[gpui::test]
fn ambiguous_boundaries_match_full_parse(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);

    let cases = [
        // Setext heading formado só quando a linha de sublinhado chega.
        (
            "setext-heading",
            vec!["Introdução.\n\nTítulo Setext", "\n", "---\n\nParágrafo seguinte."],
        ),
        // Lista solta (loose list): linha em branco entre itens mantém a mesma lista.
        (
            "loose-list",
            vec!["Abertura.\n\n- item 1\n\n", "- item 2\n\n", "  continuação\n\n", "Fechamento."],
        ),
        // Código recuado separado por linha em branco continua único bloco.
        (
            "indented-code",
            vec!["Abertura.\n\n    linha 1\n\n", "    linha 2\n\n", "Texto final."],
        ),
        // Bloco math $$ com linha em branco interna, e cercas de 3/4 cifrões e prosa com $$.
        (
            "math-flow-blank-line",
            vec!["Antes.\n\n$$\nx = 1\n\n", "y = 2\n$$\n\nDepois."],
        ),
        (
            "math-flow-multi-dollar-fence",
            vec![
                "Antes.\n\n$$$\nx = 1\n$$\n\ny = 2\n$$$\n\n",
                "$$$$\na = 1\n\nb = 2\n$$$$\n\n",
                "$$5 + $10 = $15\n\nDepois.",
            ],
        ),
        // Tag HTML tipo 1 sem `>` na linha de abertura (`<style` antes de `script` no laço).
        (
            "html-style-multiline-block",
            vec!["Antes.\n\n<style\nbody { color: red; }\n\n", "p { margin: 0; }\n</style>\n\nDepois."],
        ),
        // Fenced code block com 4 crases contendo 3 crases internas e linhas em branco.
        (
            "nested-backtick-fence",
            vec![
                "Antes.\n\n````markdown\n```rust\nfn a() {}\n\n",
                "```\n````\n\nDepois.",
            ],
        ),
        // Bloco <hangar-ref> com linha em branco interna.
        (
            "hangar-ref-blank-line",
            vec![
                "Antes.\n\n<hangar-ref kind=\"quote\" v=\"1\" source=\"s:1\">\nlinha 1\n\n",
                "linha 2\n</hangar-ref>\n\nDepois.",
            ],
        ),
    ];

    for (name, chunks) in cases {
        let mut acc = String::from(chunks[0]);
        let streamed = cx.update(|cx| cx.new(|cx| TextViewState::markdown(&acc, cx)));
        cx.run_until_parked();

        for chunk in &chunks[1..] {
            acc.push_str(chunk);
            streamed.update(cx, |state, cx| state.set_streaming_text(&acc, cx));
            cx.run_until_parked();
        }

        let full = cx.update(|cx| cx.new(|cx| TextViewState::markdown(&acc, cx)));
        cx.run_until_parked();

        streamed.read_with(cx, |streamed, _| {
            full.read_with(cx, |full, _| {
                assert_eq!(
                    streamed.rendered_text().as_str(),
                    full.rendered_text().as_str(),
                    "caso {name}: texto renderizado divergiu"
                );
                assert_eq!(
                    streamed.parsed_blocks_snapshot(),
                    full.parsed_blocks_snapshot(),
                    "caso {name}: blocos divergiram"
                );
            });
        });
    }
}

#[gpui::test]
fn frontmatter_enabled_preserves_mid_document_horizontal_rules(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);

    let chunks = [
        "Introdução.\n\n---",
        "\n\nParágrafo intermediário.\n\n---\n\nFim.",
    ];
    let mut acc = String::from(chunks[0]);
    let streamed = cx.update(|cx| {
        cx.new(|cx| {
            TextViewState::markdown_with_extensions(&acc, MarkdownExtensions::default().frontmatter(), cx)
        })
    });
    cx.run_until_parked();

    for chunk in &chunks[1..] {
        acc.push_str(chunk);
        streamed.update(cx, |state, cx| state.set_streaming_text(&acc, cx));
        cx.run_until_parked();
    }

    let full = cx.update(|cx| {
        cx.new(|cx| {
            TextViewState::markdown_with_extensions(&acc, MarkdownExtensions::default().frontmatter(), cx)
        })
    });
    cx.run_until_parked();

    streamed.read_with(cx, |streamed, _| {
        full.read_with(cx, |full, _| {
            assert_eq!(streamed.rendered_text().as_str(), full.rendered_text().as_str());
            assert_eq!(streamed.parsed_blocks_snapshot(), full.parsed_blocks_snapshot());
        });
    });
}

#[gpui::test]
fn code_with_bracket_colon_keeps_incremental_parsing_active(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);

    let chunks = [
        "# Tipos TypeScript\n\n```ts\ntype Dict = { [key: string]: number };\n```\n\n",
        "Parágrafo explicando [Nota]: comportamento normal.\n\n",
        "Segundo parágrafo crescendo",
        " com mais detalhes.",
    ];
    let mut acc = String::from(chunks[0]);
    let streamed = cx.update(|cx| cx.new(|cx| TextViewState::markdown(&acc, cx)));
    cx.run_until_parked();

    for chunk in &chunks[1..] {
        acc.push_str(chunk);
        streamed.update(cx, |state, cx| state.set_streaming_text(&acc, cx));
        cx.run_until_parked();
    }

    let full = cx.update(|cx| cx.new(|cx| TextViewState::markdown(&acc, cx)));
    cx.run_until_parked();

    streamed.read_with(cx, |streamed, _| {
        full.read_with(cx, |full, _| {
            assert_eq!(streamed.parsed_blocks_snapshot(), full.parsed_blocks_snapshot());
            let stats = streamed.streaming_parse_stats();
            assert!(
                stats.incremental_parses >= 2 && stats.reused_blocks > 0,
                "código/prosa com `]:` não deve desabilitar o parse incremental: {stats:?}"
            );
        });
    });
}

#[gpui::test]
fn code_highlight_cache_reuses_settled_blocks_and_respects_lru_limit(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);

    let calls = Arc::new(AtomicUsize::new(0));
    let calls_counter = calls.clone();
    let highlighter: Arc<CodeBlockHighlighterFn> = Arc::new(move |block| {
        calls_counter.fetch_add(1, Ordering::Relaxed);
        if block.lang().is_none() {
            return Vec::new();
        }
        let len = block.code().len();
        if len == 0 {
            Vec::new()
        } else {
            vec![(0..len, HighlightStyle::default())]
        }
    });

    let base = concat!(
        "# Blocos de código\n\n",
        "```rust\nfn alpha() -> usize { 1 }\n```\n\n",
        "```python\ndef beta(x):\n    return x + 1\n```\n\n",
        "```sql\nSELECT id, nome FROM pacientes;\n```\n\n",
        "```\nsaida crua sem linguagem não deve poluir o cache LRU\n```\n\n",
        "Explicação inicial",
    );
    let mut text = base.to_string();
    let state = cx.update(|cx| cx.new(|cx| TextViewState::markdown(&text, cx)));
    cx.run_until_parked();

    let counted = state.read_with(cx, |state, _| state.highlight_code_blocks(&highlighter));
    assert_eq!(counted, 4);
    assert_eq!(calls.load(Ordering::Relaxed), 4);

    // Durante 20 deltas no parágrafo final (inclusive com close_hanging reescrevendo a cauda),
    // os 4 blocos de código assentados não podem ser re-destacados nenhuma vez.
    for step in 0..20 {
        let raw = format!("{text} **termo_{step}");
        let mended = crate::mend::close_hanging(&raw).into_owned();
        state.update(cx, |state, cx| state.set_streaming_text(&mended, cx));
        cx.run_until_parked();
        assert_eq!(
            state.read_with(cx, |state, _| state.highlight_code_blocks(&highlighter)),
            4
        );
        text = format!("{text} **termo_{step}**");
        state.update(cx, |state, cx| state.set_streaming_text(&text, cx));
        cx.run_until_parked();
        assert_eq!(
            state.read_with(cx, |state, _| state.highlight_code_blocks(&highlighter)),
            4
        );
    }
    assert_eq!(
        calls.load(Ordering::Relaxed),
        4,
        "os 4 blocos de código fechados devem ser destacados exatamente uma vez durante o streaming"
    );

    // Uma nova TextViewState (como na troca de extensões ao finalizar a resposta) deve reaproveitar
    // os 3 blocos com linguagem no cache LRU global; o bloco sem linguagem e sem estilo fica fora do LRU.
    let hits_before = code_highlight_cache_stats().hits;
    let reopened = cx.update(|cx| cx.new(|cx| TextViewState::markdown(&text, cx)));
    cx.run_until_parked();
    assert_eq!(
        reopened.read_with(cx, |state, _| state.highlight_code_blocks(&highlighter)),
        4
    );
    assert_eq!(
        calls.load(Ordering::Relaxed),
        5,
        "apenas o bloco sem linguagem (fora do LRU global) deve chamar o highlighter na nova view"
    );
    assert!(code_highlight_cache_stats().hits >= hits_before + 3);

    // Excede o teto do LRU (128 entradas) e valida que o cache permanece limitado em memória.
    let evictions_before = code_highlight_cache_stats().evictions;
    let mut many_blocks = String::new();
    for idx in 0..160 {
        many_blocks.push_str(&format!("```rust\nfn unique_block_{idx}() -> usize {{ {idx} }}\n```\n\n"));
    }
    let many = cx.update(|cx| cx.new(|cx| TextViewState::markdown(&many_blocks, cx)));
    cx.run_until_parked();
    assert_eq!(
        many.read_with(cx, |state, _| state.highlight_code_blocks(&highlighter)),
        160
    );
    let stats = code_highlight_cache_stats();
    assert!(
        stats.entries <= 128,
        "cache LRU deve respeitar o teto de entradas: {stats:?}"
    );
    assert!(
        stats.bytes <= 2 * 1024 * 1024,
        "cache LRU deve respeitar o teto de memória: {stats:?}"
    );
    assert!(
        stats.evictions > evictions_before,
        "evicções LRU devem ocorrer acima do teto: {stats:?}"
    );
}

#[gpui::test]
fn streaming_large_response_reuses_settled_blocks(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);

    // Resposta estruturada extensa chegando em partes, com close_hanging ativo na cauda.
    let document = build_large_streaming_markdown(45);
    assert!(
        document.len() >= 25_000,
        "documento extenso deve ter ao menos 25 KB, obteve {} bytes",
        document.len()
    );
    let chunks = split_utf8_chunks(&document, 200);

    let mut snapshots = Vec::with_capacity(chunks.len());
    let mut raw = String::with_capacity(document.len());
    for chunk in &chunks {
        raw.push_str(chunk);
        snapshots.push(crate::mend::close_hanging(&raw).into_owned());
    }

    let streamed = cx.update(|cx| cx.new(|cx| TextViewState::markdown(&snapshots[0], cx)));
    cx.run_until_parked();
    for snapshot in &snapshots[1..] {
        streamed.update(cx, |state, cx| state.set_streaming_text(snapshot, cx));
        cx.run_until_parked();
    }

    let full = cx.update(|cx| cx.new(|cx| TextViewState::markdown(&document, cx)));
    cx.run_until_parked();

    streamed.read_with(cx, |streamed, _| {
        full.read_with(cx, |full, _| {
            assert_eq!(streamed.rendered_text().as_str(), full.rendered_text().as_str());
            assert_eq!(streamed.parsed_blocks_snapshot(), full.parsed_blocks_snapshot());

            let stats = streamed.streaming_parse_stats();
            eprintln!(
                "[streaming markdown] bytes={} chunks={} blocks={} stats={stats:?}",
                document.len(),
                snapshots.len(),
                full.parsed_blocks_snapshot().len(),
            );
            assert!(
                stats.incremental_parses > snapshots.len() / 2,
                "maioria dos passos deve usar parse incremental: {stats:?}"
            );
            assert!(
                stats.reused_blocks > stats.reparsed_blocks * 5,
                "reuso de blocos assentados deve dominar amplamente os blocos re-parseados: {stats:?}"
            );
            assert!(
                stats.full_parses <= 4,
                "documento sem referências não deve cair em full parses repetidos: {stats:?}"
            );
        });
    });
}

#[test]
fn close_hanging_from_matches_full_close_hanging_across_every_prefix() {
    let sample = concat!(
        "Introdução com **negrito**, `código` e [link](https://example.org).\n\n",
        "```rust\nlet x = **não_fecha;\n```\n\n",
        "Parágrafo após cerca com *ênfase* e ~~risco~~.\n",
        "Segunda linha do mesmo parágrafo com **aberto e fechado**.\n\n",
        "| col1 | col2 |\n| --- | --- |\n| a | **b |\n\n",
        "Texto final com [doc](https://example.org/a_b) e `cmd`.\n",
    );

    let mut state = crate::mend::TailScanState::default();
    let mut stable_len = 0usize;

    for (end, _) in sample.char_indices().skip(1) {
        let prefix = &sample[..end];
        let full = crate::mend::close_hanging(prefix);
        let inc = crate::mend::close_hanging_from(prefix, stable_len, state);
        assert_eq!(inc, full, "divergência no corte em byte {end}");

        if full.as_ref() == prefix
            && let Some(nl) = prefix[stable_len..].rfind('\n')
        {
            let next_stable = stable_len + nl + 1;
            state.advance(&prefix[stable_len..next_stable], stable_len);
            stable_len = next_stable;
        }
    }
}

#[test]
fn plan_display_cow_avoids_allocation_without_markers_and_matches_plan_display() {
    let plain = "Resposta normal com **markdown**, `código` e acentuação em produção.\n";
    let cow = crate::interaction::plan_display_cow(plain);
    assert!(matches!(cow, std::borrow::Cow::Borrowed(_)));
    assert_eq!(cow.as_ref(), crate::interaction::plan_display(plain));

    let with_markers = "<oai-mem-citation>id</oai-mem-citation>\n<proposed_plan>\n# Plano\n</proposed_plan>\nFim.\n";
    let stripped = crate::interaction::plan_display_cow(with_markers);
    assert_eq!(stripped.as_ref(), crate::interaction::plan_display(with_markers));
}

#[gpui::test]
fn code_highlight_cache_distinguishes_fence_meta_and_hits_styled_plain_blocks(
    cx: &mut TestAppContext,
) {
    cx.update(gpui_kit::init);

    let calls = Arc::new(AtomicUsize::new(0));
    let calls_counter = calls.clone();
    let highlighter: Arc<CodeBlockHighlighterFn> = Arc::new(move |block| {
        calls_counter.fetch_add(1, Ordering::Relaxed);
        let len = block.code().len();
        if len == 0 {
            return Vec::new();
        }
        // Destaca blocos com meta `focus` ou blocos sem linguagem para testar diferenciação por meta
        // e consistência de consulta/gravação para `lang: None`.
        if block.meta().as_deref() == Some("focus") || block.lang().is_none() {
            vec![(0..len, HighlightStyle::default())]
        } else {
            Vec::new()
        }
    });

    let doc = concat!(
        "```rust focus\nlet v = 1;\n```\n\n",
        "```rust plain\nlet v = 1;\n```\n\n",
        "```\nbloco sem linguagem destacado\n```\n",
    );
    let first = cx.update(|cx| cx.new(|cx| TextViewState::markdown(doc, cx)));
    cx.run_until_parked();
    assert_eq!(first.read_with(cx, |s, _| s.highlight_code_blocks(&highlighter)), 3);
    assert_eq!(calls.load(Ordering::Relaxed), 3);

    // Segunda view com os mesmos três blocos: os dois `rust` (com metas distintos) e o bloco sem
    // linguagem (que retornou estilo não vazio) devem gerar hit no cache LRU global.
    let second = cx.update(|cx| cx.new(|cx| TextViewState::markdown(doc, cx)));
    cx.run_until_parked();
    assert_eq!(second.read_with(cx, |s, _| s.highlight_code_blocks(&highlighter)), 3);
    assert_eq!(
        calls.load(Ordering::Relaxed),
        3,
        "meta distinto deve separar chaves e bloco sem linguagem com estilos deve dar hit no LRU"
    );
}

#[gpui::test]
fn list_with_nested_fence_and_many_paragraphs_matches_full_parse(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);

    let mut doc = String::from("- ```\n  x\n  ```\n\n");
    for idx in 0..80 {
        doc.push_str(&format!("Parágrafo {idx}\n\n"));
    }
    let state = cx.update(|cx| cx.new(|cx| TextViewState::markdown(&doc, cx)));
    cx.run_until_parked();

    doc.push_str("Parágrafo final");
    state.update(cx, |state, cx| state.set_streaming_text(&doc, cx));
    cx.run_until_parked();

    let full = cx.update(|cx| cx.new(|cx| TextViewState::markdown(&doc, cx)));
    cx.run_until_parked();

    state.read_with(cx, |streamed, _| {
        full.read_with(cx, |full, _| {
            assert_eq!(streamed.rendered_text().as_str(), full.rendered_text().as_str());
            assert_eq!(streamed.parsed_blocks_snapshot(), full.parsed_blocks_snapshot());
        });
    });
}

#[gpui::test]
fn late_reference_definition_remaps_rendered_text_and_highlights(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);

    let state = cx.update(|cx| cx.new(|cx| TextViewState::markdown("[x]\n\nFim", cx)));
    cx.run_until_parked();
    state
        .update(cx, |state, cx| {
            state.set_range_highlights(
                [gpui_kit::base::text::RangeHighlight::new(
                    0..1,
                    gpui::hsla(0.0, 0.5, 0.5, 0.5),
                )],
                cx,
            )
        })
        .expect("destaque inicial válido");

    // Ao receber a definição `[x]: /dest`, o primeiro parágrafo encurta de `[x]` para `x`;
    // o fallback precisa rodar o remapeamento completo (sem atalho `tail_only`).
    state.update(cx, |state, cx| state.push_str("\n\n[x]: /dest", cx));
    cx.run_until_parked();

    let full = cx.update(|cx| cx.new(|cx| TextViewState::markdown("[x]\n\nFim\n\n[x]: /dest", cx)));
    cx.run_until_parked();

    state.read_with(cx, |streamed, _| {
        full.read_with(cx, |full, _| {
            assert_eq!(streamed.rendered_text().as_str(), full.rendered_text().as_str());
            assert_eq!(streamed.parsed_blocks_snapshot(), full.parsed_blocks_snapshot());
        });
    });
}
