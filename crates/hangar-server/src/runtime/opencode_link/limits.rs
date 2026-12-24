//! Cota do OpenCode Go e limite de gasto do OpenCode Console, só o que vale para o modelo da conversa.
use super::*;
use hangar_api::session::UsageWindow;

/// O modelo em uso e as janelas que valem para ele, pela regra da tela do próprio OpenCode; vazio quando nenhuma vale. Dos
/// provedores só o dono do login sai daqui: o resto pode trazer a chave.
pub(super) async fn read(link:&Link,client:&Client) -> Result<(String,Vec<UsageWindow>),CallError> {
    let place = hangar_opencode::client::directory_query(&link.setup.cwd.to_string_lossy());
    let mut model = client.call("GET",&link.path(""),None).await?["data"]["model"].take();
    // Sem modelo escolhido a conversa roda no padrão, e só a última resposta diz qual é.
    if model.is_null() {
        let found = client.call("GET",&link.path("/message?order=desc&limit=20"),None).await?;
        model = found["data"].as_array().into_iter().flatten().find(|message|message["type"] == "assistant").map_or(Value::Null,|message|message["model"].clone());
    }
    let wanted = model_id(&model);
    let Some(provider) = model["providerID"].as_str() else { return Ok((wanted,Vec::new())) };
    let listed = |found:&Value|found["data"].as_array().into_iter().flatten().find(|one|one["id"] == provider).cloned();
    let found = opencode_settled(client,&format!("/api/provider?{place}"),|found|listed(found).is_some()).await?;
    let Some(found) = listed(&found) else { return Err(CallError::Unknown("o OpenCode não listou o provedor do modelo".into())) };
    // Chave própria e login de outro provedor não têm limite a informar: nem se pergunta ao Console.
    if found["integrationID"] != "opencode" { return Ok((wanted,Vec::new())); }
    let on_go = provider == "opencode-go";
    let free = link.facts(client,&wanted).await?.free;
    if free && !on_go { return Ok((wanted,Vec::new())); }
    let info = match client.call("GET",&format!("/api/experimental/usage/limits?{place}"),None).await {
        // Versão do OpenCode anterior à rota.
        Err(error) if error.status() == Some(404) => return Ok((wanted,Vec::new())),
        found => found?["data"].take(),
    };
    let budgets = info["budgets"].as_array().filter(|_|!free).map(Vec::as_slice).unwrap_or_default();
    let windows = windows(on_go.then_some(&info["go"]),budgets,&wanted);
    Ok((wanted,windows))
}

/// `go`: a franquia, quando o modelo é do Go.
fn windows(go:Option<&Value>,budgets:&[Value],model:&str) -> Vec<UsageWindow> {
    let window = |label:&str,pct:f64,at:&Value|UsageWindow { label:label.into(),pct:pct.clamp(0.0,100.0),reset_ts:at.as_f64().map(|ms|ms / 1000.0) };
    let meter = |label:&str,name:&str|{
        let meter = &go?[name];
        Some(window(label,if meter["limited"] == true { 100.0 } else { meter["percent"].as_f64()? },&meter["resetsAt"]))
    };
    // Um mês só na tela: vale o que está mais perto de parar o modelo.
    let month = budgets.iter().filter_map(|budget|Some(window("30d",budget_used(budget,model,go.is_some())?,&budget["resetsAt"])))
        .chain(meter("30d","monthly")).max_by(|a,b|a.pct.total_cmp(&b.pct));
    [meter("5h","rolling"),meter("7d","weekly"),month].into_iter().flatten().collect()
}

/// Quanto do limite de gasto o modelo já usou, em %; `None` quando o limite não é dele. O Go tem franquia própria e fica
/// fora do limite geral.
fn budget_used(budget:&Value,model:&str,on_go:bool) -> Option<f64> {
    let spent = if budget["coverage"] == "all" { if on_go { return None; } budget["spent"].as_f64()? } else {
        let entry = budget["models"].as_array()?.iter().find(|one|model_id(one) == model)?;
        if budget["per"] == "model" { entry["spent"].as_f64().unwrap_or(0.0) } else { budget["spent"].as_f64()? }
    };
    let limit = budget["limit"].as_f64()?;
    Some(if limit > 0.0 { spent / limit * 100.0 } else { 100.0 })
}

#[cfg(test)]
mod tests {
    use super::*;

    const RESET:f64 = 1_798_000_000_000.0;

    fn meter(percent:f64,limited:bool) -> Value { json!({"percent":percent,"limited":limited,"resetsAt":RESET}) }

    fn budget(limit:f64,spent:f64,fields:Value) -> Value {
        let mut budget = json!({"limit":limit,"spent":spent,"per":"set","coverage":"all","models":[],"resetsAt":RESET});
        for (key,value) in fields.as_object().into_iter().flatten() { budget[key] = value.clone(); }
        budget
    }

