"""Documents built from nothing, as test fixtures are: pages, text, lines, rectangles, links,
fields, an outline, information and XMP, read back once saved."""

import pytest

import sealwax

XMP = (
    b'<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">'
    b'<rdf:Description rdf:about="" xmlns:pdfaid="http://www.aiim.org/pdfa/ns/id/" '
    b'pdfaid:part="2" pdfaid:conformance="B"/></rdf:RDF></x:xmpmeta>'
)


def lines_of_text(document, page_index=0):
    """Each line of text: its text, font, size, and its first glyph's origin, by baseline."""
    lines = {}
    for glyph in document.glyphs(page_index):
        lines.setdefault(round(glyph["origin"][1], 3), []).append(glyph)
    return [
        ("".join(g["text"] or "" for g in glyphs), glyphs[0]["font"], round(glyphs[0]["size"], 3),
         round(glyphs[0]["origin"][0], 3), y)
        for y, glyphs in sorted(lines.items(), reverse=True)
    ]


def test_a_document_built_reads_back_as_built():
    document = sealwax.Document.new()
    page = document.add_page(600, 800)
    assert document.add_page() == 1
    assert document.insert_text(page, (80, 100), "Example title", font="hebo", size=14) == 0
    assert document.insert_text(page, (80, 150), "Naïveté ✓\nsecond line") == 1
    document.draw_line(page, (50, 200), (250, 200), width=2)
    document.draw_rect(page, (50, 300, 250, 400))
    document.draw_rect(page, (300, 300, 400, 350), color=None, fill=(0.9, 0.9, 0.9))
    document.add_link(page, (80, 500, 200, 520), "https://example.org/")
    document.add_field("name", "text", page, (80, 600, 300, 620))
    document.set_outline([(1, "Chapter", 1), (2, "Section", 2), (1, "No page", None)])
    document.set_info({"Title": "Fixture", "Author": "Tests", "CreationDate": "D:20240131120000Z"})
    document.set_xmp(XMP)
    built = sealwax.Document.from_bytes(document.save())

    assert built.page_count == 2
    assert built.geometry()[1].media_box == (0.0, 0.0, 595.0, 842.0)
    # As PyMuPDF draws the same: baselines from the top, each line the font's height below.
    assert lines_of_text(built) == [
        ("Example title", "Helvetica-Bold", 14.0, 80.0, 700.0),
        ("Naïveté ?", "Helvetica", 11.0, 80.0, 650.0),
        ("second line", "Helvetica", 11.0, 80.0, 634.886),
    ]
    drawings = built.drawings(0)
    assert drawings["lines"] == [(50.0, 600.0, 250.0, 600.0)]
    assert (50.0, 400.0, 250.0, 500.0) in drawings["rectangles"]
    assert [(f["name"], f["kind"]) for f in built.fields()] == [("name", "text")]
    assert built.outline() == [
        {"level": 1, "title": "Chapter", "page_number": 1},
        {"level": 2, "title": "Section", "page_number": 2},
        {"level": 1, "title": "No page", "page_number": None},
    ]
    metadata = built.metadata()
    assert metadata["pdfa"] == "2B"
    assert metadata["info"] == {"Title": "Fixture", "Author": "Tests", "CreationDate": "D:20240131120000Z"}


@pytest.mark.parametrize("turns", [0, 1, 2, 3])
def test_positions_are_on_the_page_as_it_shows_and_text_reads_upright(turns):
    document = sealwax.Document.new()
    page = document.add_page(600, 800)
    # As PyMuPDF's set_cropbox: from the top-left corner of the media box, y down.
    document.set_crop_box(page, (50, 70, 550, 770))
    document.rotate_pages([(page, turns)])
    document.insert_text(page, (80, 100), "Upright", size=20)
    built = sealwax.Document.from_bytes(document.save())
    assert built.geometry()[0].crop_box == (50.0, 30.0, 550.0, 730.0)
    glyph = built.glyphs(0)[0]
    # The point shown at (80, 100), the baseline going right as the page shows.
    expected = {
        0: ((130.0, 630.0), (1.0, 0.0)),
        1: ((150.0, 110.0), (0.0, 1.0)),
        2: ((470.0, 130.0), (-1.0, 0.0)),
        3: ((450.0, 650.0), (0.0, -1.0)),
    }[turns]
    assert (round(glyph["origin"][0], 3), round(glyph["origin"][1], 3)) == expected[0]
    assert (round(glyph["direction"][0], 6) + 0.0, round(glyph["direction"][1], 6) + 0.0) == expected[1]


