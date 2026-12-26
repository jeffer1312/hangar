//! Screencast com confirmação integral; captura sob demanda quando a página está parada ou falta compositor.
use super::{
    cdp::Cdp,
    input,
    ws::{Failure, Output, send},
};
use serde_json::{Value, json};
use std::{collections::HashSet, sync::Arc, time::Duration};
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
    main_frame_id: &Arc<Mutex<Option<String>>>,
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
    let mut in_retry = false;
    let mut dirty = false;
    let mut subframe_ids: HashSet<String> = HashSet::new();
    loop {
        let fallback = async {
            match fallback_at {
                Some(deadline) => tokio::time::sleep_until(deadline).await,
                None => std::future::pending().await,
            }
        };
        let event = tokio::select! {
            biased;
            event = cdp.event() => match event {
                Some(event) => event,
                None => return Err(Failure::connection("o navegador desta sessão fechou")),
            },
            () = activity.notified() => {
                // Só arma captura quando a página já assentou sem screencast; se já havia captura armada,
                // marca captura de cauda para não perder o fim de um clique/arrasto/digitação.
                let now = tokio::time::Instant::now();
                if fallback_at.is_none() {
                    fallback_at = Some(now + ACTIVITY_FALLBACK_AFTER);
                } else {
                    dirty = true;
                    if in_retry {
                        retry_wait = INITIAL_RETRY_WAIT;
                        fallback_at = Some(now + ACTIVITY_FALLBACK_AFTER);
                    }
                }
                continue;
            }
            () = fallback => {
                let trailing = std::mem::take(&mut dirty);
                if screenshot(cdp, output, view).await? {
                    in_retry = false;
                    retry_wait = INITIAL_RETRY_WAIT;
                    fallback_at = trailing.then(|| tokio::time::Instant::now() + ACTIVITY_FALLBACK_AFTER);
                } else {
                    in_retry = true;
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
                in_retry = false;
                dirty = false;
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
                if !frame_due(&mut last, tokio::time::Instant::now()) {
                    continue;
                }
                let size = view.size.clone();
                drop(view);
                send(output, json!({"t":"q","d":p["data"],"w":size.0,"h":size.1})).await?;
            }
            Some("Page.frameNavigated") => {
                if !input::truth(&p["frame"]["parentId"]) {
                    match p["frame"]["id"].as_str().filter(|s| !s.is_empty()) {
                        // O app nativo envia `"hangar-tab"` sintético na troca de aba: limpa o ID anterior para não
                        // descartar os eventos reais do Chromium da nova aba.
                        Some("hangar-tab") => {
                            *main_frame_id.lock().await = None;
                            subframe_ids.clear();
                        }
                        Some(fid) => {
                            *main_frame_id.lock().await = Some(fid.to_owned());
                            subframe_ids.clear();
                        }
                        None => {}
                    }
                    send(output, json!({"t":"url","url":p["frame"]["url"]})).await?;
                    let now = tokio::time::Instant::now();
                    if fallback_at.is_none() {
                        fallback_at = Some(now + ACTIVITY_FALLBACK_AFTER);
                    } else {
                        dirty = true;
                        if in_retry {
                            retry_wait = INITIAL_RETRY_WAIT;
                            fallback_at = Some(now + ACTIVITY_FALLBACK_AFTER);
                        }
                    }
                } else if let Some(fid) = p["frame"]["id"].as_str().filter(|s| !s.is_empty()) {
                    subframe_ids.insert(fid.to_owned());
                }
            }
            Some("Page.navigatedWithinDocument") => {
                let fid = p["frameId"].as_str();
                let main = main_frame_id.lock().await.clone();
                let is_main = match (main.as_deref(), fid) {
                    (Some(main), Some(id)) => main == id,
                    (None, Some(id)) => !subframe_ids.contains(id),
                    _ => true,
                };
                if is_main && let Some(url) = p["url"].as_str().filter(|s| !s.is_empty()) {
                    send(output, json!({"t":"url","url":url})).await?;
                    send(output, json!({"t":"nav","loading":false})).await?;
                    let now = tokio::time::Instant::now();
                    if fallback_at.is_none() {
                        fallback_at = Some(now + ACTIVITY_FALLBACK_AFTER);
                    } else {
                        dirty = true;
                        if in_retry {
                            retry_wait = INITIAL_RETRY_WAIT;
                            fallback_at = Some(now + ACTIVITY_FALLBACK_AFTER);
                        }
                    }
                }
            }
            Some("Page.frameStartedLoading") | Some("Page.frameStoppedLoading") => {
                let fid = p["frameId"].as_str();
                let main = main_frame_id.lock().await.clone();
                let is_main = match (main.as_deref(), fid) {
                    (Some(main), Some(id)) => main == id,
                    (None, Some(id)) => !subframe_ids.contains(id),
                    _ => true,
                };
                if is_main {
                    let loading = event["method"].as_str() == Some("Page.frameStartedLoading");
                    send(output, json!({"t":"nav","loading":loading})).await?;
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
/// No máximo doze quadros por segundo para o aparelho, contados do último que saiu: o descartado não reinicia a espera.
fn frame_due(last: &mut Option<tokio::time::Instant>, now: tokio::time::Instant) -> bool {
    let due = last.is_none_or(|last| now.duration_since(last) >= Duration::from_secs_f64(1.0 / 12.0));
    if due {
        *last = Some(now);
    }
    due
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

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn at_most_twelve_frames_leave_per_second() {
        let start = tokio::time::Instant::now();
        let mut last = None;
        let mut left = Vec::new();
        for at in [0, 60, 83, 84, 160, 168] {
            let wait = Duration::from_millis(at) - start.elapsed();
            tokio::time::advance(wait).await;
            if frame_due(&mut last, tokio::time::Instant::now()) { left.push(at); }
        }
        assert_eq!(left, [0, 84, 168]);
    }
}
