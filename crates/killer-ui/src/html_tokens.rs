use crate::color::Argb;
use crate::html_tags::TAGS;

pub const KIND_TEXT: u32 = 1;
pub const KIND_UNKNOWN: u32 = 2;
pub const KIND_COMMENT: u32 = 3;
pub const KIND_EXTEND: u32 = 4;
pub const KIND_IMG: u32 = 5;
pub const KIND_A: u32 = 14;
pub const KIND_BR: u32 = 15;
pub const KIND_CENTER: u32 = 18;
pub const KIND_TABLE: u32 = 40;
pub const KIND_TR: u32 = 41;
pub const KIND_TD: u32 = 42;
pub const KIND_HTML: u32 = 43;
pub const ATTR_HTML_TEXTANI: usize = 5;
pub const ATTR_FONT_COLOR: usize = 1;
pub const KIND_FONT: u32 = 19;
pub const KIND_BODY: u32 = 44;
pub const KIND_BUTTON: u32 = 49;
pub const KIND_MULTIEDIT: u32 = 50;
pub const KIND_EDIT: u32 = 51;
pub const KIND_COMBOBOX: u32 = 52;
pub const KIND_BR1: u32 = 53;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Token {
    pub kind: u32,
    pub open: bool,
    pub attributes: Vec<(usize, String)>,
    pub text: String,
    /// The parts of `text` that a font colors, in order: first and last character, color.
    pub colors: Vec<(usize, usize, Argb)>,
}

impl Token {
    pub fn attribute(&self, id: usize) -> Option<&str> {
        self.attributes.iter().find(|(key, _)| *key == id).map(|(_, value)| value.as_str())
    }
}

fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n')
}

fn at(text: &[char], index: usize) -> char {
    text.get(index).copied().unwrap_or('\0')
}

fn skip_space(text: &[char], mut index: usize) -> usize {
    while is_space(at(text, index)) {
        index += 1;
    }
    index
}

fn name_end(text: &[char], mut index: usize) -> usize {
    while !matches!(at(text, index), '\0' | ' ' | '\t' | '\r' | '\n' | '=' | '>' | '<') {
        index += 1;
    }
    index
}

fn token_end(text: &[char], mut index: usize) -> usize {
    while !matches!(at(text, index), '\0' | ' ' | '\t' | '\r' | '\n' | '>' | '<') {
        index += 1;
    }
    index
}

fn is_alphanumeric(c: char) -> bool {
    c.is_ascii_alphanumeric()
}

fn upper(c: char) -> char {
    c.to_uppercase().next().unwrap_or(c)
}

fn lookup_tag(name: &str) -> Option<usize> {
    TAGS.binary_search_by(|tag| tag.name.cmp(name)).ok()
}

fn lookup_attribute(tag: usize, name: &str) -> Option<usize> {
    TAGS[tag].attributes.binary_search_by(|attribute| (*attribute).cmp(name)).ok().map(|index| index + 1)
}

const UNKNOWN_TAG: i32 = -10;
const NOT_A_TAG: i32 = -100;

fn tag_name(text: &[char], start: usize, token: &mut Token) -> (i32, usize) {
    let mut index = start;
    if at(text, index) == '!' {
        if at(text, index + 1) == '-' {
            index += 2;
            if at(text, index) == '-' {
                index += 1;
            }
            return (-1, index);
        }
        index = skip_space(text, index + 1);
    }
    if at(text, index) == '/' {
        token.open = false;
        index = skip_space(text, index + 1);
    } else {
        token.open = true;
    }
    if !is_alphanumeric(at(text, index)) {
        return (NOT_A_TAG, index);
    }
    let end = token_end(text, index);
    if end == index {
        return (NOT_A_TAG, index);
    }
    let name: String = text[index..end].iter().map(|c| upper(*c)).collect();
    match lookup_tag(&name) {
        Some(tag) => (tag as i32, end),
        None => (UNKNOWN_TAG, end),
    }
}

fn skip_to_close(text: &[char], start: usize) -> usize {
    let mut index = start + 1;
    loop {
        match at(text, index) {
            '\0' | '<' => return index,
            '>' => return index + 1,
            _ => index += 1,
        }
    }
}

