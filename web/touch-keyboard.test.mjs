import test from 'node:test';
import assert from 'node:assert/strict';
import {SENTINEL,attachTouchKeyboard,inputKeys,charKey,namedKey,touchDevice} from './touch-keyboard.mjs';

test('typed characters become key presses with Windows key codes',()=>{
    assert.deepEqual(inputKeys('', 'a'), [['a',65]]);
    assert.deepEqual(inputKeys('', 'Z9'), [['Z',90],['9',57]]);
    assert.deepEqual(inputKeys('', ' !'), [[' ',32],['!',0]]);
    assert.deepEqual(inputKeys('', '\n'), [['Enter',13]]);
});

test('a deletion and a replaced word become Backspaces then the new text',()=>{
    assert.deepEqual(inputKeys('ab', 'a'), [['Backspace',0xe5]]);
    assert.deepEqual(inputKeys('helo', 'hello'), [['Backspace',0xe5],['l',76],['o',79]]);
    assert.deepEqual(inputKeys('same', 'same'), []);
});

test('composed characters outside the basic plane stay whole',()=>{
    assert.deepEqual(inputKeys('', '😀'), [['😀',0]]);
    assert.deepEqual(inputKeys('😀', ''), [['Backspace',0xe5]]);
});

test('only editing keys are taken from keydown',()=>{
    assert.equal(namedKey('Enter'), 13);
    assert.equal(namedKey('Backspace'), 8);
    assert.equal(namedKey('a'), undefined);
    assert.equal(namedKey('Unidentified'), undefined);
    assert.equal(namedKey('toString'), undefined);
    assert.equal(charKey('é'), 0);
});

test('only what the keyboard typed itself is taken back, other deletions are the player\'s',()=>{
    const element=()=>{
        const listeners={};
        return {listeners,setAttribute(){},setSelectionRange(){},addEventListener(type,listener){listeners[type]=listener;}};
    };
    const made=[],sent=[];
    const document={createElement:()=>{const e=element();made.push(e);return e;},body:{append(){}}};
    attachTouchKeyboard({canvas:element(),inLobby:()=>false,document,send:(key,vk,pressed)=>{if (pressed) sent.push([key,vk]);}});
    const [field]=made;
    const type=(value,isComposing)=>{field.value=value;field.listeners.input({isComposing});};
    type(SENTINEL+'a',true);
    type(SENTINEL+'á',true);
    field.listeners.compositionend();
    type('',false);
    field.listeners.keydown({key:'Backspace',isComposing:false,preventDefault(){},stopPropagation(){}});
    assert.deepEqual(sent,[['a',65],['Backspace',0xe5],['á',0],['Backspace',8],['Backspace',8]]);
});

test('touch devices are recognised by a coarse pointer or touch points',()=>{
    assert.equal(touchDevice({matchMedia:()=>({matches:true})}), true);
    assert.equal(touchDevice({matchMedia:()=>({matches:false}),navigator:{maxTouchPoints:5}}), true);
    assert.equal(touchDevice({matchMedia:()=>({matches:false}),navigator:{maxTouchPoints:0}}), false);
});
