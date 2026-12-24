use killer_ui::font::{BitmapFont, Glyphs};
use killer_ui::html;
use killer_ui::html_layout::{self, COLOR_LEVEL, Primitive};

/// The painted letters that have the color `LEVEL`, and all others.
fn painted(html_text: &str) -> (String, String) {
    let font = BitmapFont::new("L2Font-e.SmallFont-e".into(), Glyphs::parse(include_bytes!("fixtures/smallfont-e.gly")).unwrap());
    let document = html::parse_with(html_text, &|_, _| Some(String::new()));
    let painted = html_layout::run(document.tokens(), 280, &font);
    let texts = painted.primitives.iter().filter_map(|primitive| if let Primitive::Text(text) = primitive { Some(text) } else { None });
    let (level, other): (Vec<_>, Vec<_>) = texts.flat_map(|text| &text.glyphs).partition(|glyph| glyph.3 == COLOR_LEVEL);
    let letters = |glyphs: Vec<&(i32, i32, char, _)>| glyphs.iter().map(|glyph| glyph.2).collect();
    (letters(level), letters(other))
}

#[test]
fn a_repeated_text_is_painted_in_color_where_its_font_stands() {
    let (level, other) = painted("<html><body>one two <font color=LEVEL>one</font> three <font color=LEVEL>two</font> four</body></html>");
    assert_eq!((level.as_str(), other.as_str()), ("onetwo", "onetwothreefour"));
    let (level, other) = painted("<html><body>b a<font color=LEVEL>b</font>c</body></html>");
    assert_eq!((level.as_str(), other.as_str()), ("b", "bac"));
}

#[test]
fn a_colored_marker_without_text_paints_nothing_in_color() {
    let (level, other) = painted("<html><body>before <font color=LEVEL>&$999999;</font> after</body></html>");
    assert_eq!((level.as_str(), other.as_str()), ("", "beforeafter"));
}