fn parse_attributes(text: &[char], mut index: usize, tag: usize, token: &mut Token) -> usize {
    loop {
        if at(text, index) == '\0' {
            return index;
        }
        index = skip_space(text, index);
        match at(text, index) {
            '<' => return index,
            '>' => return index + 1,
            _ => {}
        }
        let mut name = String::new();
        if !matches!(at(text, index), '=' | '"') {
            let end = name_end(text, index);
            if end != index {
                name = text[index..end].iter().map(|c| upper(*c)).collect();
                index = skip_space(text, end);
            }
        }
        let mut value = String::new();
        let mut quoted = false;
        if at(text, index) == '=' || at(text, index) == '"' {
            if at(text, index) == '=' {
                index = skip_space(text, index + 1);
            }
            let end;
            if at(text, index) == '"' {
                index += 1;
                quoted = true;
                let mut scan = index;
                while !matches!(at(text, scan), '\0' | '"') {
                    scan += 1;
                }
                end = scan;
            } else {
                end = token_end(text, index);
            }
            value = text[index..end].iter().collect();
            index = end;
            if quoted && at(text, index) == '"' {
                index += 1;
            }
            index = skip_space(text, index);
        }
        if !name.is_empty() && let Some(id) = lookup_attribute(tag, &name) {
            token.attributes.push((id, value));
        }
    }
}

fn skip_extend(text: &[char], start: usize, tag: usize) -> usize {
    let mut index = start + 1;
    loop {
        match at(text, index) {
            '\0' => return index,
            '<' => {
                index = skip_space(text, index + 1);
                let mut probe = Token::default();
                let (kind, end) = tag_name(text, index, &mut probe);
                if !probe.open && kind == tag as i32 {
                    let mut scan = end;
                    while !matches!(at(text, scan), '\0' | '>') {
                        scan += 1;
                    }
                    return scan + 1;
                }
            }
            _ => index += 1,
        }
    }
}

/// Makes every run of spaces one and drops those at the start and the end of the text, which comes in pieces.
#[derive(Default)]
struct Collapse {
    seen: bool,
    pending: bool,
}

impl Collapse {
    fn piece(&mut self, piece: &[char]) -> String {
        let mut out = String::with_capacity(piece.len());
        for &c in piece {
            if is_space(c) {
                self.pending = self.seen;
            } else {
                if std::mem::take(&mut self.pending) {
                    out.push(' ');
                }
                self.seen = true;
                out.push(c);
            }
        }
        out
    }
}

/// The colors of the fonts that are open, innermost last. `None` is a value that is no color.
///
/// The Interlude client keeps such a stack for the whole page and gives every text the color on top, inside links and
/// after line breaks too. It reads a font's attributes like those of any other tag, so those it does not know (`name`)
/// are skipped. A font without a color does not count there: each `</font>` ends the last one that has a color.
/// The stack is one for all table cells too: a cell runs the same parser (0x100876c0) as the page, and only the end of
/// the page empties the stack (0x100869a4, 0x10087bd6). So a font left open in a cell colors the cells after it.
type Fonts = Vec<Option<Argb>>;

/// Reads the font tag at `start`, if there is one, and returns where it ends.
fn font_tag(text: &[char], start: usize, fonts: &mut Fonts) -> Option<usize> {
    if at(text, start) != '<' {
        return None;
    }
    let mut token = Token::default();
    let (kind, end) = tag_name(text, skip_space(text, start + 1), &mut token);
    let tag = usize::try_from(kind).ok().filter(|tag| TAGS[*tag].kind == KIND_FONT)?;
    let end = parse_attributes(text, end, tag, &mut token);
    if !token.open {
        fonts.pop();
    } else if let Some(color) = token.attribute(ATTR_FONT_COLOR) {
        // `#0e0e0` would come out fully transparent.
        let valid = color == "LEVEL" || color.starts_with(|c: char| c.is_ascii_hexdigit());
        fonts.push(valid.then(|| crate::html::font_color(color)));
    }
    Some(end)
}

