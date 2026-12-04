use gpui_kit::component::highlighter::{GrammarConfig, LanguageRegistry};

/// Gramáticas que o gpui-kit não traz ou traz sem cor (C#, Swift e Kotlin saíram das features do `gpui-kit`
/// para não compilar em dobro). O teste `every_mapped_language_has_a_grammar_with_color_rules` acusa.
pub(crate) fn register() {
    let registry = LanguageRegistry::singleton();
    for (name, aliases, language, highlights) in [
        ("csharp", &["cs", "c#"][..], tree_sitter_c_sharp::LANGUAGE, tree_sitter_c_sharp::HIGHLIGHTS_QUERY),
        ("swift", &[][..], tree_sitter_swift::LANGUAGE, tree_sitter_swift::HIGHLIGHTS_QUERY),
        ("kotlin", &["kt", "kts", "ktm"][..], tree_sitter_kotlin_sg::LANGUAGE, tree_sitter_kotlin_sg::HIGHLIGHTS_QUERY),
        // O pacote do Pascal não exporta as regras; cópia de queries/highlights.scm (Isopod/tree-sitter-pascal, MIT).
        ("pascal", &["pas", "dpr", "dpk"][..], tree_sitter_pascal::LANGUAGE, include_str!("pascal_highlights.scm")),
        ("dart", &[][..], tree_sitter_dart::LANGUAGE, tree_sitter_dart::HIGHLIGHTS_QUERY),
    ] {
        let config = GrammarConfig::new(name, tree_sitter::Language::new(language), vec![], highlights, "", "");
        registry.register(name, &config);
        for alias in aliases {
            registry.register(alias, &config);
        }
    }
}
