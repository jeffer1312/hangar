//! Os pedidos do duelo de layout: os prontos, o da pessoa e o texto que o agente recebe.
use std::path::PathBuf;
use std::sync::LazyLock;

use serde::{Deserialize, Serialize};

use crate::suite::{Case, FORMAT, Grade, Tests};

/// O pedido escrito pela pessoa.
pub(crate) const OWN: &str = "duel-own";
pub(crate) const OWN_MAX_CHARS: usize = 4000;
const OWN_BRIEF_CHARS: usize = 80;
const AGENT_TIMEOUT_S: u64 = 30 * 60;

const PREAMBLE: &str = r#"Crie uma página web completa, do zero, para o pedido abaixo. Entregue um único arquivo chamado `index.html` na raiz desta pasta, com todo o CSS e o JavaScript dentro dele. A página abre sem internet: não use CDN, fonte, imagem ou biblioteca de fora; desenhe ícones e ilustrações com SVG ou CSS. Ela precisa funcionar bem em tela de 390 px (celular) e de 1280 px (computador). Escreva os textos em português do Brasil, com dados inventados e plausíveis, sem texto de enchimento. Botões e campos principais precisam responder de verdade. Não cite na página, no título nem no código qual modelo, ferramenta ou empresa a fez. Não faça perguntas: decida o que faltar e termine com o arquivo pronto."#;

/// Um pedido do duelo, como vai no `run.json` e na tela.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Ask {
    pub id: String,
    pub title: String,
    pub brief: String,
    pub prompt: String,
}

static READY: LazyLock<[Ask; 6]> = LazyLock::new(|| {
    let ask = |id: &str, title: &str, brief: &str, prompt: &str| Ask { id: id.to_owned(), title: title.to_owned(), brief: brief.to_owned(), prompt: prompt.to_owned() };
    [
        ask(
            "duel-pricing",
            "Página de preços",
            "App de academia com 3 planos, mensal ou anual",
            r#"Página de preços do aplicativo de treino Compasso, para quem malha em casa ou na academia. São três planos: Livre, R$ 0, com 3 treinos por semana e histórico de 30 dias; Treino, R$ 29 por mês, com treinos ilimitados, gráficos de evolução e uso sem internet; e Treino + Personal, R$ 89 por mês, com tudo do Treino, um personal que ajusta a ficha toda semana e resposta em até um dia. Um controle alterna entre mensal e anual; no anual há 20% de desconto, e a página mostra o valor por mês e o total do ano. Destaque o plano Treino como o mais escolhido. Inclua uma comparação do que cada plano tem, quatro perguntas frequentes que abrem e fecham e um botão para começar em cada plano. A pessoa precisa entender a diferença entre os planos em poucos segundos."#,
        ),
        ask(
            "duel-sales",
            "Painel de vendas",
            "O mês de uma loja pequena, com gráfico, pedidos de hoje e estoque baixo",
            r#"Painel de vendas de uma loja pequena de presentes, aberto pela dona logo cedo para saber como está o mês. No alto: total vendido no mês, número de pedidos, valor médio por pedido e a diferença contra o mês passado. No meio: um gráfico com as vendas de cada dia do mês, que mostra o valor do dia ao passar o mouse ou tocar. Embaixo: os pedidos de hoje, com horário, cliente, itens, valor e situação (pago, separando, enviado, cancelado), filtro por situação e busca por cliente. Mostre também os três produtos mais vendidos e um aviso de estoque baixo. O que pede ação hoje precisa aparecer antes do resto. Trate também a busca sem resultado."#,
        ),
        ask(
            "duel-signup",
            "Cadastro em etapas",
            "Novo paciente de clínica veterinária, em 4 etapas com foto e revisão",
            r#"Cadastro de um novo paciente numa clínica veterinária, preenchido pelo tutor. São quatro etapas com o progresso à vista: dados do tutor (nome, telefone, e-mail); dados do animal (nome, espécie, raça, idade, peso e se é castrado); saúde e foto (alergias, remédios em uso, vacinas em dia e uma foto do animal, enviada do aparelho ou escolhida entre exemplos desenhados na própria página, com prévia e opção de trocar ou tirar); e revisão, com tudo o que foi preenchido e um atalho para corrigir cada parte. Avise o erro ao lado do campo, em linguagem simples, e não deixe avançar com campo obrigatório vazio. Voltar uma etapa não apaga nada. Ao confirmar, mostre a conclusão com o nome do animal e o próximo passo. O tom é acolhedor, sem parecer infantil."#,
        ),
        ask(
            "duel-festival",
            "Página de festival",
            "Três dias de música, com programação, favoritos e ingressos",
            r#"Página do Festival Maré Alta, de música ao vivo, com três dias de shows em dois palcos à beira-mar. A abertura precisa passar o clima do evento e trazer nome, datas, cidade e um botão de ingresso. Mostre a programação separada por dia, com horário, palco e artista (nomes inventados, ao menos seis por dia); a pessoa pode marcar os shows que quer ver e filtrar só os marcados. Traga três ingressos (um dia, três dias e três dias com área coberta), com preço, o que inclui e seletor de quantidade que atualiza o total. Feche com como chegar, o que pode levar e a classificação de idade. A identidade visual deve ser própria, sem cara de modelo pronto."#,
        ),
        ask(
            "duel-booking",
            "Reserva de mesa",
            "Restaurante com calendário, horários cheios e confirmação",
            r#"Tela de reserva de mesa do restaurante Quintal da Figueira, de comida brasileira. A pessoa escolhe o número de pessoas (de 1 a 10), o dia num calendário e o horário entre os disponíveis, separados em almoço e jantar. O restaurante fecha às segundas e alguns horários já estão cheios: mostre isso sem deixar escolher. Dá para escolher salão ou varanda e escrever um pedido especial. Um resumo acompanha as escolhas o tempo todo, e o botão de reservar só libera quando faltar nada, dizendo o que falta. Depois de reservar, mostre a confirmação com um código, o resumo e a opção de cancelar. Deve dar para reservar em menos de um minuto, com uma mão só no celular."#,
        ),
        ask(
            "duel-delivery",
            "Acompanhar entrega",
            "Mapa, etapas e conversa com o entregador, com o andamento simulado",
            r#"Tela para acompanhar um pedido de comida que está a caminho. Mostre um mapa desenhado na própria página, com ruas, o restaurante, a casa e o entregador andando pelo trajeto; o tempo que falta em destaque; e as etapas do pedido (recebido, em preparo, saiu para entrega, entregue), com o horário das que já passaram. Traga o cartão do entregador com nome, veículo e placa, botão de ligar e conversa rápida com mensagens prontas e campo para escrever. Mostre os itens e o total, que podem ficar recolhidos, e o endereço da entrega. Simule o andamento: a posição, o tempo e as etapas avançam sozinhos até a entrega, e então a tela pede uma nota. O que importa é responder 'onde está e quando chega' num olhar."#,
        ),
    ]
});

