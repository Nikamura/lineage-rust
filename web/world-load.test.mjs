import test from 'node:test';
import assert from 'node:assert/strict';
import {enterWorld} from './world-load.mjs';

const prepared={scene:'scene',trace:'trace'};

// An engine that needs `steps` steps to load a world.
function engine(steps) {
    const calls=[];
    return {calls,begin_world:(...files)=>{calls.push(files);},step_world(milliseconds) {
        calls.push(milliseconds);
        return --steps?undefined:'entered';
    },finish_world(...files) {calls.push(['at once',...files]);return 'entered';}};
}

test('a prepared world is loaded a little for each picture',async()=>{
    const client=engine(3);
    let pictures=0;
    assert.equal(await enterWorld(client,prepared,()=>true,async()=>{pictures++;return true;}),'entered');
    assert.deepEqual(client.calls,[['scene','trace'],24,24,24]);
    assert.equal(pictures,2);
});

test('a page that draws nothing loads the world in long steps',async()=>{
    const client=engine(3);
    await enterWorld(client,prepared,()=>true,async()=>false);
    assert.deepEqual(client.calls,[['scene','trace'],24,1000,1000]);
});

test('a world that nobody has prepared is loaded at once',async()=>{
    const client=engine(3);
    assert.equal(await enterWorld(client,undefined,()=>true),'entered');
    assert.deepEqual(client.calls,[['at once']]);
});

test('nothing more is loaded for a player who has left',async()=>{
    const client=engine(3);
    let here=true;
    assert.equal(await enterWorld(client,prepared,()=>here,async()=>{here=false;return true;}),undefined);
    assert.deepEqual(client.calls,[['scene','trace'],24]);
});
