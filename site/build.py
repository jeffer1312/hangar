#!/usr/bin/env python3
"""Gera site/public/ (PT em /, EN em /en/) a partir de src/page.html + src/strings.py."""
import hashlib
import html
import json
import posixpath
import pathlib
import re
import shutil
import sys

SITE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(SITE / "src"))
import strings as S  # noqa: E402

ICONS = json.loads((SITE / "src" / "icons.json").read_text(encoding="utf-8"))
LUCIDE = json.loads((SITE / "src" / "lucide.json").read_text(encoding="utf-8"))
OS_ICONS = json.loads((SITE / "src" / "os-icons.json").read_text(encoding="utf-8"))
OS_ICON = {"linux": "linux", "windows": "windows", "macos": "apple", "android": "android", "iphone": "apple"}
HANGAR_ARCS = '<path d="M 34.18 138 A 76 76 0 1 1 165.82 138"></path><path d="M 49.59 116.38 A 53 53 0 1 1 150.41 116.38"></path><path d="M 70.16 103.14 A 30 30 0 1 1 129.84 103.14"></path>'
DOWNLOAD_ARROW = '<path d="M12 4v12"></path><path d="m7 11 5 5 5-5"></path><path d="M5 20h14"></path>'
GO_ARROW = '<path d="M5 12h14"></path><path d="m13 6 6 6-6 6"></path>'
OWN_ICONS = {
    "antigravity": '<svg aria-hidden="true" viewBox="0 0 24 24" fill="currentColor"><path d="M20.553 21.436C21.743 22.329 23.527 21.734 21.891 20.098C16.984 15.34 18.025 2.254 11.928 2.254C5.832 2.254 6.873 15.34 1.966 20.098C0.181 21.882 2.114 22.329 3.304 21.436C7.914 18.314 7.616 12.812 11.928 12.812C16.241 12.812 15.943 18.314 20.553 21.436Z"></path></svg>',
    "pi": '<svg viewBox="0 0 560 560" fill="currentColor" aria-hidden="true"><path d="M420 280H280V140H0V0H420V280Z"></path><path d="M560 560H420V280H560V560Z"></path><path d="M140 560H0V140H140V280H280V420H140V560Z"></path></svg>',
    "omp": '<svg viewBox="0 0 120 90" fill="currentColor" aria-hidden="true"><rect x="10" y="8" width="100" height="12" rx="2"></rect><rect x="25" y="20" width="12" height="62" rx="2"></rect><rect x="75" y="20" width="12" height="45" rx="2"></rect><rect x="71" y="55" width="20" height="16" rx="3"></rect></svg>',
}
esc = html.escape


def agent_icon(key):
    if key in OWN_ICONS:
        return OWN_ICONS[key]
    paths = "".join(p.replace("/>", "></path>") for p in ICONS[key])
    return f'<svg viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">{paths}</svg>'


def render_agents_lead(i):
    names = [f'<span class="ag"><span class="ag-i ag-{key}">{agent_icon(key)}</span>{name}</span>' for key, name in S.AGENTS]
    return ", ".join(names[:-1]) + S.T["agents_and"][i] + names[-1]


def render_flags():
    return "".join(f'<li class="ag-{key}" style="--i:{n}">{agent_icon(key)}<span>{name}</span></li>' for n, (key, name) in enumerate(S.AGENTS))


def lucide(name):
    return f'<svg class="ic" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">{LUCIDE[name]}</svg>'


def beta_chip(title):
    plain = title.removesuffix(" (Beta)")
    return esc(plain) + ('<span class="chip-beta">Beta</span>' if plain != title else "")


def render_news_month(i):
    month = ("dez", "Dec")[i]
    when = lambda day: f"{day} {month}" if i == 0 else f"{month} {day}"
    (day, _, *first), *rest = S.DECEMBER
    apple = f'<svg class="ic" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="{OS_ICONS[OS_ICON["iphone"]]}"></path></svg>'
    href = next(d[4] for d in S.DOWNLOADS if d[0] == "iphone")
    feat = (
        f'<li class="dec-feat"><span class="dec-tile">{apple}</span>'
        f'<span class="dec-date mono">{when(day)}</span><strong>{esc(first[i])}</strong>'
        f'<span class="dec-p">{esc(S.T["dec_feat_p"][i])}</span>'
        f'<a class="btn btn-sm dec-btn" href="{href}">{apple}{esc(S.T["cta_appstore"][i])}</a></li>'
    )
    return feat + "".join(
        f'<li class="dec-item" style="--i:{n + 1}"><span class="dec-tile">{lucide(icon)}</span><span class="dec-txt">'
        f'<span class="dec-date mono">{when(day)}</span><strong>{beta_chip(item[i])}</strong></span></li>'
        for n, (day, icon, *item) in enumerate(rest)
    )


