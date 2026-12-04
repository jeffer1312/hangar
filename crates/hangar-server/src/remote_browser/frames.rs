//! Screencast com confirmação integral; captura sob demanda quando a página está parada ou falta compositor.
use super::{
    cdp::Cdp,
    input,
    ws::{Failure, Output, send},
};
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};
use tokio::sync::{Mutex, Notify};

const FALLBACK_AFTER: Duration = Duration::from_millis(1500);
const ACTIVITY_FALLBACK_AFTER: Duration = Duration::from_millis(400);
const INITIAL_RETRY_WAIT: Duration = Duration::from_millis(400);
const MAX_RETRY_WAIT: Duration = Duration::from_secs(5);

pub(super) struct View {
    pub size: (Value, Value),
    pub width: i64,
    pub quality: i64,
}
pub(super) async fn run(
    cdp: &Cdp,
    output: &Output,
    view: &Arc<Mutex<View>>,
    activity: &Arc<Notify>,
) -> Result<(), Failure> {
    cdp.cmd("Page.enable", json!({}), Duration::from_secs(10))
        .await?;
    let (width, quality) = {
        let view = view.lock().await;
        (
            if view.width == 0 { 1400 } else { view.width },
            view.quality,
        )
    };
    cdp.cmd("Page.startScreencast", json!({
        "format": "jpeg", "quality": quality,
        "maxWidth": width, "maxHeight": width, "everyNthFrame": 5,
    }), Duration::from_secs(10)).await?;
    let mut last = None;
    let mut fallback_at = Some(tokio::time::Instant::now() + FALLBACK_AFTER);
    let mut retry_wait = INITIAL_RETRY_WAIT;
    loop {
        let fallback = async {
            match fallback_at {
                Some(deadline) => tokio::time::sleep_until(deadline).await,
                None => std::future::pending().await,
            }
        };
        let event = tokio::select! {
            biased;
            event = cdp.event() => event,
            () = activity.notified() => {
                // Só arma captura quando a página já assentou sem screencast: se o compositor estiver ativo,
                // o próprio `Page.screencastFrame` chega antes e cancela este prazo.
                if fallback_at.is_none() {
                    fallback_at = Some(tokio::time::Instant::now() + ACTIVITY_FALLBACK_AFTER);
                }
                continue;
            }
            () = fallback => {
                if screenshot(cdp, output, view).await? {
                    fallback_at = None;
                    retry_wait = INITIAL_RETRY_WAIT;
                } else {
                    fallback_at = Some(tokio::time::Instant::now() + retry_wait);
                    retry_wait = (retry_wait * 2).min(MAX_RETRY_WAIT);
                }
                continue;
            }
        };
        let p = &event["params"];
        match event["method"].as_str() {
            Some("Page.screencastFrame") => {
                fallback_at = Some(tokio::time::Instant::now() + FALLBACK_AFTER);
                retry_wait = INITIAL_RETRY_WAIT;
                cdp.send(
                    "Page.screencastFrameAck",
                    json!({"sessionId":p["sessionId"]}),
                );
                let mut view = view.lock().await;
                if input::truth(&p["metadata"]["deviceWidth"]) {
                    view.size.0 = super::value::integer(&p["metadata"]["deviceWidth"])?;
                }
                if input::truth(&p["metadata"]["deviceHeight"]) {
                    view.size.1 = super::value::integer(&p["metadata"]["deviceHeight"])?;
                }
                let now = tokio::time::Instant::now();
                if last.is_some_and(|last| {
                    now.duration_since(last) < Duration::from_secs_f64(1.0 / 12.0)
                }) {
                    continue;
                }
                last = Some(now);
                let size = view.size.clone();
                drop(view);
                send(output, json!({"t":"q","d":p["data"],"w":size.0,"h":size.1})).await?;
            }
            Some("Page.frameNavigated") => {
                if !input::truth(&p["frame"]["parentId"]) {
                    send(output, json!({"t":"url","url":p["frame"]["url"]})).await?;
                    if fallback_at.is_none() {
                        fallback_at = Some(tokio::time::Instant::now() + ACTIVITY_FALLBACK_AFTER);
                    }
                }
            }
            Some("Inspector.detached") => {
                return Err(Failure::connection(
                    if p["reason"] == "replaced_by_another_viewer" {
                        "a tela remota foi aberta em outro aparelho"
                    } else {
                        "o navegador desta sessão fechou"
                    },
                ));
            }
            _ => {}
        }
    }
}
async fn screenshot(cdp: &Cdp, output: &Output, view: &Arc<Mutex<View>>) -> Result<bool, Failure> {
    let quality = view.lock().await.quality.max(55);
    match cdp
        .cmd(
            "Page.captureScreenshot",
            json!({"format":"jpeg","quality":quality}),
            Duration::from_secs(20),
        )
        .await
    {
        Ok(result) => {
            if input::truth(&result["result"]["data"]) {
                let size = view.lock().await.size.clone();
                send(output,json!({"t":"q","d":result["result"]["data"],"w":size.0,"h":size.1,"lento":true})).await?;
                Ok(true)
            } else {
                Ok(false)
            }
        }
        Err(error) if error.transport_closed => {
            Err(Failure::connection("o navegador desta sessão fechou"))
        }
        Err(error) => {
            tracing::debug!(target:"hangar.navsock", "navsock: print falhou: {}", error.repr);
            Ok(false)
        }
    }
}
