/// Texto de conversa escapado, com links HTTP(S) seguros e sem pontuação externa.
pub(crate) fn text_html(text: &str) -> String {
    render(text, escape, anchor, true)
}

pub(crate) fn text_markdown(text: &str) -> String {
    render(text, markdown_literal, |label, url, out| {
        out.push('[');
        markdown_literal(label, out);
        out.push_str("](<");
        out.push_str(&url.replace('&', "&amp;").replace('>', "%3E").replace('<', "%3C"));
        out.push_str(">)");
    }, false)
}

fn markdown_literal(text: &str, out: &mut String) {
    for ch in text.chars() {
        if ch == '\n' { out.push_str("  \n"); }
        else if ch == ' ' { out.push_str("&#32;"); }
        else {
            if ch.is_ascii_punctuation() { out.push('\\'); }
            out.push(ch);
        }
    }
}

fn render(text: &str, literal: fn(&str, &mut String), link: fn(&str, &str, &mut String), html_code: bool) -> String {
    let mut html = String::with_capacity(text.len());
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        if let Some(code) = rest.strip_prefix('`')
            && let Some(end) = code.find('`') {
            if html_code {
                html.push_str("<code>");
                literal(&code[..end], &mut html);
                html.push_str("</code>");
            } else {
                literal(&rest[..end + 2], &mut html);
            }
            at += end + 2;
            continue;
        }
        if let Some(label) = rest.strip_prefix('[')
            && let Some(close) = label.find("](")
            && !label[..close].contains(['\n', ']']) {
            let destination = &label[close + 2..];
            if let Some((url, used)) = markdown_target(destination) {
                link(&label[..close], url, &mut html);
                at += 1 + close + 2 + used;
                continue;
            }
        }
        let boundary = at == 0 || text[..at].chars().next_back().is_some_and(|c| !c.is_alphanumeric() && !matches!(c, '_' | '+' | '.' | '-' | ':' | '/'));
        let mut end = if boundary { url_len(rest) } else { 0 };
        for marker in ["**", "*"] {
            if end > 0 && rest[..end].ends_with(marker) && text[..at].matches(marker).count() % 2 == 1 {
                end -= marker.len();
                break;
            }
        }
        if end > 0 {
            link(&rest[..end], &rest[..end], &mut html);
            at += end;
        } else {
            let c = rest.chars().next().expect("o trecho ainda contém texto");
            literal(&rest[..c.len_utf8()], &mut html);
            at += c.len_utf8();
        }
    }
    html
}

/// Comprimento do endereço HTTP(S) no início do trecho; zero quando não há endereço.
pub(crate) fn url_len(text: &str) -> usize {
    let scheme = if text.get(..8).is_some_and(|s| s.eq_ignore_ascii_case("https://")) { 8 }
        else if text.get(..7).is_some_and(|s| s.eq_ignore_ascii_case("http://")) { 7 }
        else { return 0; };
    let token = text.split(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '`' | '“' | '”' | '‘' | '’')).next().unwrap_or("");
    let mut excess = [0i64; 3];
    for byte in token.bytes() {
        match byte {
            b'(' => excess[0] -= 1,
            b')' => excess[0] += 1,
            b'[' => excess[1] -= 1,
            b']' => excess[1] += 1,
            b'{' => excess[2] -= 1,
            b'}' => excess[2] += 1,
            _ => {}
        }
    }
    let end = token.trim_end_matches(|c| {
        let index = match c {
            ')' => 0, ']' => 1, '}' => 2,
            _ => return matches!(c, '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '…'),
        };
        excess[index] -= 1;
        excess[index] >= 0
    }).len();
    let authority = text[scheme..end.max(scheme)].split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() { 0 } else { end }
}

fn markdown_target(text: &str) -> Option<(&str, usize)> {
    if let Some(inner) = text.strip_prefix('<') {
        let (url, tail) = inner.split_once('>')?;
        return (!url.contains(char::is_whitespace) && url_len(url) > 0)
            .then_some((url, url.len() + 2 + link_suffix(tail)?));
    }
    let mut depth = 0;
    for (at, c) in text.char_indices() {
        match c {
            '(' => depth += 1,
            ')' if depth > 0 => depth -= 1,
            ')' | ' ' | '\t' if depth == 0 => {
                let url = &text[..at];
                return (url_len(url) > 0).then_some((url, at + link_suffix(&text[at..])?));
            }
            c if c.is_whitespace() => return None,
            _ => {}
        }
    }
    None
}