def render_bench(i):
    rows = []
    for pt, en, unit, values in S.BENCH:
        top = max((v for v in values.values() if v is not None), default=0)
        bars = []
        for key, name in S.BENCH_APPS:
            v = values.get(key)
            width = f"{v / top * 100:.1f}%" if v is not None and top else "0%"
            label = f"{v:g} {unit}".replace(".", ",") if i == 0 and v is not None else (f"{v:g} {unit}" if v is not None else S.T["bn_todo"][i])
            bars.append(f'<li class="bar bar-{key}"><span class="bar-name">{name}</span><span class="bar-track"><span class="bar-fill" style="width:{width}"></span></span><span class="bar-val mono">{label}</span></li>')
        mine = values.get("hangar")
        reading = (f"{mine:g}".replace(".", ",") if i == 0 else f"{mine:g}") if mine is not None else ""
        rows.append(f'<div class="bench-row"><h4>{(pt, en)[i]}</h4><p class="reading"{f' data-count="{mine}"' if mine is not None else ""}><b>{reading}</b><span>{unit}</span></p><ol>{"".join(bars)}</ol></div>')
    return "\n".join(rows)


def lang_media(i, name):
    return media(("pt/" if S.LANGS[i] == "pt" else "") + name)


def render_news_cards(i):
    return "\n".join(
        '<article class="card">'
        f'<div class="card-text"><h3>{esc(title[i])}</h3><p>{esc(text[i])}</p></div>'
        f'<div class="card-media news-media"><video class="shot loop" src="{lang_media(i, key + ".mp4")}" poster="{lang_media(i, key + ".jpg")}" muted loop playsinline preload="metadata" aria-label="{esc(title[i])}"></video></div>'
        '</article>'
        for key, title, text in S.NEWS_CARDS
    )


def lang_switch(lang):
    pt = '<span aria-current="true">PT</span>' if lang == "pt" else '<a href="/" lang="pt-BR">PT</a>'
    en = '<span aria-current="true">EN</span>' if lang == "en" else '<a href="/en/" lang="en">EN</a>'
    return pt + "\n" + en


def render_small(i):
    out = []
    for n, f in enumerate(S.SMALL[S.LANGS[i]]):
        tag = "Beta" if "beta" in f["k"] else ("Pi · omp" if f["k"] == "pi · omp" else "")
        chip = f'<span class="chip-beta">{tag}</span>' if tag else ""
        out.append(
            f'<div class="feat{" feat-wide" if f.get("w") else ""}" style="--i:{n}"><span class="dec-tile">{lucide(f["i"])}</span>'
            f'<div><h3>{esc(f["t"])}{chip}</h3><p>{esc(f["d"])}</p></div></div>'
        )
    return "\n".join(out)


def render_downloads(i):
    out = []
    for platform, os_, arch, file_, href in S.DOWNLOADS:
        out.append(
            f'<a class="dl" data-platform="{platform}" href="{href}">'
            '<span class="dl-head">'
            f'<svg width="24" height="24" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="{OS_ICONS[OS_ICON[platform]]}"></path></svg>'
            '<span class="dl-info">'
            f'<span class="dl-name">{os_[i]}<span class="badge-mine" hidden>{S.T["your_os"][i]}</span>{f"""<span class="chip-new">{S.T["new_badge"][i]}</span>""" if platform == "iphone" else ""}</span>'
            f'<span class="dl-arch">{arch[i]}</span>'
            '</span></span>'
            '<span class="dl-foot">'
            f'<span class="dl-file mono">{file_[i]}</span>'
            f'<svg class="dl-arrow" width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">{GO_ARROW if href.startswith(("#", "https://apps.apple.com/")) else DOWNLOAD_ARROW}</svg>'
            '</span></a>'
        )
    return "\n".join(out)


def asset_name(name):
    # nome com o hash do conteúdo: o navegador guarda /assets/* por horas e serviria o CSS velho com o HTML novo
    path = SITE / "src" / name
    stem, ext = name.rsplit(".", 1)
    return f"{stem}.{hashlib.sha256(path.read_bytes()).hexdigest()[:10]}.{ext}"


def media(name):
    return f"/assets/media/{name}"


def two_tone(text):
    m = re.match(r"(.+?[.?])\s+(.+)", text)
    return f'<span class="lead-in">{m[1]}</span> {m[2]}' if m else text


def render_faq(i):
    return "\n".join(
        f'<details class="faq-item"><summary>{esc(f["q"][i])}</summary><p>{esc(f["a"][i])}</p></details>'
        for f in S.FAQ
    )