pub(crate) fn ready() -> &'static [Ask; 6] {
    &READY
}

/// Os pedidos escolhidos, na ordem pedida.
///
/// # Errors
///
/// Nenhum pedido, um repetido ou desconhecido, ou o da pessoa vazio ou longo demais.
pub(crate) fn chosen(ids: &[String], own: Option<&str>) -> Result<Vec<Ask>, String> {
    if ids.is_empty() {
        return Err("escolha ao menos um pedido".to_owned());
    }
    let mut asks: Vec<Ask> = Vec::with_capacity(ids.len());
    for id in ids {
        if asks.iter().any(|ask| ask.id == *id) {
            return Err(format!("pedido {id:?} escolhido duas vezes"));
        }
        asks.push(if id == OWN { own_ask(own)? } else { ready().iter().find(|ask| ask.id == *id).cloned().ok_or_else(|| format!("pedido {id:?} desconhecido"))? });
    }
    Ok(asks)
}

fn own_ask(text: Option<&str>) -> Result<Ask, String> {
    let text = text.map(str::trim).filter(|text| !text.is_empty()).ok_or("escreva o seu pedido")?;
    if text.chars().count() > OWN_MAX_CHARS {
        return Err(format!("o seu pedido passa de {OWN_MAX_CHARS} caracteres"));
    }
    let brief = text.lines().next().unwrap_or_default().chars().take(OWN_BRIEF_CHARS).collect();
    Ok(Ask { id: OWN.to_owned(), title: "Pedido escrito por você".to_owned(), brief, prompt: text.to_owned() })
}

/// O texto que o agente recebe.
pub(crate) fn compose(ask: &Ask) -> String {
    format!("{PREAMBLE}\n\n{}\n", ask.prompt.trim())
}

/// O pedido como caso, para a fila, a retomada e os nomes das sessões serem os mesmos da rodada de testes.
pub(crate) fn case_of(ask: &Ask) -> Case {
    Case {
        format: FORMAT,
        id: ask.id.clone(),
        repo: String::new(),
        commit: String::new(),
        solution_commit: None,
        setup: Vec::new(),
        agent_timeout_s: AGENT_TIMEOUT_S,
        grade: Grade { command: String::new(), timeout_s: 0 },
        tests: Tests::default(),
        category: None,
        dir: PathBuf::new(),
        hidden: Vec::new(),
        helpers: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|id| (*id).to_owned()).collect()
    }

    #[test]
    fn the_choice_keeps_the_order_and_refuses_what_cannot_run() {
        let asks = chosen(&ids(&["duel-sales", OWN, "duel-pricing"]), Some("  tela de agenda\nde um salão ")).unwrap();
        assert_eq!(asks.iter().map(|ask| ask.id.as_str()).collect::<Vec<_>>(), ["duel-sales", OWN, "duel-pricing"]);
        assert_eq!((asks[1].brief.as_str(), asks[1].prompt.as_str()), ("tela de agenda", "tela de agenda\nde um salão"));
        let long = "é".repeat(OWN_MAX_CHARS + 1);
        for (wanted, own) in [(ids(&[]), None), (ids(&["duel-x"]), None), (ids(&["duel-sales", "duel-sales"]), None), (ids(&[OWN]), None), (ids(&[OWN]), Some(" \n")), (ids(&[OWN]), Some(long.as_str()))] {
            assert!(chosen(&wanted, own).is_err(), "{wanted:?}");
        }
        assert!(chosen(&ids(&[OWN]), Some(&"é".repeat(OWN_MAX_CHARS))).is_ok(), "o limite é em caracteres");
    }

    #[test]
    fn the_prompt_is_the_preamble_and_the_ask() {
        let ask = &ready()[0];
        let text = compose(ask);
        assert!(text.starts_with(PREAMBLE) && text.trim_end().ends_with(&ask.prompt), "{text}");
    }
}
