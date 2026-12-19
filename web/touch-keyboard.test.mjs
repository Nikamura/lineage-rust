import test from 'node:test';
import assert from 'node:assert/strict';
import {inputKeys,charKey,namedKey,touchDevice} from './touch-keyboard.mjs';

test('typed characters become key presses with Windows key codes',()=>{
    assert.deepEqual(inputKeys('', 'a'), [['a',65]]);
    assert.deepEqual(inputKeys('', 'Z9'), [['Z',90],['9',57]]);
    assert.deepEqual(inputKeys('', ' !'), [[' ',32],['!',0]]);
    assert.deepEqual(inputKeys('', '\n'), [['Enter',13]]);
});

test('a deletion and a replaced word become Backspaces then the new text',()=>{
    assert.deepEqual(inputKeys('ab', 'a'), [['Backspace',8]]);
    assert.deepEqual(inputKeys('helo', 'hello'), [['Backspace',8],['l',76],['o',79]]);
    assert.deepEqual(inputKeys('same', 'same'), []);
});

test('composed characters outside the basic plane stay whole',()=>{
    assert.deepEqual(inputKeys('', '😀'), [['😀',0]]);
    assert.deepEqual(inputKeys('😀', ''), [['Backspace',8]]);
});

test('only editing keys are taken from keydown',()=>{
    assert.equal(namedKey('Enter'), 13);
    assert.equal(namedKey('Backspace'), 8);
    assert.equal(namedKey('a'), undefined);
    assert.equal(namedKey('Unidentified'), undefined);
    assert.equal(namedKey('toString'), undefined);
    assert.equal(charKey('é'), 0);
});

test('touch devices are recognised by a coarse pointer or touch points',()=>{
    assert.equal(touchDevice({matchMedia:()=>({matches:true})}), true);
    assert.equal(touchDevice({matchMedia:()=>({matches:false}),navigator:{maxTouchPoints:5}}), true);
    assert.equal(touchDevice({matchMedia:()=>({matches:false}),navigator:{maxTouchPoints:0}}), false);
});