/// Reads text up to the next tag that is no font.
fn text_token(text: &[char], start: usize, fonts: &mut Fonts, resolve: &dyn Fn(crate::html::Marker, i32) -> Option<String>) -> (Token, usize) {
    let mut token = Token { kind: KIND_TEXT, open: true, ..Token::default() };
    let mut spaces = Collapse::default();
    let mut length = 0;
    let mut color = fonts.last().copied().flatten();
    let mut run = start;
    let mut index = start;
    loop {
        let from = index;
        let font = font_tag(text, from, fonts);
        if let Some(end) = font {
            index = end;
        } else if from < text.len() && (from == start || text[from] != '<') {
            index += 1;
            continue;
        }
        let mut piece = spaces.piece(&text[run..from]);
        if piece.contains('&') {
            piece = crate::html::expand_markers(&piece, resolve);
        }
        let first = length + piece.chars().take_while(|c| *c == ' ').count();
        length += piece.chars().count();
        if let Some(color) = color.filter(|_| length > first) {
            token.colors.push((first, length - 1, color));
        }
        token.text.push_str(&piece);
        if font.is_none() {
            return (token, index);
        }
        color = fonts.last().copied().flatten();
        run = index;
    }
}

pub fn tokenize(html: &str, resolve: &dyn Fn(crate::html::Marker, i32) -> Option<String>) -> Vec<Token> {
    let text: Vec<char> = html.chars().collect();
    let mut tokens = Vec::new();
    let mut fonts = Fonts::new();
    let mut index = 0;
    while index < text.len() {
        let start = index;
        let mut token = Token::default();
        if at(&text, index) == '<' {
            let after = skip_space(&text, index + 1);
            let (kind, end) = tag_name(&text, after, &mut token);
            if kind <= NOT_A_TAG || usize::try_from(kind).is_ok_and(|tag| TAGS[tag].kind == KIND_FONT) {
                let (parsed, next) = text_token(&text, start, &mut fonts, resolve);
                token = parsed;
                index = next;
            } else if kind < 0 {
                token.kind = if kind == -1 { KIND_COMMENT } else { KIND_UNKNOWN };
                index = skip_to_close(&text, start);
            } else {
                let tag = kind as usize;
                token.kind = TAGS[tag].kind;
                index = if token.kind > KIND_EXTEND {
                    parse_attributes(&text, end, tag, &mut token)
                } else if token.kind == KIND_EXTEND {
                    skip_extend(&text, start, tag)
                } else {
                    skip_to_close(&text, start)
                };
                if token.kind == KIND_BUTTON
                    && let Some(id) = lookup_attribute(tag, "VALUE")
                {
                    for (_, value) in token.attributes.iter_mut().filter(|(attribute, _)| *attribute == id) {
                        *value = crate::html::expand_markers(value, resolve);
                    }
                }
            }
            if index == start {
                let (parsed, next) = text_token(&text, start, &mut fonts, resolve);
                token = parsed;
                index = next;
            }
        } else {
            let (parsed, next) = text_token(&text, start, &mut fonts, resolve);
            token = parsed;
            index = next;
        }
        if token.kind == KIND_TEXT && token.text.is_empty() {
            continue;
        }
        tokens.push(token);
    }
    tokens
}

pub fn text_token2_end(text: &[char], start: usize) -> usize {
    let mut index = start + 1;
    let mut current = at(text, index);
    while current != '\0' && current != '<' {
        index += 1;
        if current == '>' {
            break;
        }
        current = at(text, index);
    }
    index
}

pub fn analyzer_on_paint() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AnalyzerState {
    pub failed: bool,
}

impl AnalyzerState {
    pub fn skip_space(&mut self) {
        self.failed = false;
    }

    pub fn next_token(&mut self) -> Option<Token> {
        self.failed = false;
        Some(Token::default())
    }
}

#[cfg(test)]
mod analyzer_tests {
    use super::*;

    fn chars(text: &str) -> Vec<char> {
        text.chars().collect()
    }

    #[test]
    fn nhtmlanalyzer_10044950_scans_to_the_next_open_angle_or_just_past_a_close_angle() {
        let text = chars("ab<c>d");
        assert_eq!(text_token2_end(&text, 0), 2);
        let text = chars("ab>cd");
        assert_eq!(text_token2_end(&text, 0), 3);
        let text = chars("abc");
        assert_eq!(text_token2_end(&text, 0), 3);
        let text = chars("<x");
        assert_eq!(text_token2_end(&text, 0), 2);
    }

    #[test]
    fn nhtmlanalyzer_10037e60_10043b60_10046930_paint_nothing_clear_the_flag_and_make_a_blank_token() {
        assert!(analyzer_on_paint());
        let mut state = AnalyzerState { failed: true };
        state.skip_space();
        assert!(!state.failed);
        state.failed = true;
        assert_eq!(state.next_token(), Some(Token::default()));
        assert!(!state.failed);
    }
}

#[cfg(test)]
mod font_tests {
    use super::*;