    /// Serviço de mentira com o modelo escolhido na conversa; devolve também os caminhos pedidos.
    fn service(model:Value,info:Result<Value,u16>) -> (Client,Arc<Mutex<Vec<String>>>) {
        let asked = Arc::new(Mutex::new(Vec::new()));
        let seen = asked.clone();
        let client = Client::fake(move|_,path,_|{
            let route = path.split('?').next().unwrap().to_owned();
            seen.lock().unwrap().push(route.clone());
            Ok(json!({"data":match route.as_str() {
                "/api/session/ses_a" => json!({"id":"ses_a","model":model}),
                "/api/session/ses_a/message" => json!([{"type":"user"},{"type":"assistant","model":{"providerID":"opencode-go","id":"qwen"}}]),
                "/api/provider" => json!([{"id":"opencode","integrationID":"opencode"},{"id":"opencode-go","integrationID":"opencode"},{"id":"venice","integrationID":"venice"}]),
                "/api/model" => json!([{"providerID":"opencode","id":"astra","cost":[{"input":3.0}],"limit":{"context":1000}},
                    {"providerID":"opencode-go","id":"qwen","cost":[{"input":1.0}],"limit":{"context":1000}},{"providerID":"opencode","id":"free","cost":[{"input":0.0}]}]),
                "/api/experimental/usage/limits" => match &info {
                    Ok(info) => info.clone(),
                    Err(status) => return Err(CallError::Refused { status:*status,tag:String::new(),message:String::new() }),
                },
                other => panic!("{other}"),
            }}))
        });
        (client,asked)
    }

    async fn ask(client:&Client) -> Result<Vec<UsageWindow>,CallError> {
        let setup = Setup { conversation:"ses_a".into(),cwd:"/w".into(),mirror:PathBuf::new(),create:Value::Null,environment:BTreeMap::new(),start:false };
        read(&Link::new(Arc::new(Hub::connected(client.clone())),setup),client).await.map(|(_,windows)|windows)
    }

    async fn shown(model:Value,info:Value) -> Vec<(String,f64)> {
        let (client,_) = service(model,Ok(info));
        ask(&client).await.unwrap().into_iter().map(|one|{
            assert_eq!(one.reset_ts,Some(RESET / 1000.0));
            (one.label,one.pct)
        }).collect()
    }

    fn pairs(list:&[(&str,f64)]) -> Vec<(String,f64)> { list.iter().map(|(label,pct)|((*label).to_owned(),*pct)).collect() }

    #[tokio::test]
    async fn go_shows_its_three_windows_and_a_refusing_one_is_full() {
        let info = json!({"go":{"rolling":meter(42.0,false),"weekly":meter(18.0,false),"monthly":meter(99.0,true)},"budgets":[budget(20.0,20.0,json!({}))]});
        let go = pairs(&[("5h",42.0),("7d",18.0),("30d",100.0)]);
        assert_eq!(shown(json!({"providerID":"opencode-go","id":"qwen"}),info.clone()).await,go);
        assert_eq!(shown(Value::Null,info.clone()).await,go,"sem modelo escolhido, o da última resposta");
        assert_eq!(shown(json!({"providerID":"opencode","id":"astra"}),info).await,pairs(&[("30d",100.0)]),"fora do Go, só o limite de gasto");
    }

    #[tokio::test]
    async fn the_spend_limit_closest_to_the_end_wins_and_only_when_it_covers_the_model() {
        let entry = |id:&str,spent:f64|json!([{"providerID":"opencode","modelID":id,"name":id,"spent":spent}]);
        let info = json!({"budgets":[budget(20.0,5.0,json!({})),
            budget(10.0,9.0,json!({"coverage":"models","per":"model","models":entry("astra",6.0)})),
            budget(10.0,10.0,json!({"coverage":"models","models":entry("other",10.0)}))]});
        assert_eq!(shown(json!({"providerID":"opencode","id":"astra"}),info.clone()).await,pairs(&[("30d",60.0)]));
        assert!(shown(json!({"providerID":"opencode","id":"free"}),info).await.is_empty(),"modelo grátis segue livre");
    }

    #[tokio::test]
    async fn another_provider_or_a_free_model_never_asks_the_console_and_an_older_opencode_has_no_limits() {
        for model in [json!({"providerID":"venice","id":"x"}),json!({"providerID":"opencode","id":"free"})] {
            let (client,asked) = service(model,Err(500));
            assert!(ask(&client).await.unwrap().is_empty());
            assert!(!asked.lock().unwrap().iter().any(|path|path.contains("usage")));
        }
        let model = json!({"providerID":"opencode","id":"astra"});
        for info in [Err(404),Ok(Value::Null)] { assert!(ask(&service(model.clone(),info).0).await.unwrap().is_empty()); }
        assert_eq!(ask(&service(model,Err(503)).0).await.unwrap_err().status(),Some(503));
    }

    #[tokio::test(start_paused = true)]
    async fn a_provider_the_service_never_listed_is_a_failed_read_and_not_the_absence_of_a_limit() {
        let (client,asked) = service(json!({"providerID":"gone","id":"x"}),Err(500));
        assert!(matches!(ask(&client).await,Err(CallError::Unknown(_))));
        assert!(!asked.lock().unwrap().iter().any(|path|path.contains("usage")));
    }
}
