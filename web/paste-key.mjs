// Whether a keydown is the lobby paste shortcut (Ctrl+V or Cmd+V), so main.js can leave
// it unforwarded and let the browser's paste event carry the clipboard exactly once.
//
// Two identifiers count. The logical one is the letter the layout labels V, wherever the
// physical key sits on remapped layouts. The physical one is code KeyV when the layout
// labels that key with a letter outside the Latin script, e.g. Cyrillic м on a Russian
// layout: browsers fire paste from that position, but event.key never reads v there. A
// Latin-script letter other than V at the physical V position belongs to a rearranged
// layout and keeps its own meaning, so it is not paste. The Russian case was verified
// with dispatched synthetic events rather than a real layout switch, and other layouts
// may label the position in ways this predicate does not cover. AltGr (altKey plus the
// AltGraph modifier state) and IME composition keep typing normally.
export function isPasteShortcut(event, inLobby) {
    if (!inLobby || event.isComposing || event.altKey || event.getModifierState?.('AltGraph')) return false;
    if (!event.ctrlKey && !event.metaKey) return false;
    if (event.key === 'v' || event.key === 'V') return true;
    return event.code === 'KeyV' && event.key.length === 1 && /\p{L}/u.test(event.key) && !/\p{Script=Latin}/u.test(event.key);
}
