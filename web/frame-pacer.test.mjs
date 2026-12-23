import test from 'node:test';
import assert from 'node:assert/strict';
import {FramePacer} from './frame-pacer.mjs';

// The times drawn at over ten seconds, on a screen whose frames are up to half a millisecond off.
function drawn(pacer,screen,from=0) {
    const times=[];
    for (let i=0;i<screen*10;i++) {
        const time=from+i*1000/screen+(i%3-1)*0.5;
        if (pacer.due(time)) times.push(time);
    }
    return times;
}
const rate=times=>times.length/10;

test('every frame of the screen is drawn without a limit',()=>{
    for (const screen of [60,120,144]) assert.equal(rate(drawn(new FramePacer(),screen)),screen);
});

test('a limit holds on any screen',()=>{
    for (const screen of [59.94,60,60.5,75,90,120,144,165,200,240,360]) for (const limit of [30,60]) {
        const pacer=new FramePacer();
        pacer.limit=limit;
        const times=drawn(pacer,screen);
        assert.ok(Math.abs(rate(times)-Math.min(limit,screen))<=limit*0.03,`${limit} on ${screen} Hz: ${rate(times)}`);
        const longest=Math.max(...times.slice(1).map((time,i)=>time-times[i]));
        assert.ok(longest<=1000/limit+1000/screen+1.1,`${limit} on ${screen} Hz: ${longest} ms`);
    }
});

test('120 Hz at 60 FPS draws every second frame',()=>{
    const pacer=new FramePacer();
    pacer.limit=60;
    const times=drawn(pacer,120);
    assert.ok(times.slice(1).every((time,i)=>Math.abs(time-times[i]-1000/60)<=1.01));
});

test('an inactive window draws about 15 frames per second, and all of them as soon as it is active',()=>{
    for (const [screen,limit] of [[60,0],[120,0],[120,60],[60,30],[144,0]]) {
        const pacer=new FramePacer();
        pacer.limit=limit;
        pacer.active=false;
        assert.ok(Math.abs(rate(drawn(pacer,screen))-15)<=0.5,`${screen} Hz`);
        pacer.active=true;
        assert.ok(pacer.due(10000+1000/(limit || screen)));
        assert.ok(Math.abs(rate(drawn(pacer,screen,11000))-(limit || screen))<=1);
    }
});

test('a pause is not caught up',()=>{
    const pacer=new FramePacer();
    pacer.limit=30;
    drawn(pacer,60);
    assert.ok(Math.abs(rate(drawn(pacer,60,60000))-30)<=0.2);
});