def render_approve(i):
    t = {k: esc(v[i]) for k, v in S.T.items() if k.startswith("ap_")}
    option = lambda n, cls: (
        f'<div class="ap-opt{cls}"><i class="ap-radio"></i><span><strong>{t[f"ap_o{n}"]}</strong><span>{t[f"ap_o{n}d"]}</span></span></div>'
    )
    return (
        '<div class="approve" aria-hidden="true">'
        f'<div class="ap-head"><span class="ap-avatar ag-claude">{agent_icon("claude")}</span>'
        f'<span class="ap-who"><strong>billing-totals</strong><span><em>{t["ap_state"]}</em> · acme-api</span></span></div>'
        f'<div class="ap-needs"><span class="ap-q-ic">?</span>{t["ap_needs"]}<span class="ap-badge">{t["ap_badge"]}</span></div>'
        f'<span class="ap-chip">{t["ap_chip"]}</span>'
        f'<p class="ap-q">{t["ap_q"]}</p>'
        f'{option(1, " ap-pick")}{option(2, "")}'
        '</div>'
    )


def render_showcase(i):
    tabs = []
    for k, c in enumerate(S.CLIPS):
        tabs.append(
            f'<button type="button" role="tab" class="sc-tab" aria-selected="{"true" if k == 0 else "false"}" tabindex="{0 if k == 0 else -1}" aria-controls="sc-video" '
            f'data-src="{media(c["video"][i])}" data-poster="{media(c["poster"][i])}" data-caption="{esc(c["caption"][i])}" data-alt="{esc(c["alt"][i])}">'
            f'{esc(c["tab"][i])}'
            '<span class="sc-track" aria-hidden="true"><span class="sc-bar"></span></span></button>'
        )
    first = S.CLIPS[0]
    return (
        '<div class="showcase" data-showcase>'
        '<div class="sc-stage">'
        f'<div class="sc-window"><div class="sc-frame"><video id="sc-video" class="sc-video" muted playsinline preload="auto" poster="{media(first["poster"][i])}" src="{media(first["video"][i])}" aria-label="{esc(first["alt"][i])}"></video></div></div>'
        f'{render_approve(i)}</div>'
        f'<div class="sc-tabs" role="tablist" aria-label="{S.T["sc_tabs"][i]}">{"".join(tabs)}</div>'
        f'<p class="sc-caption" aria-live="polite">{esc(first["caption"][i])}</p></div>'
    )


def render_page(i):
    lang = S.LANGS[i]
    page = (SITE / "src" / "page.html").read_text(encoding="utf-8")
    clip = {c["key"]: c for c in S.CLIPS}
    extra = {
        "canonical": S.BASE_URL + ("/" if lang == "pt" else "/en/"),
        "og_image": S.BASE_URL + media(f"og-card-{lang}-v3.png"),
        "h1_plain": S.T["h1"][i],
        "APPSTORE_URL": next(d[4] for d in S.DOWNLOADS if d[0] == "iphone"),
        **{f"LUCIDE:{name}": lucide(name) for name in LUCIDE},
        "APK_URL": next(d[4] for d in S.DOWNLOADS if d[0] == "android"),
        "APPLE_PATH": OS_ICONS[OS_ICON["iphone"]],
        **{k: two_tone(S.T[k][i]) for k in ("f_h2", "p_h2", "b_h", "m_h2", "t_h2", "n_h2")},
        "lang_switch": lang_switch(lang),
        "SMALL": render_small(i),
        "DOWNLOADS": render_downloads(i),
        "HANGAR_ARCS": HANGAR_ARCS,
        "CSS_URL": f"/assets/{asset_name('site.css')}",
        "JS_URL": f"/assets/{asset_name('site.js')}",
        "SHOWCASE": render_showcase(i),
        "FAQ": render_faq(i),
        "AGENTS_LEAD": render_agents_lead(i),
        "FLAGS": render_flags(),
        "NEWS_MONTH": render_news_month(i),
        "BENCH": render_bench(i),
        "NEWS_CARDS": render_news_cards(i),
        "VIDEO_wa": lang_media(i, "news-whatsapp.mp4"), "POSTER_wa": lang_media(i, "news-whatsapp.jpg"),
        "COMPAT": "".join(f'<li class="ag-{key}" style="--i:{n}">{agent_icon(key)}<span>{name}</span><small>{S.T["compat_sub"][i]}</small></li>' for n, (key, name) in enumerate(S.AGENTS)),
        "VIDEO_orq": media(clip["orq"]["video"][i]), "POSTER_orq": media(clip["orq"]["poster"][i]),
        "VIDEO_pair": media(clip["pair"]["video"][i]), "POSTER_pair": media(clip["pair"]["poster"][i]),
    }
    for k, paths in ICONS.items():
        extra[f"ICON_{k}"] = "".join(p.replace("/>", "></path>") for p in paths)
    for key, value in {**{k: v[i] for k, v in S.T.items()}, **extra}.items():
        page = page.replace(f"«{key}»", value)
    left = sorted(set(re.findall(r"«[^»]*»", page)))
    if left:
        raise SystemExit(f"marcador sem texto em {lang}: {left}")
    return page


