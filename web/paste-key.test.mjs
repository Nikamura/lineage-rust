import test from 'node:test';
import assert from 'node:assert/strict';
import {isPasteShortcut} from './paste-key.mjs';

const key = (over = {}) => ({
    key: 'v',
    code: 'KeyV',
    ctrlKey: true,
    metaKey: false,
    altKey: false,
    isComposing: false,
    getModifierState: () => false,
    ...over,
});

test('ctrl+v and cmd+v by the logical v letter are the paste shortcut', () => {
    assert.equal(isPasteShortcut(key(), true), true);
    assert.equal(isPasteShortcut(key({ key: 'V', ctrlKey: false, metaKey: true }), true), true);
    // Remapped layout: the V cap sits on another physical key, the letter still says v.
    assert.equal(isPasteShortcut(key({ code: 'KeyK' }), true), true);
});

test('ctrl+v on a non-latin layout is the paste shortcut by physical code', () => {
    // Russian layout: the key labelled м sits at physical KeyV and event.key reads м.
    assert.equal(isPasteShortcut(key({ key: 'м' }), true), true);
    assert.equal(isPasteShortcut(key({ key: 'м', ctrlKey: false, metaKey: true }), true), true);
    // Greek has the same shape.
    assert.equal(isPasteShortcut(key({ key: 'β', code: 'KeyV' }), true), true);
});

test('ordinary typing and rearranged latin letters are not the paste shortcut', () => {
    // Plain м types normally, no command modifier held.
    assert.equal(isPasteShortcut(key({ key: 'м', ctrlKey: false }), true), false);
    assert.equal(isPasteShortcut(key({ key: 'v', ctrlKey: false }), true), false);
    // A Latin letter other than V at the physical V position is a rearranged layout key.
    assert.equal(isPasteShortcut(key({ key: 'k' }), true), false);
    // Accented Latin letters are Latin script too, not a non-Latin layout label.
    assert.equal(isPasteShortcut(key({ key: 'é' }), true), false);
    // Punctuation at the physical V position is not a paste gesture either.
    assert.equal(isPasteShortcut(key({ key: '.' }), true), false);
    assert.equal(isPasteShortcut(key({ key: '5' }), true), false);
});

test('altgr and ime composition keep typing', () => {
    assert.equal(isPasteShortcut(key({ altKey: true }), true), false);
    assert.equal(isPasteShortcut(key({ key: 'м', altKey: true, getModifierState: state => state === 'AltGraph' }), true), false);
    assert.equal(isPasteShortcut(key({ getModifierState: state => state === 'AltGraph' }), true), false);
    assert.equal(isPasteShortcut(key({ isComposing: true }), true), false);
    assert.equal(isPasteShortcut(key({ key: 'м', isComposing: true }), true), false);
});

test('in the world the keydown keeps its existing route', () => {
    assert.equal(isPasteShortcut(key(), false), false);
    assert.equal(isPasteShortcut(key({ key: 'м' }), false), false);
});
