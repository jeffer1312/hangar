//! Provedor do widget "GitHub Trending · Top 5" (#837): dado público, sem autenticação, TTL de 45 min.
use chrono::{Duration as ChronoDuration, Utc};
use hangar_api::central::{ListItem, WidgetBlock, WidgetSnapshot, WidgetStatus, WidgetTone};
use regex::Regex;
use serde::Deserialize;
use std::sync::LazyLock;
use std::time::Duration;

pub const ID: &str = "github-trending";
pub const TTL_SECS: u64 = 45 * 60;
const HTTP_TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Debug, PartialEq, Eq)]
struct TrendingRepo {
    full_name: String,
    description: Option<String>,
    language: Option<String>,
    stars_gained: Option<String>,
    total_stars: Option<String>,
    url: String,
}

pub async fn fetch(http: &reqwest::Client, since: &str) -> WidgetSnapshot {
    let since = if since == "weekly" { "weekly" } else { "daily" };
    let now = Utc::now().timestamp();
    let repos = match fetch_trending_html(http, since).await {
        Ok(list) if !list.is_empty() => Ok(list),
        _ => fetch_search_fallback(http, since).await,
    };

    match repos {
        Ok(list) if list.is_empty() => WidgetSnapshot {
            id: ID.to_owned(),
            title: "GitHub Trending".to_owned(),
            source: "github".to_owned(),
            plugin: false,
            status: WidgetStatus::Ready,
            message: None,
            fetched_at: Some(now),
            ttl_secs: TTL_SECS,
            stale: false,
            blocks: vec![WidgetBlock::Notice {
                text: "Nenhum repositório em alta retornado agora.".to_owned(),
                tone: WidgetTone::Neutral,
            }],
        },
        Ok(list) => {
            let items = list
                .into_iter()
                .take(5)
                .map(|r| ListItem {
                    title: r.full_name,
                    subtitle: r.description,
                    badge: r.stars_gained.or(r.total_stars),
                    meta: r.language,
                    url: Some(r.url),
                    tone: WidgetTone::Accent,
                })
                .collect();
            WidgetSnapshot {
                id: ID.to_owned(),
                title: "GitHub Trending".to_owned(),
                source: "github".to_owned(),
                plugin: false,
                status: WidgetStatus::Ready,
                message: None,
                fetched_at: Some(now),
                ttl_secs: TTL_SECS,
                stale: false,
                blocks: vec![WidgetBlock::List { items }],
            }
        }
        Err(err) => WidgetSnapshot {
            id: ID.to_owned(),
            title: "GitHub Trending".to_owned(),
            source: "github".to_owned(),
            plugin: false,
            status: WidgetStatus::Error,
            message: Some(err),
            fetched_at: Some(now),
            ttl_secs: 180,
            stale: false,
            blocks: Vec::new(),
        },
    }
}