DOC = SITE.parent / "docs" / "telemetria.md"
REPO_BLOB = "https://github.com/jeffer1312/hangar/blob/main/"
TELEMETRY_PATH = ("/telemetria", "/en/telemetry")


def doc_link(url):
    if url.startswith(("http://", "https://", "#", "mailto:")):
        return url
    path = posixpath.normpath("docs/" + url)
    if url.startswith("/") or path.startswith(".."):
        raise SystemExit(f"link fora do repositório no doc: {url}")
    return REPO_BLOB + path


def inline(text):
    keep = []

    def stash(fragment):
        keep.append(fragment)
        return f"\x00{len(keep) - 1}\x00"

    text = re.sub(r"`([^`]+)`", lambda m: stash(f"<code>{esc(m[1])}</code>"), text)
    if "![" in text or re.search(r"(?<!\w)_[^_\s][^_]*_(?!\w)", text):
        raise SystemExit(f"imagem ou ênfase sem suporte no build do site: {text}")
    text = re.sub(r"\[([^\]]+)\]\(([^)\s]+)\)", lambda m: stash(f'<a href="{esc(doc_link(m[2]))}">{esc(m[1])}</a>'), text)
    if re.search(r"\]\(|\]\[", text):
        raise SystemExit(f"link sem suporte no build do site: {text}")
    text = re.sub(r"\*\*(.+?)\*\*", r"<strong>\1</strong>", esc(text))
    if "*" in text:
        raise SystemExit(f"ênfase sem suporte no build do site: {text}")
    while "\x00" in text:
        text = re.sub(r"\x00(\d+)\x00", lambda m: keep[int(m[1])], text)
    return text


def slug(title, seen):
    base = re.sub(r"[^\w\- ]", "", title.replace("`", "").lower()).replace(" ", "-")
    ident, n = base, 0
    while ident in seen:
        n += 1
        ident = f"{base}-{n}"
    seen.add(ident)
    return ident


def table_row(line):
    # como no GitHub, \| é uma barra dentro da célula, mesmo dentro de código
    return [c.strip().replace("\\|", "|") for c in re.split(r"(?<!\\)\|", line.strip().strip("|"))]


UNSUPPORTED = r"```|~~~|#|-{3,}\s*$|\d+[.)] |>|\s|[*+] |<"


def markdown_html(text):
    """Só o Markdown que o docs/telemetria.md usa; o resto para o build em vez de sair cru na página."""
    out, toc, seen = [], [], set()
    for block in re.split(r"\n\s*\n", text.strip()):
        lines = block.split("\n")
        first = lines[0]
        if m := re.match(r"(#{1,4}) (.+)$", first):
            if len(lines) > 1:
                raise SystemExit(f"título com texto colado: {first}")
            level, title = len(m[1]), m[2].strip()
            ident = slug(title, seen)
            if level <= 3:
                toc.append((level, ident, inline(title)))
            out.append(f'<h{level} id="{ident}">{inline(title)}</h{level}>')
        elif first.startswith("|"):
            head, rule, *rows = [table_row(line) for line in lines]
            if len(rule) != len(head) or not all(re.fullmatch(r":?-+:?", c) for c in rule) or any(len(r) != len(head) for r in rows):
                raise SystemExit(f"tabela fora do formato: {first}")
            th = "".join(f"<th>{inline(c)}</th>" for c in head)
            body = "".join("<tr>" + "".join(f"<td>{inline(c)}</td>" for c in r) + "</tr>" for r in rows)
            out.append(f'<div class="tw"><table><thead><tr>{th}</tr></thead><tbody>{body}</tbody></table></div>')
        elif first.startswith("- "):
            items = []
            for line in lines:
                if line.startswith("- "):
                    items.append(line[2:])
                elif line.startswith("  ") and items and not line.lstrip().startswith(("- ", "|")):
                    items[-1] += " " + line.strip()
                else:
                    raise SystemExit(f"lista fora do formato: {line}")
            out.append("<ul>" + "".join(f"<li>{inline(i)}</li>" for i in items) + "</ul>")
        elif re.match(UNSUPPORTED, first) or any(re.match(UNSUPPORTED + r"|[-|] ", line) for line in lines[1:]):
            raise SystemExit(f"Markdown sem suporte no build do site: {first}")
        else:
            out.append(f"<p>{inline(' '.join(line.strip() for line in lines))}</p>")
    return "\n".join(out), toc