fn link_suffix(tail: &str) -> Option<usize> {
    let mut rest = tail.trim_start_matches([' ', '\t']);
    if rest.len() < tail.len() && !rest.starts_with(')') {
        let close = match rest.chars().next()? {
            c @ ('"' | '\'') => c,
            '(' => ')',
            _ => return None,
        };
        let (title, after) = rest[1..].split_once(close)?;
        if title.contains('\n') { return None; }
        rest = after.trim_start_matches([' ', '\t']);
    }
    rest.starts_with(')').then_some(tail.len() - rest.len() + 1)
}

fn anchor(label: &str, url: &str, html: &mut String) {
    html.push_str("<a href=\"");
    escape(url, html);
    html.push_str("\">");
    escape(label, html);
    html.push_str("</a>");
}

fn escape(text: &str, html: &mut String) {
    for c in text.chars() {
        match c {
            '&' => html.push_str("&amp;"),
            '<' => html.push_str("&lt;"),
            '>' => html.push_str("&gt;"),
            '"' => html.push_str("&quot;"),
            '\n' => html.push_str("<br>"),
            _ => html.push(c),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::text_html;

    fn hrefs(html: &str) -> Vec<&str> {
        html.split("<a href=\"").skip(1).map(|tail| tail.split('"').next().unwrap()).collect()
    }

    #[test]
    fn http_links_preserve_addresses_and_escape_external_text() {
        let html = text_html("Veja <https://example.test/a_(b)?x=1&y=2#part>.");
        assert_eq!(hrefs(&html), ["https://example.test/a_(b)?x=1&amp;y=2#part"]);
        assert!(html.contains("&lt;<a "));
        assert!(html.ends_with("</a>&gt;."));
        let url = "https://example.test/O'Reilly?x=1#fim";
        assert_eq!(hrefs(&text_html(&format!("'{url}', “{url}”."))), [url, url]);
    }

    #[test]
    fn http_links_keep_markdown_links_single_and_code_inert() {
        let html = text_html("[site](https://example.test/a_(b)?q=1#part) `https://example.test/code`");
        assert_eq!(hrefs(&html), ["https://example.test/a_(b)?q=1#part"]);
        assert!(html.contains(">site</a>"));
        assert!(html.contains("<code>https://example.test/code</code>"));
        assert_eq!(hrefs(&text_html("[site](https://example.test/?q=hello!)")), ["https://example.test/?q=hello!"]);
        assert_eq!(hrefs(&text_html("[site](https://example.test/a_(b_(c))?q=hello!#part)")), ["https://example.test/a_(b_(c))?q=hello!#part"]);
    }

    #[test]
    fn http_links_do_not_enable_other_protocols_or_nested_schemes() {
        assert!(hrefs(&text_html("javascript:alert(1) ftp://example.test javascript:https://example.test")).is_empty());
        assert!(hrefs(&text_html("Aprovar? http:// https://#fragment")).is_empty());
        let html = text_html("<img src=x onerror=alert(1)>");
        assert!(!html.contains("<img"));
        assert!(html.contains("&lt;img"));
    }

    #[test]
    fn http_links_exclude_phrase_emphasis_and_optional_titles() {
        let html = text_html("**Veja https://example.test/a?x=1#parte** e [guia](https://example.test/doc?q=1#fim \"Manual\")");
        assert_eq!(hrefs(&html), ["https://example.test/a?x=1#parte", "https://example.test/doc?q=1#fim"]);
        assert!(html.contains(">guia</a>"));
        assert_eq!(hrefs(&text_html("https://example.test/?q=*")), ["https://example.test/?q=*"]);
    }

    #[test]
    fn http_links_leave_external_punctuation_outside_the_anchor() {
        let html = text_html("(http://127.0.0.1:8765/a?x=1#part).");
        assert_eq!(hrefs(&html), ["http://127.0.0.1:8765/a?x=1#part"]);
        assert!(html.ends_with("</a>)."));
        assert_eq!(hrefs(&text_html("https://[::1]:8765/a")), ["https://[::1]:8765/a"]);
    }
}
