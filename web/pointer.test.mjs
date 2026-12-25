import test from 'node:test';
import assert from 'node:assert/strict';
import {PointerDelta,TapFilter,TouchPointers,decodeCursor,CursorBank,mobileControls,textTarget} from './pointer.mjs';

test('auto uses the primary pointer and explicit controls override hybrid devices',()=>{
    const fine={matchMedia:()=>({matches:false}),navigator:{maxTouchPoints:5}};
    const coarse={matchMedia:q=>({matches:q==='(pointer: coarse)'})};
    assert.equal(mobileControls('auto',fine),false);
    assert.equal(mobileControls('auto',coarse),true);
    assert.equal(mobileControls('mobile',fine),true);
    assert.equal(mobileControls('desktop',coarse),false);
});

test('a finger that trembles taps, one that goes on drags, and a mouse is always heard',()=>{
    const filter=new TapFilter(),at=(kind,offsetX,pointerType='touch')=>filter.passes(kind,{pointerType,offsetX,offsetY:50});
    assert.deepEqual([at('down',100),at('move',107),at('move',95),at('up',95)],[true,false,false,true]);
    assert.deepEqual([at('down',100),at('move',107),at('move',115),at('move',101),at('up',101)],[true,false,true,true,true]);
    assert.deepEqual([at('down',100,'mouse'),at('move',101,'mouse')],[true,true]);
});

test('only the painted account and password fields request the keyboard',()=>{
    const fields=new Float32Array([480,105,780,155,480,161,780,211]);
    assert.ok(textTarget(fields,500,130));
    assert.ok(textTarget(fields,500,188));
    assert.equal(textTarget(fields,500,157),false);
    assert.equal(textTarget(fields,500,239),false);
    assert.equal(textTarget([],500,130),false);
});

test('two fingers keep separate positions through capture loss and blur',()=>{
    const sent=[];
    const touches=new TouchPointers(values=>sent.push(values));
    const at=(kind,pointerId,offsetX,offsetY)=>touches.update(kind,{pointerId,offsetX,offsetY});
    at('move',3,20,20);
    at('down',1,20,100);
    at('down',2,80,120);
    at('leave',1,25,100);
    at('move',1,27,105);
    at('up',2,80,135);
    at('cancel',2,80,135);
    touches.cancel();
    at('up',1,27,105);
    assert.deepEqual(sent,[['down',1,20,100],['down',2,80,120],['move',1,27,105],['up',2,80,135],['cancel',1,27,105]]);
});

test('drag starts at press and uses canvas coordinates regardless of browser movement units',()=>{
    const pointer=new PointerDelta();
    assert.deepEqual(pointer.update('down',100,80),[0,0]);
    assert.deepEqual(pointer.update('move',110,75),[10,-5]);
    assert.deepEqual(pointer.update('move',110.5,75.25),[0.5,0.25]);
    assert.deepEqual(pointer.update('up',110.5,75.25),[0,0]);
    pointer.update('cancel',0,0);
    assert.deepEqual(pointer.update('move',200,150),[0,0]);
    pointer.update('leave',200,150);
    assert.deepEqual(pointer.update('move',300,250),[0,0]);
});

test('cursor transport preserves RGBA and little-endian hotspot with a sliced buffer',()=>{
    const buffer=new Uint8Array(22);
    const bytes=buffer.subarray(3,19);
    bytes.set([2,0,1,0,1,0,0,0,255,0,0,255,0,255,0,0]);
    const cursor=decodeCursor(bytes);
    assert.equal(cursor.width,2);
    assert.equal(cursor.height,1);
    assert.deepEqual(cursor.hotspot,[1,0]);
    assert.deepEqual([...cursor.rgba],[255,0,0,255,0,255,0,0]);
    assert.throws(()=>decodeCursor(bytes.subarray(0,15)));
    bytes[4]=2;
    assert.throws(()=>decodeCursor(bytes));
    assert.throws(()=>decodeCursor(new Uint8Array()));
});

test('all resources, drag, disabling and restoration preserve the last cursor on missing texture',()=>{
    let renders=0;
    const bank=new CursorBank(image=>`${++renders}:${image.hotspot}`);
    const bytes=new Uint8Array([1,0,1,0,0,0,0,0,1,2,3,255]);
    bank.load(Array.from({length:7},()=>bytes));
    for (let i=0;i<7;i++) assert.equal(bank.select(String(i)),`${i+1}:0,0`);
    assert.equal(bank.select('@icon',bytes),'8:0,0');
    assert.equal(bank.select('@missing'),'8:0,0');
    assert.equal(bank.select('system'),'default');
    assert.equal(bank.select('0'),'1:0,0');
    assert.equal(bank.select('pointer'),'pointer');
    assert.equal(bank.select('0'),'1:0,0');
    assert.equal(renders,8);
});