def render_toc(toc):
    if not toc:
        return ""
    if toc[0][0] != 2:
        raise SystemExit("o índice precisa começar num título ##")
    html_, sub = [], False
    for level, ident, title in toc:
        if level == 2:
            html_.append("</ul></li>" if sub else ("</li>" if html_ else ""))
            html_.append(f'<li><a href="#{ident}">{title}</a>')
            sub = False
        else:
            html_.append(("" if sub else "<ul>") + f'<li><a href="#{ident}">{title}</a></li>')
            sub = True
    html_.append("</ul></li>" if sub else "</li>")
    return "<ul>" + "".join(html_) + "</ul>"


def render_telemetry(i):
    lang = S.LANGS[i]
    doc = re.sub(r"\A# .*\n", "", DOC.read_text(encoding="utf-8"))
    content, toc = markdown_html(doc)
    switch = "\n".join(
        f'<span aria-current="true">{code}</span>' if k == i else f'<a href="{TELEMETRY_PATH[k]}" lang="{("pt-BR", "en")[k]}">{code}</a>'
        for k, code in enumerate(("PT", "EN"))
    )
    values = {
        **{k: v[i] for k, v in S.T.items() if k.startswith("tm_")},
        "lang": ("pt-BR", "en")[i],
        "canonical": S.BASE_URL + TELEMETRY_PATH[i],
        "home": "/" if lang == "pt" else "/en/",
        "privacy": "/privacidade" if lang == "pt" else "/privacy",
        "source": REPO_BLOB + "docs/telemetria.md",
        "lang_switch": switch,
    }
    page = (SITE / "src" / "telemetry.html").read_text(encoding="utf-8")
    for key, value in values.items():
        page = page.replace(f"«{key}»", value)
    # o texto do doc entra depois da conferência: um «…» nele não é marcador do modelo
    left = sorted(set(re.findall(r"«[^»]*»", page)) - {"«TOC»", "«CONTENT»"})
    if left:
        raise SystemExit(f"marcador sem texto na telemetria em {lang}: {left}")
    return page.replace("«TOC»", render_toc(toc)).replace("«CONTENT»", content)


def build(out: pathlib.Path) -> list[pathlib.Path]:
    if out.exists():
        shutil.rmtree(out)
    (out / "en").mkdir(parents=True)
    shutil.copytree(SITE / "media", out / "assets" / "media")
    for name in ("site.css", "site.js"):
        shutil.copy(SITE / "src" / name, out / "assets" / asset_name(name))
    for f in (SITE / "static").iterdir():
        shutil.copy(f, out / f.name)
    shutil.copy(SITE.parent / "assets" / "brand" / "sponsor.svg", out / "sponsor.svg")
    pages = []
    for i, lang in enumerate(S.LANGS):
        dest = out / ("index.html" if lang == "pt" else "en/index.html")
        dest.write_text(render_page(i), encoding="utf-8")
        pages.append(dest)
        dest = out / (TELEMETRY_PATH[i].lstrip("/") + ".html")
        dest.write_text(render_telemetry(i), encoding="utf-8")
        pages.append(dest)
    (out / "sitemap.xml").write_text(
        '<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">'
        + "".join(f"<url><loc>{S.BASE_URL}{p}</loc></url>" for p in ("/", "/en/", *TELEMETRY_PATH)) + "</urlset>\n",
        encoding="utf-8",
    )
    # referência local quebrada vira 404 no ar; o deploy.sh roda o build, então falha aqui
    missing = []
    for page in pages + [out / "privacidade.html", out / "privacy.html"]:
        for ref in re.findall(r'(?:src|href|poster|data-src|data-poster)="(/[^"#]*)"', page.read_text(encoding="utf-8")):
            target = out / ref.lstrip("/")
            if ref.endswith("/"):
                target = target / "index.html"
            # o Pages serve /telemetria a partir de telemetria.html
            if not target.exists() and not target.with_name(target.name + ".html").exists():
                missing.append(f"{page.relative_to(out).as_posix()}: {ref}")
    if missing:
        raise SystemExit("referência local sem arquivo:\n" + "\n".join(missing))
    return pages


if __name__ == "__main__":
    for p in build(SITE / "public"):
        print(p.relative_to(SITE))