    #[test]
    fn a_font_wrapped_around_a_link_leaves_no_literal_tag() {
        let tokens = tokenize("<td><font color=\"LEVEL\"><a action=\"bypass -h admin_x\">kelf07</a></font></td>", &|_, _| None);
        let texts: Vec<&str> = tokens.iter().filter(|token| token.kind == KIND_TEXT).map(|token| token.text.as_str()).collect();
        assert!(texts.iter().all(|text| !text.to_lowercase().contains("font")), "{texts:?}");
        assert!(texts.contains(&"kelf07"), "{texts:?}");
    }

    #[test]
    fn a_font_around_plain_text_still_colours_it() {
        let tokens = tokenize("<font color=\"LEVEL\">746</font>", &|_, _| None);
        let text: Vec<_> = tokens.iter().filter(|token| token.kind == KIND_TEXT).collect();
        assert_eq!(text.len(), 1);
        assert_eq!(text[0].text, "746");
        assert_eq!(text[0].colors, [(0, 2, crate::html::LEVEL_COLOR)]);
    }

    /// Every text, and its colored parts as `color:part`.
    fn text_and_colors(html: &str) -> Vec<(String, String)> {
        let resolve = |_, id: i32| match id {
            2306 => Some("Notice".to_string()),
            999999 => Some(String::new()),
            _ => None,
        };
        let part = |text: &str, &(from, to, color): &(usize, usize, Argb)| {
            let part: String = text.chars().skip(from).take(to + 1 - from).collect();
            if color == crate::html::LEVEL_COLOR { format!("LEVEL:{part}") } else { format!("{:06X}:{part}", color.0 & 0xFFFFFF) }
        };
        let texts = tokenize(html, &resolve).into_iter().filter(|token| token.kind == KIND_TEXT);
        texts.map(|token| (token.text.clone(), token.colors.iter().map(|colored| part(&token.text, colored)).collect::<Vec<_>>().join("|"))).collect()
    }

    #[test]
    fn a_font_skips_attributes_it_does_not_know_and_keeps_its_color() {
        let expected = text_and_colors("<td><font color=\"CDB67F\">Settings</font></td>");
        assert_eq!(expected, [("Settings".into(), "CDB67F:Settings".into())]);
        for tag in [
            "<font name=\"hs12\" color=\"CDB67F\">",
            "<font color=\"CDB67F\" name=\"hs12\">",
            "<font name=\"hs8\" color=CDB67F size=-1>",
            "<font color = \"CDB67F\">",
        ] {
            assert_eq!(text_and_colors(&format!("<td>{tag}Settings</font></td>")), expected, "{tag}");
        }
    }

    #[test]
    fn a_font_without_a_usable_color_leaves_plain_text() {
        for tag in ["<font>", "<font name=\"hs12\">", "<font color\"LEVEL\">", "<font color=#0e0e0>"] {
            assert_eq!(text_and_colors(&format!("a {tag}&$2306;</font> b")), [("a Notice b".into(), String::new())], "{tag}");
        }
    }

    #[test]
    fn a_font_without_color_inside_a_colored_one_leaves_no_tag() {
        let found = text_and_colors("<font color=\"LEVEL\">one <font name=\"hs12\">two</font> three</font> four");
        assert_eq!(found, [("one two three four".into(), "LEVEL:one|LEVEL:two".into())]);
    }

    #[test]
    fn a_color_reaches_into_links_and_over_line_breaks() {
        let colored = |text: &str| (text.to_string(), format!("LEVEL:{text}"));
        assert_eq!(
            text_and_colors("<font color=\"LEVEL\">one<br><a action=\"x\">two</a> three</font><a action=\"x\">four</a>"),
            [colored("one"), colored("two"), colored("three"), ("four".into(), String::new())]
        );
        assert_eq!(text_and_colors("<FONT color=LEVEL>one</FONT><br>two"), [colored("one"), ("two".into(), String::new())]);
    }

    #[test]
    fn ordinary_text_that_looks_like_a_color_is_only_text() {
        assert_eq!(
            text_and_colors("x<font name=\"hs12\">color=abc></font><font color=LEVEL>y</font>"),
            [("xcolor=abc>y".into(), "LEVEL:y".into())]
        );
    }