def test_a_page_given_a_user_unit_reads_it_back():
    document = sealwax.Document.new()
    page = document.add_page(300, 400)
    document.set_user_unit(page, 2)
    built = sealwax.Document.from_bytes(document.save())
    assert built.geometry()[0].user_unit == 2
    # Its boxes stay in units of its space.
    assert built.geometry()[0].media_box == (0.0, 0.0, 300.0, 400.0)
    for unit in (0, -1, float("nan")):
        with pytest.raises(ValueError):
            document.set_user_unit(page, unit)
    with pytest.raises(ValueError):
        document.set_user_unit(1, 2)


def test_what_cannot_be_built_is_refused():
    document = sealwax.Document.new()
    with pytest.raises(sealwax.PdfError):
        document.save()
    with pytest.raises(ValueError):
        document.add_page(0, 100)
    page = document.add_page()
    with pytest.raises(ValueError):
        document.insert_text(page, (10, 10), "x", font="Symbol")
    with pytest.raises(ValueError):
        document.insert_text(page, (10, 10), "x", color=(2, 0, 0))
    with pytest.raises(ValueError):
        document.draw_rect(page, (0, 0, 10, 10), color=None)
    with pytest.raises(ValueError):
        document.set_crop_box(page, (700, 900, 800, 1000))
    with pytest.raises(ValueError):
        document.set_outline([(2, "Too deep", 1)])
    with pytest.raises(ValueError):
        document.set_outline([(1, "Nowhere", 2)])
    with pytest.raises(ValueError):
        document.add_link(page, (10, 10, 10, 20), "https://example.org/")


def test_fields_of_every_kind_and_their_retouches_read_back():
    document = sealwax.Document.new()
    page = document.add_page(600, 800)
    document.add_field("country", "combobox", page, (80, 100, 300, 120),
                       choices=[("fr", "France"), "Other"], label="Country")
    document.add_field("sign", "signature", page, (80, 200, 300, 260))
    document.add_field("code", "text", page, (80, 300, 200, 320), max_length=5, label="Code")
    document.add_field("agree", "checkbox", page, (80, 400, 95, 415))
    document.rename_button_state("agree", b"99/99")
    document.set_field_label("code", "Postal code")
    assert document.remove_field_appearances("code") == 1
    fields = {f["name"]: f for f in sealwax.Document.from_bytes(document.save()).fields()}
    assert fields["country"]["kind"] == "combo_box"
    assert fields["country"]["choices"] == [("fr", "France"), "Other"]
    assert fields["country"]["label"] == "Country" and fields["country"]["value"] is None
    assert fields["sign"]["kind"] == "signature"
    assert fields["code"]["max_length"] == 5 and fields["code"]["label"] == "Postal code"
    assert fields["agree"]["button_states"] == [b"99/99", b"Off"]
    with pytest.raises(ValueError):
        document.add_field("list", "combobox", page, (80, 500, 300, 520))
    with pytest.raises(ValueError):
        document.add_field("box", "checkbox", page, (80, 500, 95, 515), max_length=3)
    with pytest.raises(ValueError):
        document.rename_button_state("code", b"On")
    with pytest.raises(ValueError):
        document.set_field_label("nobody", "x")


PAGE_LINES = [f"Ligne {number} du texte de la page" for number in range(1, 9)]


def watermarked(width, height, turns=0, crop=None):
    """A page shown 600 by 800 whatever its rotation and crop box: lines of text, and a watermark across them."""
    document = sealwax.Document.new()
    page = document.add_page(width, height)
    if crop:
        document.set_crop_box(page, crop)
    if turns:
        document.rotate_pages([(page, turns)])
    for number, line in enumerate(PAGE_LINES):
        document.insert_text(page, (150, 330 + 20 * number), line, size=14)
    replaced = document.insert_text(
        page, (300, 400), "Copie de travail", font="Helvetica-Bold", size=40, color=(0.33, 0.21, 0.54),
        angle=45, opacity=0.35, anchor="center",
    )
    assert replaced == 0
    return document


