"""Static HTML laid out by Umbruch and written by sealwax."""

import base64
import re
from concurrent.futures import ThreadPoolExecutor

import pytest

import sealwax

# A 1 by 2 RGBA image, opaque red above half-transparent blue.
PNG = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAACCAYAAACZgbYnAAAAEElEQVR4nGP4z8AARAz/GwAReQN+2g8YyAAAAABJRU5ErkJggg=="
IMAGE = f'<img style="display:block;width:40pt;height:40pt" src="data:image/png;base64,{PNG}">'
PAGE = "@page {size:100pt 100pt; margin:0} body {margin:0; background:white}"
COMPLETE = {"skipped": {}, "not_described": {}, "missing_glyphs": False}


def text(doc: sealwax.Document, page: int = 0) -> str:
    return "".join(g["text"] or "" for g in doc.glyphs(page))


def test_titles_links_and_bookmarks_survive_in_the_saved_pdf():
    html = """<html lang="fr"><title>Procès-verbal</title><meta name="author" content="Team">
        <style>h2 {break-before:page}</style>
        <h1>Résumé</h1><a href="#end">Go</a> <a href="https://example.org/">Web</a>
        <h2 id="end">Fin</h2></html>"""
    pdf, report = sealwax.html_to_pdf(html)
    doc = sealwax.Document.from_bytes(pdf)
    assert report == COMPLETE
    assert doc.page_count == 2
    assert doc.metadata()["info"]["Title"] == "Procès-verbal"
    assert doc.metadata()["info"]["Author"] == "Team"
    assert [(e["title"], e["page_number"]) for e in doc.outline()] == [("Résumé", 1), ("Fin", 2)]
    assert [(link["page_number"], link["uri"]) for link in doc.links(0)] == [
        (2, None),
        (None, "https://example.org/"),
    ]
    assert doc.search(0, "Résumé")
    assert text(doc, 1) == "Fin"


def test_a_table_keeps_its_rows_and_page_counters_across_page_breaks():
    rows = [f"ID{i:03}" for i in range(40)]
    html = "<table>" + "".join(f"<tr><td>{row}</td><td>Row</td></tr>" for row in rows) + "</table>"
    css = """
        @page {
            size: 250pt 300pt;
            margin: 25pt;
            @bottom-center { content: "Page " counter(page) "/" counter(pages) }
        }
        td { height: 18pt }
    """
    pdf, report = sealwax.html_to_pdf(html, css=css)
    assert report == COMPLETE
    doc = sealwax.Document.from_bytes(pdf)
    assert doc.page_count > 1
    pages = [text(doc, page) for page in range(doc.page_count)]
    assert re.findall(r"ID[0-9]{3}", "".join(pages)) == rows
    for number, page in enumerate(pages, start=1):
        assert page.count(f"Page {number}/{doc.page_count}") == 1


def test_document_references_do_not_load_files_or_create_unsafe_links(tmp_path):
    image = tmp_path / "local.png"
    image.write_bytes(base64.b64decode(PNG))
    css = tmp_path / "local.css"
    css.write_text("body {display:none}")
    html = f"""<link rel="stylesheet" href="{css}"><img src="{image}">
        <img src="{image.as_uri()}"><img src="https://example.invalid/picture.png">
        <script>document.write("injected")</script><a href="javascript:alert(1)">A</a>
        <a href="{image.as_uri()}">B</a>"""
    pdf, report = sealwax.html_to_pdf(html)
    doc = sealwax.Document.from_bytes(pdf)
    assert doc.images(0) == []
    assert doc.links(0) == []
    assert "".join(text(doc).split()) == "AB"
    assert report["not_described"]["unsupported link"] == 2
    assert report["not_described"]["external resource"] == 4


def rgb(pixels: bytes, width: int, x: int, y: int) -> tuple[int, ...]:
    offset = (y * width + x) * 4
    return tuple(pixels[offset : offset + 3])


def test_raster_placement_alpha_and_page_units():
    pdf, report = sealwax.html_to_pdf(IMAGE, css=PAGE)
    doc = sealwax.Document.from_bytes(pdf)
    assert report == COMPLETE
    assert len(doc.images(0)) == 1
    width, height, pixels = doc.render_rgba(0, 1)
    assert (width, height) == (100, 100)

    assert rgb(pixels, width, 8, 8) == (255, 0, 0)
    assert rgb(pixels, width, 8, 32) == (127, 127, 255)
    assert rgb(pixels, width, 55, 55) == (255, 255, 255)


def test_vector_shapes_gradient_and_clipping():
    pdf, report = sealwax.html_to_pdf(
        '<div style="width:40pt;height:20pt;overflow:hidden">'
        '<div style="width:40pt;height:40pt;background:linear-gradient(to right,red,blue)"></div>'
        '</div><svg width="40" height="40"><rect fill="lime" width="40" height="40"/></svg>',
        css=PAGE,
    )
    assert report == COMPLETE
    doc = sealwax.Document.from_bytes(pdf)
    assert doc.images(0) == []
    width, _, pixels = doc.render_rgba(0, 1)

    assert rgb(pixels, width, 8, 8)[0] > 180
    assert rgb(pixels, width, 32, 8)[2] > 180
    assert rgb(pixels, width, 8, 32) == (0, 255, 0)
    assert rgb(pixels, width, 36, 32) == (255, 255, 255)


@pytest.mark.parametrize("limit", ["max_unpacked_bytes", "max_image_pixels", "max_page_cost"])
def test_conversion_limits(limit):
    with pytest.raises(sealwax.PdfLimitError) as error:
        sealwax.html_to_pdf(IMAGE, css=PAGE, limits=sealwax.Limits(**{limit: 1}))
    assert error.value.limit == limit


def test_the_image_budget_applies_to_the_whole_page():
    with pytest.raises(sealwax.PdfLimitError) as error:
        sealwax.html_to_pdf(IMAGE * 2, css=PAGE, limits=sealwax.Limits(max_render_bytes=8))
    assert error.value.limit == "max_render_bytes"


def test_css_counts_as_utf8_and_the_timeout_applies():
    with pytest.raises(sealwax.PdfLimitError):
        sealwax.html_to_pdf("é", css="p{}", limits=sealwax.Limits(max_unpacked_bytes=4))
    with pytest.raises(sealwax.PdfTimeoutError):
        sealwax.html_to_pdf("<p>Hello</p>", limits=sealwax.Limits(timeout=1e-9))


def test_concurrent_calls_keep_their_own_styles():
    def render(hidden: str) -> str:
        pdf, _ = sealwax.html_to_pdf("<p>One</p><div>Two</div>", css=f"{hidden} {{display:none}}")
        return text(sealwax.Document.from_bytes(pdf))

    with ThreadPoolExecutor(max_workers=4) as pool:
        assert list(pool.map(render, ["p", "div"] * 4)) == ["Two", "One"] * 4


def test_omissions_are_reported_without_document_content():
    html = '<div style="background:radial-gradient(red, blue)">Private text \U0010ffff</div>'
    pdf, report = sealwax.html_to_pdf(html)
    assert report["missing_glyphs"] is True
    assert report["not_described"] == {"unsupported gradient": 1}
    assert "Private" not in str(report)
    assert text(sealwax.Document.from_bytes(pdf)).startswith("Private")


def test_process_isolation():
    pdf, report = sealwax.isolated(sealwax.html_to_pdf, "<p>Hello</p>", timeout=60)
    assert text(sealwax.Document.from_bytes(pdf)) == "Hello"
    assert report == COMPLETE
