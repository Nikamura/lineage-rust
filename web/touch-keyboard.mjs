// Phones and tablets open their on-screen keyboard only for a focused text field, and the game
// draws its fields on the canvas. A hidden input takes the keyboard's text, and each change is
// replayed to the engine as key presses.

// Kept in the hidden input so the keyboard always has something to delete: Android keyboards
// send no event for Backspace in an empty field.
export const SENTINEL = '\u200b';

const NAMED = {Enter:13,Tab:9,Escape:27,Backspace:8,Delete:46,Home:36,End:35,ArrowLeft:37,ArrowUp:38,ArrowRight:39,ArrowDown:40};

// VK_PROCESSKEY. The keyboard takes back a character it typed itself, which a full chat line may have refused.
const TAKE_BACK = 0xe5;

export function namedKey(key) {
    return Object.hasOwn(NAMED, key) ? NAMED[key] : undefined;
}

export function charKey(char) {
    if (/^[a-z0-9]$/i.test(char)) return char.toUpperCase().charCodeAt(0);
    return char === ' ' ? 32 : 0;
}

// Keys that turn the text `before` into `after`, both typed here: a Backspace for each removed character
// after the shared start, marked as taking back, then each added character (autocorrect replaces a word this way).
export function inputKeys(before, after) {
    const a = [...before], b = [...after];
    let same = 0;
    while (same < a.length && same < b.length && a[same] === b[same]) same++;
    const keys = [];
    for (let i = same; i < a.length; i++) keys.push(['Backspace', TAKE_BACK]);
    for (const char of b.slice(same)) keys.push(char === '\n' ? ['Enter', NAMED.Enter] : [char, charKey(char)]);
    return keys;
}

export function touchDevice(win = globalThis) {
    return Boolean(win.matchMedia?.('(pointer: coarse)').matches || win.navigator?.maxTouchPoints > 0);
}

// send(key, vk, pressed) reaches the engine. inLobby() says whether a tap on the canvas should
// open the keyboard (login and character screens); in the world the button opens it for chat.
export function attachTouchKeyboard({canvas, send, inLobby, document = globalThis.document}) {
    const field = document.createElement('input');
    Object.assign(field, {type:'text', id:'touch-keyboard', autocomplete:'off', spellcheck:false, value:SENTINEL});
    for (const [name, value] of Object.entries({autocapitalize:'off', autocorrect:'off', enterkeyhint:'enter', 'aria-label':'Game text input', tabindex:'-1'})) field.setAttribute(name, value);
    const button = document.createElement('button');
    Object.assign(button, {type:'button', id:'touch-keyboard-toggle', textContent:'⌨', hidden:true});
    button.setAttribute('aria-label', 'Show keyboard');
    button.setAttribute('tabindex', '-1');
    document.body.append(field, button);

    let last = SENTINEL;
    const reset = () => { field.value = SENTINEL; last = SENTINEL; field.setSelectionRange(1, 1); };
    const press = (key, vk) => { send(key, vk, true); send(key, vk, false); };
    const isOpen = () => document.activeElement === field;
    const open = () => { if (!isOpen()) { field.focus({preventScroll:true}); reset(); } };
    const close = () => { if (isOpen()) canvas.focus({preventScroll:true}); };

    field.addEventListener('keydown', event => {
        const vk = namedKey(event.key);
        if (vk === undefined || event.isComposing) return;
        event.preventDefault();
        event.stopPropagation();
        press(event.key, vk);
    });
    field.addEventListener('input', event => {
        if (!field.value.startsWith(SENTINEL) && !event.isComposing && field.value.length < last.length) {
            // The sentinel itself was deleted: one Backspace.
            press('Backspace', NAMED.Backspace);
            reset();
            return;
        }
        for (const [key, vk] of inputKeys(last.replace(SENTINEL, ''), field.value.replace(SENTINEL, ''))) press(key, vk);
        last = field.value;
        if (!event.isComposing) reset();
    });
    field.addEventListener('compositionend', () => reset());
    field.addEventListener('focus', () => button.setAttribute('aria-label', 'Hide keyboard'));
    field.addEventListener('blur', () => { button.setAttribute('aria-label', 'Show keyboard'); globalThis.scrollTo?.(0, 0); });

    // pointerdown would move focus to the button and close the keyboard before the click.
    let wasOpen = false;
    button.addEventListener('pointerdown', event => { wasOpen = isOpen(); event.preventDefault(); });
    button.addEventListener('click', () => { if (wasOpen) close(); else open(); wasOpen = isOpen(); });

    return {
        // Called for every canvas pointer event. Returns true when the canvas must not take focus.
        pointer(kind, event, wantsInput = inLobby()) {
            if (event.pointerType === 'mouse' || !wantsInput) return false;
            // pointerup counts as a user gesture for a touch, so the keyboard may open here.
            if (kind === 'up') open();
            return true;
        },
        show(visible) { button.hidden = !visible; if (!visible) close(); },
    };
}