def test_a_watermark_is_turned_centred_and_painted_through_whatever_the_page():
    straight = watermarked(600, 800)
    turned = watermarked(800, 600, turns=1)
    cropped = watermarked(880, 680, turns=3, crop=(40, 40, 840, 640))
    width, height, pixels = straight.render_rgba(0, 1.0)
    assert (width, height) == (600, 800)
    # Violet and light where the watermark is alone on the white page; where it crosses a letter
    # of the page, the black shows through it and the pixel is dark.
    violet = [
        (i // 4 % width, i // 4 // width, pixels[i])
        for i in range(0, len(pixels), 4)
        if pixels[i + 2] > pixels[i + 1] + 20 and pixels[i + 1] > 150
    ]
    # Painted through: the violet (84 of red) at 35 % on white is 195, the shade most of it has.
    reds = [red for _, _, red in violet]
    assert 190 <= max(set(reds), key=reds.count) <= 200
    # Centred on (300, 400), along the diagonal that rises to the right.
    left = sum(1 for x, _, _ in violet if x < 300)
    assert abs(left - len(violet) / 2) < 0.06 * len(violet), (left, len(violet))
    assert all(abs((x - 300) + (y - 400)) < 60 for x, y, _ in violet)
    # The page turned, and turned with its crop box moved, shows the same image.
    for other in (turned, cropped):
        other_width, other_height, other_pixels = other.render_rgba(0, 1.0)
        assert (other_width, other_height) == (width, height)
        differing = sum(1 for i in range(0, len(pixels), 4) if abs(pixels[i] - other_pixels[i]) > 24)
        assert differing < 0.002 * width * height, differing
    # The lines of the page are read whole under the watermark, and the watermark after them.
    for document in (straight, turned, cropped):
        lines = [
            " ".join(word["text"] for word in line["words"])
            for block in document.text_blocks(0) for line in block["lines"]
        ]
        assert lines == [*PAGE_LINES, "Copie de travail"], lines
        assert [word["text"] for word in document.words(0)][-3:] == ["Copie", "de", "travail"]


def test_a_text_laid_as_it_cannot_be_is_refused():
    document = sealwax.Document.new()
    page = document.add_page(600, 800)
    before = document.save()
    for laid in (
        {"opacity": 1.5}, {"opacity": -0.1}, {"angle": float("nan")}, {"anchor": "middle"},
        {"anchor": "center", "font": "Times-Roman"}, {"anchor": "end", "font": "tibo"},
    ):
        with pytest.raises(ValueError):
            document.insert_text(page, (100, 100), "x", **laid)
    assert document.save() == before
    assert document.insert_text(page, (100, 100), "x", font="Times-Roman", angle=30, opacity=0.5) == 0


def test_the_size_of_a_fields_text_is_set_read_back_and_refused_for_what_takes_none():
    document = sealwax.Document.new()
    page = document.add_page(600, 800)
    document.add_field("fitted", "text", page, (80, 100, 300, 120))
    document.add_field("pick", "combobox", page, (80, 140, 300, 160), choices=["One", "Two"], font_size=14)
    document.add_field("agree", "checkbox", page, (80, 180, 95, 195))
    document.set_field_font_size("fitted", 9)
    document.set_field_font_size("pick", 0)
    assert {f["name"]: f["font_size"] for f in document.fields()} == {"fitted": 9, "pick": 0, "agree": 0}
    assert document.fill_fields({"fitted": "Neuf points"})["occurrences"] == 1
    saved = document.save(xref="table")
    assert b"/DA (/Helv 9 Tf 0 g)" in saved and b"/DA (/Helv 14 Tf 0 g)" not in saved
    for name, size in (("agree", 9), ("nobody", 9), ("fitted", 0.5), ("fitted", 1001), ("fitted", float("nan"))):
        with pytest.raises(ValueError):
            document.set_field_font_size(name, size)
    assert document.save(xref="table") == saved


@pytest.mark.parametrize("encryption, description", [
    ("rc4-128", "Standard V2 R3 128-bit RC4"),
    ("aes-128", "Standard V4 R4 128-bit AES"),
    ("aes-256", "Standard V5 R6 256-bit AES"),
])
def test_a_document_saved_encrypted_opens_with_its_password(encryption, description):
    document = sealwax.Document.new()
    page = document.add_page()
    document.insert_text(page, (80, 100), "Secret")
    document.set_info({"Title": "Chiffré"})
    # Without a user password, it opens as it is.
    opened = sealwax.Document.from_bytes(
        document.save(encryption=encryption, owner_password="owner",
                      permissions=4 | 256))
    assert opened.metadata()["encryption"] == description
    assert "".join(g["text"] or "" for g in opened.glyphs(0)) == "Secret"
    # With one, it is asked for.
    locked = document.save(encryption=encryption, owner_password="owner", user_password="user")
    with pytest.raises(sealwax.PdfPasswordError):
        sealwax.Document.from_bytes(locked)
    with pytest.raises(sealwax.PdfPasswordError):
        sealwax.Document.from_bytes(locked, password="wrong")
    unlocked = sealwax.Document.from_bytes(locked, password="user")
    assert unlocked.metadata()["info"] == {"Title": "Chiffré"}
    # Two saves draw their keys anew.
    assert document.save(encryption=encryption, owner_password="owner") != \
        document.save(encryption=encryption, owner_password="owner")


@pytest.mark.parametrize("encryption", ["rc4-128", "aes-128", "aes-256"])
def test_a_document_filled_keeps_the_encryption_it_came_with(encryption):
    document = sealwax.Document.new()
    document.add_page()
    document.add_field("name", "text", 0, (100, 100, 280, 120))
    issued = document.save(encryption=encryption, owner_password="owner", permissions=4 | 256)
    form = sealwax.Document.from_bytes(issued)
    form.fill_fields({"name": "Été"})
    for xref in ("stream", "table"):
        kept = sealwax.Document.from_bytes(form.save(xref=xref, encryption="keep"))
        assert kept.field_values() == {"name": ["Été"]}
        for key in ("encryption", "permissions"):
            assert kept.metadata()[key] == form.metadata()[key]
    # Without it, the save is not encrypted; and there may be nothing to keep.
    assert not sealwax.Document.from_bytes(form.save()).metadata()["encrypted"]
    assert document.save(encryption="keep") == document.save()


def test_the_encryption_of_a_document_that_asks_for_a_password_is_not_kept():
    document = sealwax.Document.new()
    document.add_page()
    locked = document.save(encryption="aes-256", owner_password="owner", user_password="user")
    opened = sealwax.Document.from_bytes(locked, password="user")
    with pytest.raises(sealwax.PdfEncryptionNotKeptError, match="user password"):
        opened.save(encryption="keep")
    assert issubclass(sealwax.PdfEncryptionNotKeptError, sealwax.PdfError)


def test_encryption_options_it_cannot_take_are_refused():
    document = sealwax.Document.new()
    document.add_page()
    for options in ({"owner_password": "owner"}, {"user_password": "user"}, {"permissions": 4}):
        with pytest.raises(ValueError):
            document.save(encryption="keep", **options)
    with pytest.raises(ValueError):
        document.save(encryption="aes-512", owner_password="owner")
    with pytest.raises(ValueError):
        document.save(encryption="aes-256")
    with pytest.raises(ValueError):
        document.save(encryption="aes-256", owner_password="owner", permissions=1)
    with pytest.raises(ValueError):
        document.save(user_password="user")


def test_a_field_shown_on_two_pages_holds_one_value():
    document = sealwax.Document.new()
    first, second = document.add_page(), document.add_page()
    document.add_field("name", "text", first, (20, 20, 180, 50), required=True, max_length=12)
    document.add_widget("name", second, (20, 20, 180, 50))
    built = sealwax.Document.from_bytes(document.save())
    assert [f["page_number"] for f in built.fields()] == [1, 2]
    assert all(f["required"] and f["max_length"] == 12 for f in built.fields())
    filled = built.fill_fields({"name": "Équipe"})
    assert filled["occurrences"] == 2
    assert sealwax.Document.from_bytes(built.save()).field_values() == {"name": ["Équipe", "Équipe"]}
    with pytest.raises(ValueError):
        document.add_widget("nobody", second, (20, 20, 180, 50))
    document.add_field("sign", "signature", first, (20, 100, 180, 140))
    with pytest.raises(ValueError):
        document.add_widget("sign", second, (20, 100, 180, 140))
