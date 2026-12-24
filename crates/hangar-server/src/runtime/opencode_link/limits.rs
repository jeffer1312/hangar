//! Cota do OpenCode Go e limite de gasto do OpenCode Console, só o que vale para o modelo da conversa.
use super::*;
use hangar_opencode::client::directory_query;
use std::path::Path;

/// As janelas que valem para o modelo em uso, pela regra da tela do próprio OpenCode; vazio quando nenhuma vale. Dos
/// provedores e modelos só saem daqui o dono do login e o preço: o resto pode trazer a chave.
pub(super) async fn read(client:&Client,conversation:&str,cwd:&Path) -> Result<Vec<Value>,CallError> {
    let place = directory_query(&cwd.to_string_lossy());
    let session = client.call("GET",&format!("/api/session/{conversation}"),None).await?;
    let mut model = session["data"]["model"].clone();
    // Sem modelo escolhido a conversa roda no padrão, e só a última resposta diz qual é.
    if model.is_null() {
        let found = client.call("GET",&format!("/api/session/{conversation}/message?order=desc&limit=20"),None).await?;
        model = found["data"].as_array().into_iter().flatten().find(|message|message["type"] == "assistant").map_or(Value::Null,|message|message["model"].clone());
    }
    let Some(provider) = model["providerID"].as_str() else { return Ok(Vec::new()) };
    let providers = client.call("GET",&format!("/api/provider?{place}"),None).await?;
    // Chave própria e login de outro provedor não têm limite a informar: nem se pergunta ao Console.
    if !providers["data"].as_array().into_iter().flatten().any(|one|one["id"] == provider && one["integrationID"] == "opencode") { return Ok(Vec::new()); }
    let info = match client.call("GET",&format!("/api/experimental/usage/limits?{place}"),None).await {
        // Versão do OpenCode anterior à rota.
        Err(error) if error.status() == Some(404) => return Ok(Vec::new()),
        found => found?["data"].take(),
    };
    let budgets = info["budgets"].as_array().map(Vec::as_slice).unwrap_or_default();
    let budgets = if budgets.is_empty() { budgets } else {
        let models = client.call("GET",&format!("/api/model?{place}"),None).await?;
        let wanted = model_id(&model);
        let free = models["data"].as_array().into_iter().flatten().find(|one|model_id(one) == wanted).and_then(|one|one["cost"].as_array())
            .is_some_and(|costs|!costs.is_empty() && costs.iter().all(|cost|cost["input"].as_f64() == Some(0.0)));
        if free { &[] } else { budgets }
    };
    Ok(windows(&info["go"],budgets,&model))
}

fn windows(go:&Value,budgets:&[Value],model:&Value) -> Vec<Value> {
    let on_go = model["providerID"] == "opencode-go";
    let mut out:Vec<(&str,f64,&Value)> = [("5h","rolling"),("7d","weekly"),("30d","monthly")].into_iter().filter(|_|on_go).filter_map(|(label,name)|{
        let meter = &go[name];
        Some((label,if meter["limited"] == true { 100.0 } else { meter["percent"].as_f64()? },&meter["resetsAt"]))
    }).collect();
    // Um mês só na tela: vale o que está mais perto de parar o modelo.
    let month = budgets.iter().filter_map(|budget|Some(("30d",budget_used(budget,model,on_go)?,&budget["resetsAt"])))
        .chain(out.pop_if(|(label,..)|*label == "30d")).max_by(|a,b|a.1.total_cmp(&b.1));
    out.extend(month);
    out.into_iter().map(|(label,pct,at)|json!({"label":label,"pct":pct.clamp(0.0,100.0),"reset_ts":at.as_f64().map(|ms|ms / 1000.0)})).collect()
}

/// Quanto do limite de gasto o modelo já usou, em %; `None` quando o limite não é dele. O Go tem franquia própria e fica
/// fora do limite geral.
fn budget_used(budget:&Value,model:&Value,on_go:bool) -> Option<f64> {
    let spent = if budget["coverage"] == "all" { if on_go { return None; } budget["spent"].as_f64()? } else {
        let id = model["id"].as_str().or(model["modelID"].as_str())?;
        let entry = budget["models"].as_array()?.iter().find(|one|one["providerID"] == model["providerID"] && one["modelID"] == id)?;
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
                "/api/model" => json!([{"providerID":"opencode","id":"astra","cost":[{"input":3.0}]},{"providerID":"opencode","id":"free","cost":[{"input":0.0}]}]),
                "/api/experimental/usage/limits" => match &info {
                    Ok(info) => info.clone(),
                    Err(status) => return Err(CallError::Refused { status:*status,tag:String::new(),message:String::new() }),
                },
                other => panic!("{other}"),
            }}))
        });
        (client,asked)
    }

    async fn shown(model:Value,info:Value) -> Vec<(String,f64)> {
        let (client,_) = service(model,Ok(info));
        read(&client,"ses_a",Path::new("/w")).await.unwrap().iter().map(|one|{
            assert_eq!(one["reset_ts"],RESET / 1000.0);
            (one["label"].as_str().unwrap().to_owned(),one["pct"].as_f64().unwrap())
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
    async fn another_provider_never_asks_the_console_and_an_older_opencode_has_no_limits() {
        let (client,asked) = service(json!({"providerID":"venice","id":"x"}),Err(500));
        assert!(read(&client,"ses_a",Path::new("/w")).await.unwrap().is_empty());
        assert!(!asked.lock().unwrap().iter().any(|path|path.contains("usage")));
        let model = json!({"providerID":"opencode","id":"astra"});
        for info in [Err(404),Ok(Value::Null)] { assert!(read(&service(model.clone(),info).0,"ses_a",Path::new("/w")).await.unwrap().is_empty()); }
        assert_eq!(read(&service(model,Err(503)).0,"ses_a",Path::new("/w")).await.unwrap_err().status(),Some(503));
    }
}