    /// As in the Interlude client, a quoted value ends at the next quote or the end of the page, not at `>`.
    #[test]
    fn a_missing_quote_swallows_the_text_up_to_the_next_one() {
        assert_eq!(text_and_colors("Before <font name=\"hs12>Settings</font> after"), [("Before".into(), String::new())]);
        assert_eq!(text_and_colors("Before <font name=\"hs12>Settings</font> \"color=LEVEL>after"), [("Before after".into(), "LEVEL:after".into())]);
    }

    #[test]
    fn a_colored_marker_without_text_colors_nothing() {
        assert_eq!(text_and_colors("before <font color=LEVEL>&$999999;</font> after"), [("before  after".into(), String::new())]);
        assert_eq!(text_and_colors("<font color=LEVEL>&$999999;</font>"), []);
    }

    #[test]
    fn a_repeated_text_is_colored_where_its_font_stands() {
        let html = "Neutral Zone. The <font color=\"LEVEL\">Neutral Zone</font> &$2306; <font color=00FF00>Notice</font>";
        let tokens = tokenize(html, &|_, _| Some("Notice".to_string()));
        assert_eq!(tokens[0].text, "Neutral Zone. The Neutral Zone Notice Notice");
        assert_eq!(tokens[0].colors, [(18, 29, crate::html::LEVEL_COLOR), (38, 43, Argb(0xFF00FF00))]);
    }

    /// As in the Interlude client, a comment ends at the first `<` or `>` (0x1008e690).
    #[test]
    fn a_font_inside_a_comment_opens() {
        assert_eq!(text_and_colors("<!-- <font color=LEVEL> -->plain"), [("-->plain".into(), "LEVEL:-->plain".into())]);
    }

    /// As in the Interlude client, see `Fonts`.
    #[test]
    fn a_font_left_open_in_a_cell_colors_the_next_ones() {
        assert_eq!(
            text_and_colors("<table><tr><td><font color=\"FFAABB\">Cost</td><td>Use</td></tr></table>Fee</font>Tax"),
            [("Cost".into(), "FFAABB:Cost".into()), ("Use".into(), "FFAABB:Use".into()), ("FeeTax".into(), "FFAABB:Fee".into())]
        );
    }

    /// Runs in a thread of its own, so that a loop without end fails instead of hanging.
    fn within_ten_seconds(work: impl FnOnce() + Send + 'static) {
        let (done, finished) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            work();
            let _ = done.send(());
        });
        finished.recv_timeout(std::time::Duration::from_secs(10)).expect("the tokenizer finishes");
    }

    #[test]
    fn every_mix_of_tag_pieces_ends() {
        within_ten_seconds(|| {
            let pieces = ["<", ">", "\"", "=", " ", "/", "font", "FONT", "color=", "LEVEL", "abc", "name=", "<font ", "</font>", "<br>", "<a ", "</a>", "<!-", "<extend>", "&$1;", "\0"];
            let mut seed = 1u64;
            for _ in 0..50_000 {
                let mut html = String::new();
                for _ in 0..24 {
                    seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                    html.push_str(pieces[(seed >> 33) as usize % pieces.len()]);
                }
                text_and_colors(&html);
            }
        });
    }

    #[test]
    fn many_fonts_do_not_scan_the_page_again_for_each() {
        within_ten_seconds(|| {
            for html in ["<font color=LEVEL>", "<font color=LEVEL>x", "<font color=LEVEL>x</font>", "<font name=\"", "</font>"] {
                tokenize(&html.repeat(100_000), &|_, _| None);
            }
            tokenize(&"a ".repeat(100_000), &|_, _| None);
            let long = format!("<font color={}>", "a".repeat(100_000));
            tokenize(&(long + &"x<font name=\"hs12\">".repeat(100_000)), &|_, _| None);
        });
    }
}

#[cfg(test)]
mod button_value_tests {
    use super::*;

    #[test]
    fn the_value_of_a_dialogs_button_expands_string_markers_and_its_action_does_not() {
        let resolve = |marker: crate::html::Marker, id: i32| match (marker, id) {
            (crate::html::Marker::SysString, 141) => Some("Cancel".to_string()),
            _ => None,
        };
        let tokens = tokenize("<td><button value=&$141; action=\"bypass &$141;\" width=67 height=19></td>", &resolve);
        let button = tokens.iter().find(|token| token.kind == KIND_BUTTON).unwrap();
        assert_eq!((button.attribute(5), button.attribute(1)), (Some("Cancel"), Some("bypass &$141;")));
    }
}
