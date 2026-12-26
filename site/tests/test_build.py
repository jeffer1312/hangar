import json
import pathlib
import re
import subprocess
import sys
import tempfile
import unittest

SITE = pathlib.Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SITE))
sys.path.insert(0, str(SITE / "src"))

import build  # noqa: E402
import strings  # noqa: E402

# home real, IP e host da tailnet; /home/dev/ e fixture.sintetico.ts.net são dado sintético
MACHINE = re.compile(r"/home/(?!dev/)[a-z]|/Users/[A-Za-z]|C:\\{1,2}Users\\|/tmp/claude-|(?<!fixture\.sintetico)\.ts\.net"
                     r"|100\.(6[4-9]|[7-9]\d|1[01]\d|12[0-7])\.\d+\.\d+")
LEFTOVER = re.compile(r"«[^»]*»|\{\{|<sc-(for|if)|<dc-import|<x-dc|<helmet|/_blob/|\bonClick=|\bref=")


class BuildTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.out = pathlib.Path(self.tmp.name)
        self.pages = build.build(self.out)

    def tearDown(self):
        self.tmp.cleanup()

    def test_writes_pt_and_en(self):
        self.assertEqual({p.relative_to(self.out).as_posix() for p in self.pages},
                         {"index.html", "en/index.html", "telemetria.html", "en/telemetry.html"})
        self.assertIn('<html lang="pt-BR"', (self.out / "index.html").read_text(encoding="utf-8"))
        self.assertIn('<html lang="en"', (self.out / "en/index.html").read_text(encoding="utf-8"))

    def test_no_template_syntax_left(self):
        for page in self.pages:
            m = LEFTOVER.search(page.read_text(encoding="utf-8"))
            self.assertIsNone(m, f"{page}: {m and m.group(0)}")

    def test_every_local_asset_exists(self):
        for page in self.pages:
            for ref in re.findall(r'(?:src|href|poster|data-src|data-poster)="(/[^"#]*)"', page.read_text(encoding="utf-8")):
                target = self.out / ref.lstrip("/")
                if ref.endswith("/"):
                    target = target / "index.html"
                self.assertTrue(target.exists() or target.with_name(target.name + ".html").exists(), f"{page}: {ref}")

    def test_css_and_js_have_hashed_names_covered_by_the_immutable_rule(self):
        headers = (self.out / "_headers").read_text(encoding="utf-8")
        for stem, kind in (("site", "css"), ("site", "js"), ("motion", "js")):
            for page in (self.out / "index.html", self.out / "en/index.html"):
                self.assertRegex(page.read_text(encoding="utf-8"), rf'"/assets/{stem}\.[0-9a-f]{{10}}\.{kind}"')
            self.assertFalse((self.out / "assets" / f"{stem}.{kind}").exists())
            self.assertRegex(headers, rf"/assets/{stem}\.\*\n\s+Cache-Control: [^\n]*immutable")

    def test_missing_address_gets_a_404_page(self):
        self.assertTrue((self.out / "404.html").exists())

    def test_hreflang_both_ways(self):
        for page in (self.out / "index.html", self.out / "en/index.html"):
            html = page.read_text(encoding="utf-8")
            self.assertIn('hreflang="pt-BR" href="https://hangar.dev.br/"', html)
            self.assertIn('hreflang="en" href="https://hangar.dev.br/en/"', html)
            self.assertIn('hreflang="x-default" href="https://hangar.dev.br/en/"', html)

    def test_seo_metadata_and_structured_data(self):
        for i, rel in enumerate(("index.html", "en/index.html")):
            html = (self.out / rel).read_text(encoding="utf-8")
            canonical = ("https://hangar.dev.br/", "https://hangar.dev.br/en/")[i]
            self.assertIn(f'<title>{strings.T["title"][i]}</title>', html)
            self.assertIn(f'<meta name="description" content="{strings.T["description"][i]}">', html)
            self.assertIn(f'<meta property="og:url" content="{canonical}">', html)
            self.assertIn('<meta property="og:type" content="website">', html)
            self.assertIn('<meta property="og:site_name" content="Hangar">', html)
            self.assertIn(f'<meta property="og:locale" content="{("pt_BR", "en_US")[i]}">', html)
            self.assertIn('<meta name="twitter:title"', html)
            self.assertIn('<meta name="robots" content="index, follow, max-image-preview:large, max-snippet:-1">', html)
            ld = json.loads(re.search(r'<script type="application/ld\+json">(.*?)</script>', html, re.S)[1])
            types = [item["@type"] for item in ld["@graph"]]
            self.assertIn("SoftwareApplication", types)
            self.assertIn("FAQPage", types)
            faq = next(item for item in ld["@graph"] if item["@type"] == "FAQPage")
            self.assertEqual(len(faq["mainEntity"]), len(strings.FAQ))
            app = next(item for item in ld["@graph"] if item["@type"] == "SoftwareApplication")
            self.assertEqual(app["offers"]["price"], "0")
            self.assertIn("Claude Code", app["description"])
        for rel in ("telemetria.html", "en/telemetry.html"):
            html = (self.out / rel).read_text(encoding="utf-8")
            self.assertIn('<meta property="og:url"', html)
            self.assertIn('<meta name="twitter:card" content="summary_large_image">', html)
            ld = json.loads(re.search(r'<script type="application/ld\+json">(.*?)</script>', html, re.S)[1])
            self.assertIn("WebPage", [item["@type"] for item in ld["@graph"]])

    def test_gratis_page_has_seo_metadata_and_item_list(self):
        html = (self.out / "gratis.html").read_text(encoding="utf-8")
        self.assertIn('<meta property="og:url" content="https://hangar.dev.br/gratis">', html)
        self.assertIn('<link rel="canonical" href="https://hangar.dev.br/gratis">', html)
        ld = json.loads(re.search(r'<script type="application/ld\+json">(.*?)</script>', html, re.S)[1])
        self.assertIn("ItemList", [item["@type"] for item in ld["@graph"]])
        sitemap = (self.out / "sitemap.xml").read_text(encoding="utf-8")
        self.assertIn("<loc>https://hangar.dev.br/gratis</loc>", sitemap)

    def test_same_structure_in_both_languages(self):
        def tags(p):
            return re.findall(r"<(section|article|video|button|a)\b", p)
        gratis = '<a href="/gratis">'
        pt, en = ((self.out / p).read_text(encoding="utf-8") for p in ("index.html", "en/index.html"))
        self.assertEqual(pt.count(gratis), 1)
        self.assertNotIn(gratis, en)
        self.assertEqual(tags(pt.replace(gratis, "")), tags(en))

    def test_every_string_has_both_languages(self):
        for key, pair in strings.T.items():
            self.assertEqual(len(pair), 2, key)
            self.assertTrue(pair[0] and pair[1], key)

    def test_no_machine_data_in_site_tree(self):
        # só o versionado: rascunho fora do git (.wrangler/, node_modules/) não publica nem reprova
        root = SITE.parent
        tracked = subprocess.run(["git", "ls-files", "site"], cwd=root, capture_output=True, text=True, check=True).stdout.splitlines()
        for f in (root / name for name in tracked):
            parts = set(f.relative_to(SITE).parts)
            if not f.is_file() or parts & {"_fonte", "public", "media", "out", "cfg"} or f.name == "test_build.py":
                continue
            if f.suffix in {".html", ".py", ".js", ".css", ".sh", ".json", ".md", ".mjs", ".txt"}:
                m = MACHINE.search(f.read_text(encoding="utf-8"))
                self.assertIsNone(m, f"{f}: {m and m.group(0)}")

    def test_telemetry_page_is_generated_from_the_doc(self):
        doc = (SITE.parent / "docs" / "telemetria.md").read_text(encoding="utf-8")
        headings = re.findall(r"^#{2,3} (.+)$", doc, re.M)
        self.assertIn("Servidores legados", headings)
        for rel in ("telemetria.html", "en/telemetry.html"):
            html = (self.out / rel).read_text(encoding="utf-8")
            for title in headings:
                self.assertRegex(html, rf'<h[23] id="[^"]+">{re.escape(build.esc(title))}</h[23]>', title)
            self.assertIn('id="servidores-legados"', html)
            self.assertIn("<td><code>app_visible_minutes</code></td>", html)
            self.assertIn('href="https://github.com/jeffer1312/hangar/blob/main/crates/hangar-telemetry/src/events.rs"', html)
            self.assertNotRegex(html, r'\*\*|\]\(|\|---|href="\.\./')
            self.assertIn('hreflang="pt-BR" href="https://hangar.dev.br/telemetria"', html)
            self.assertIn('hreflang="en" href="https://hangar.dev.br/en/telemetry"', html)

    def test_markdown_outside_the_supported_subset_stops_the_build(self):
        for text in ("```\nx\n```", "1. um", "> citação", "##### cinco", "####x", "####", "texto\n#### colado", "texto\n####colado", "---", "um *itálico*", "linha\n- lista colada", "- item\n  - aninhado",
                     "![imagem](https://example.org/a.png)", "um _itálico_", "| a | b |\n|---|\n| 1 | 2 |",
                     '[a](url "título")', "[a][ref]", "Passos:\n1. liga", "[x](../../README.md)", "[x](/crates/a.rs)"):
            with self.assertRaises(SystemExit, msg=text):
                build.markdown_html(text)

    def test_level_four_title_renders_outside_the_index(self):
        html, toc = build.markdown_html("## A\n\n#### Quatro")
        self.assertIn('<h4 id="quatro">Quatro</h4>', html)
        self.assertEqual([t[2] for t in toc], ["A"])

    def test_doc_text_with_guillemets_reaches_the_page(self):
        doc = "## A\n\nO campo «origem» sai assim."
        build.DOC, original = pathlib.Path(self.tmp.name) / "doc.md", build.DOC
        try:
            build.DOC.write_text(doc, encoding="utf-8")
            self.assertIn("O campo «origem» sai assim.", build.render_telemetry(0))
        finally:
            build.DOC = original

    def test_index_must_start_at_a_level_two_title(self):
        with self.assertRaises(SystemExit):
            build.render_toc(build.markdown_html("### começa em três")[1])
        self.assertEqual(build.render_toc([]), "")

    def test_repeated_titles_get_distinct_anchors(self):
        html, _ = build.markdown_html("## A\n\n## A-1\n\n## A")
        self.assertEqual(re.findall(r'id="([^"]+)"', html), ["a", "a-1", "a-2"])

    def test_telemetry_links_go_to_the_site_page(self):
        self.assertIn('href="/telemetria"', (self.out / "index.html").read_text(encoding="utf-8"))
        self.assertIn('href="/en/telemetry"', (self.out / "en/index.html").read_text(encoding="utf-8"))
        self.assertIn('href="/telemetria"', (self.out / "privacidade.html").read_text(encoding="utf-8"))
        self.assertIn('href="/en/telemetry"', (self.out / "privacy.html").read_text(encoding="utf-8"))
        for rel in ("index.html", "en/index.html", "privacidade.html", "privacy.html"):
            self.assertNotIn("docs/telemetria.md", (self.out / rel).read_text(encoding="utf-8"), rel)

    def test_every_agent_has_a_tile_and_a_place_in_the_shared_scenes(self):
        for page in ("index.html", "en/index.html"):
            html = (self.out / page).read_text(encoding="utf-8")
            scenes = dict(re.findall(r'<section[^>]* data-scene="([^"]+)"[^>]*>(.*?)</section>', html, re.S))
            for key, name in strings.AGENTS:
                self.assertEqual(html.count(f'data-tile="{key}"'), 1, f"{page}: {key}")
                self.assertIn(f"<strong>{name}</strong>", scenes["agents"])
                for scene in ("hero", "agents", "pain", "closing"):
                    self.assertEqual(scenes[scene].count(f'data-slot="{key}"'), 1, f"{page}: {key} em {scene}")

    def test_faq_has_every_question_in_its_page_language(self):
        for i, page in enumerate(("index.html", "en/index.html")):
            html = (self.out / page).read_text(encoding="utf-8")
            self.assertEqual(html.count('<details class="faq-item">'), len(strings.FAQ))
            for f in strings.FAQ:
                self.assertIn(build.esc(f["q"][i]), html)
                self.assertIn(build.esc(f["a"][i]), html)

    def test_pt_uses_pt_videos(self):
        pt = (self.out / "index.html").read_text(encoding="utf-8")
        en = (self.out / "en/index.html").read_text(encoding="utf-8")
        for name in ("agents.mp4", "orq.mp4", "pair.mp4", "phone-ask.webp"):
            self.assertIn(f'src="/assets/media/pt/{name}"', pt)
            self.assertIn(f'src="/assets/media/{name}"', en)
        self.assertNotIn("/assets/media/pt/", en)


if __name__ == "__main__":
    unittest.main()