async fn read_bounded_body(mut resp: reqwest::Response, max_bytes: usize) -> Result<Vec<u8>, String> {
    let mut buf = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| format!("falha ao ler resposta: {e}"))? {
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            return Err("resposta remota acima do limite esperado".to_owned());
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

async fn fetch_trending_html(http: &reqwest::Client, since: &str) -> Result<Vec<TrendingRepo>, String> {
    let url = format!("https://github.com/trending?since={since}");
    let resp = http
        .get(&url)
        .header("User-Agent", "Hangar-Central/1.0")
        .header("Accept", "text/html")
        .timeout(HTTP_TIMEOUT)
        .send()
        .await
        .map_err(|e| format!("falha ao consultar GitHub Trending: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("GitHub Trending respondeu HTTP {}", resp.status().as_u16()));
    }
    let bytes = read_bounded_body(resp, 2 * 1024 * 1024).await?;
    let html = String::from_utf8_lossy(&bytes);
    Ok(parse_trending_html(&html, since))
}

#[derive(Deserialize)]
struct SearchResponse {
    #[serde(default)]
    items: Vec<SearchItem>,
}

#[derive(Deserialize)]
struct SearchItem {
    full_name: String,
    description: Option<String>,
    language: Option<String>,
    stargazers_count: u64,
    html_url: String,
}

async fn fetch_search_fallback(http: &reqwest::Client, since: &str) -> Result<Vec<TrendingRepo>, String> {
    let days = if since == "weekly" { 7 } else { 2 };
    let cutoff = (Utc::now() - ChronoDuration::days(days)).format("%Y-%m-%d");
    let url = format!(
        "https://api.github.com/search/repositories?q=created:>{cutoff}&sort=stars&order=desc&per_page=5"
    );
    let resp = http
        .get(&url)
        .header("User-Agent", "Hangar-Central/1.0")
        .header("Accept", "application/vnd.github+json")
        .timeout(HTTP_TIMEOUT)
        .send()
        .await
        .map_err(|e| format!("falha ao consultar GitHub: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("GitHub respondeu HTTP {}", resp.status().as_u16()));
    }
    let bytes = read_bounded_body(resp, 512 * 1024).await?;
    let parsed: SearchResponse =
        serde_json::from_slice(&bytes).map_err(|e| format!("resposta inválida do GitHub: {e}"))?;
    Ok(parsed
        .items
        .into_iter()
        .take(5)
        .map(|item| TrendingRepo {
            full_name: item.full_name,
            description: item.description.map(|s| truncate_chars(&s, 96)),
            language: item.language,
            stars_gained: None,
            total_stars: Some(format!("★ {}", format_stars(item.stargazers_count))),
            url: item.html_url,
        })
        .collect())
}

fn parse_trending_html(html: &str, since: &str) -> Vec<TrendingRepo> {
    static ARTICLE_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?s)<article[^>]*class="[^"]*Box-row[^"]*"[^>]*>(.*?)</article>"#).unwrap());
    static H2_HREF_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?s)<h2[^>]*>.*?<a[^>]*href="/([^/"?#]+/[^/"?#]+)"[^>]*>"#).unwrap());
    static DESC_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?s)<p[^>]*>(.*?)</p>"#).unwrap());
    static LANG_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?s)itemprop="programmingLanguage"[^>]*>(.*?)</span>"#).unwrap());
    static GAINED_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?i)([\d,]+)\s+stars\s+(today|this week)"#).unwrap());
    static TAG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<[^>]+>").unwrap());

    let suffix = if since == "weekly" { "sem" } else { "hoje" };
    let mut out = Vec::new();
    for cap in ARTICLE_RE.captures_iter(html) {
        let block = &cap[1];
        let Some(href) = H2_HREF_RE.captures(block).map(|c| c[1].trim().to_owned()) else {
            continue;
        };
        let description = DESC_RE.captures(block).map(|c| {
            let clean = decode_entities(&TAG_RE.replace_all(&c[1], ""));
            truncate_chars(&collapse_ws(&clean), 96)
        }).filter(|s| !s.is_empty());
        let language = LANG_RE.captures(block).map(|c| {
            collapse_ws(&decode_entities(&TAG_RE.replace_all(&c[1], "")))
        }).filter(|s| !s.is_empty());
        let stars_gained = GAINED_RE.captures(block).map(|c| {
            let num: u64 = c[1].replace(',', "").parse().unwrap_or(0);
            format!("+{} {suffix}", format_stars(num))
        });
        let url = format!("https://github.com/{href}");
        out.push(TrendingRepo {
            full_name: href,
            description,
            language,
            stars_gained,
            total_stars: None,
            url,
        });
        if out.len() >= 5 {
            break;
        }
    }
    out
}

fn collapse_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn decode_entities(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_owned()
    } else {
        let cut: String = s.chars().take(max.saturating_sub(1)).collect();
        format!("{}…", cut.trim_end())
    }
}

fn format_stars(n: u64) -> String {
    if n >= 1_000 {
        format!("{:.1}k", n as f64 / 1_000.)
    } else {
        n.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_github_trending_articles() {
        let html = r#"
        <article class="Box-row">
          <h2 class="h3 lh-condensed"><a href="/acme/turbo-hud">acme / turbo-hud</a></h2>
          <p class="col-9">Fast &amp; clean terminal dashboard for teams.</p>
          <span itemprop="programmingLanguage">Rust</span>
          <span class="d-inline-block float-sm-right">1,420 stars today</span>
        </article>
        <article class="Box-row">
          <h2 class="h3 lh-condensed"><a href="/open/mini-db">open / mini-db</a></h2>
          <span itemprop="programmingLanguage">Go</span>
          <span>380 stars today</span>
        </article>
        "#;
        let repos = parse_trending_html(html, "daily");
        assert_eq!(repos.len(), 2);
        assert_eq!(repos[0].full_name, "acme/turbo-hud");
        assert_eq!(repos[0].description.as_deref(), Some("Fast & clean terminal dashboard for teams."));
        assert_eq!(repos[0].language.as_deref(), Some("Rust"));
        assert_eq!(repos[0].stars_gained.as_deref(), Some("+1.4k hoje"));
        assert_eq!(repos[1].stars_gained.as_deref(), Some("+380 hoje"));
    }
}
