//! What every text field shares beyond typing: words for double clicks and Ctrl+Backspace /
//! Ctrl+Delete, the copied text, and how pasted text is fed in character by character.
//! The crate does no I/O, so a copy waits here for the host.

use std::cell::{Cell, RefCell};

thread_local! {
    static COPIED: RefCell<Option<String>> = const { RefCell::new(None) };
    static DOUBLE_CLICK: Cell<bool> = const { Cell::new(false) };
}

pub fn copy(text: &str) {
    if !text.is_empty() {
        COPIED.with(|copied| *copied.borrow_mut() = Some(text.to_string()));
    }
}

pub fn take_copied() -> Option<String> {
    COPIED.with(|copied| copied.borrow_mut().take())
}

/// Above the longest field limit, the messenger line's 0x12c0 (4800). Each pasted character is
/// inserted on its own, so an unbounded clipboard would freeze the interface.
pub const MAX_PASTE_CHARS: usize = 0x2000;

/// How pasted text arrives at a field: a CR/LF pair collapses into one space, any other line
/// break or tab becomes a space, and at most [`MAX_PASTE_CHARS`] characters are typed. Each
/// field applies its own length limit and character set to every character.
pub fn pasted_chars(text: &str) -> impl Iterator<Item = char> {
    let next = text.chars().skip(1).map(Some).chain([None]);
    text.chars()
        .zip(next)
        .filter(|pair| *pair != ('\r', Some('\n')))
        .map(|(c, _)| if matches!(c, '\r' | '\n' | '\t') { ' ' } else { c })
        .take(MAX_PASTE_CHARS)
}

/// The control character Ctrl+V makes. No field types it, but the one that holds the keyboard takes it, so it tells
/// whether there is a field to paste into.
pub const PASTE_NOTHING: char = '\u{16}';

/// The host marks the press it is about to dispatch as the second of a double click.
pub fn set_double_click(double: bool) {
    DOUBLE_CLICK.with(|flag| flag.set(double));
}

pub fn double_click() -> bool {
    DOUBLE_CLICK.with(Cell::get)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    Space,
    Word,
    Other,
}

fn class(c: char) -> Class {
    if c.is_whitespace() {
        Class::Space
    } else if c.is_alphanumeric() || c == '_' {
        Class::Word
    } else {
        Class::Other
    }
}

/// Characters Ctrl+Backspace takes before `at`: the spaces, then the run before them.
pub fn word_before(chars: &[char], at: usize) -> usize {
    let at = at.min(chars.len());
    let mut start = at;
    while start > 0 && class(chars[start - 1]) == Class::Space {
        start -= 1;
    }
    if start > 0 {
        let kind = class(chars[start - 1]);
        while start > 0 && class(chars[start - 1]) == kind {
            start -= 1;
        }
    }
    at - start
}

/// Characters Ctrl+Delete takes from `at`: the run it starts in, then the spaces after.
pub fn word_after(chars: &[char], at: usize) -> usize {
    let at = at.min(chars.len());
    let mut end = at;
    if end < chars.len() {
        let kind = class(chars[end]);
        while end < chars.len() && class(chars[end]) == kind {
            end += 1;
        }
    }
    while end < chars.len() && class(chars[end]) == Class::Space {
        end += 1;
    }
    end - at
}

/// The run a double click at caret position `at` selects: the one after the caret, else the one before it.
pub fn word_at(chars: &[char], at: usize) -> (usize, usize) {
    let at = at.min(chars.len());
    let pick = |index: usize| class(chars[index]) != Class::Space;
    let anchor = if at < chars.len() && pick(at) {
        at
    } else if at > 0 && pick(at - 1) {
        at - 1
    } else if at < chars.len() {
        at
    } else if at > 0 {
        at - 1
    } else {
        return (0, 0);
    };
    let kind = class(chars[anchor]);
    let mut start = anchor;
    while start > 0 && class(chars[start - 1]) == kind {
        start -= 1;
    }
    let mut end = anchor + 1;
    while end < chars.len() && class(chars[end]) == kind {
        end += 1;
    }
    (start, end)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chars(text: &str) -> Vec<char> {
        text.chars().collect()
    }

    #[test]
    fn ctrl_backspace_takes_the_spaces_and_the_word_before_the_caret() {
        let text = chars("hello big  world");
        assert_eq!(word_before(&text, text.len()), 5);
        assert_eq!(word_before(&text, 11), 5);
        assert_eq!(word_before(&text, 3), 3);
        assert_eq!(word_before(&chars("a, b"), 2), 1);
        assert_eq!(word_before(&text, 0), 0);
    }

    #[test]
    fn ctrl_delete_takes_the_word_and_the_spaces_after_the_caret() {
        let text = chars("hello big  world");
        assert_eq!(word_after(&text, 0), 6);
        assert_eq!(word_after(&text, 6), 5);
        assert_eq!(word_after(&text, 9), 2);
        assert_eq!(word_after(&text, text.len()), 0);
    }

    #[test]
    fn a_double_click_selects_the_word_around_the_caret() {
        let text = chars("buy Adena, now");
        assert_eq!(word_at(&text, 6), (4, 9));
        assert_eq!(word_at(&text, 4), (4, 9));
        assert_eq!(word_at(&text, 9), (9, 10));
        assert_eq!(word_at(&text, 3), (0, 3));
        assert_eq!(word_at(&text, 14), (11, 14));
        assert_eq!(word_at(&chars("Привет мир"), 2), (0, 6));
        assert_eq!(word_at(&[], 0), (0, 0));
    }

    #[test]
    fn a_paste_types_at_most_the_paste_limit_and_turns_line_breaks_into_spaces() {
        const { assert!(MAX_PASTE_CHARS >= 0x12c0, "the messenger line takes 4800 characters") };
        assert_eq!(pasted_chars(&"x".repeat(MAX_PASTE_CHARS * 3)).count(), MAX_PASTE_CHARS);
        assert_eq!(pasted_chars("a\r\nb\tc").collect::<String>(), "a b c");
        assert_eq!(pasted_chars("a\rb\nc\r\r\nd").collect::<String>(), "a b c  d");
    }

    #[test]
    fn a_copy_is_kept_until_the_host_takes_it() {
        copy("");
        assert_eq!(take_copied(), None);
        copy("Adena");
        assert_eq!(take_copied().as_deref(), Some("Adena"));
        assert_eq!(take_copied(), None);
    }
}
