import test from 'node:test';
import assert from 'node:assert/strict';
import {config} from './config.mjs';

test('a map to be prepared anew is not taken from the cache even if it could not be removed',async()=>{
    config.build='build';
    const hash='0123456789abcdef';
    const metadata={version:1,build:'build',dependencies:'manifest',paths:[],sceneHash:hash,traceHash:hash,sceneSize:5,traceSize:5};
    const contents={'metadata.json':JSON.stringify(metadata),scene:'scene',trace:'trace'};
    const refuse=async()=>{throw new Error('in use');};
    const entry={kind:'directory',removeEntry:refuse,async getFileHandle(name) {return {async getFile() {return new Blob([contents[name]]);}};}};
    const root={async *entries() {},removeEntry:refuse,async getDirectoryHandle() {return entry;}};
    Object.defineProperty(globalThis,'navigator',{configurable:true,value:{storage:{async getDirectory() {return {removeEntry:refuse,async getDirectoryHandle() {return root;}};}}}});
    globalThis.fetch=refuse;
    globalThis.onmessage=null;
    let answer;
    globalThis.postMessage=data=>{if (data.type!=='status') answer(data);};
    await import('./prepare-worker.js');
    const run=fresh=>new Promise(resolve=>{answer=resolve;globalThis.onmessage({data:{files:[],settings:'{}',tile:'22_22',trusted:true,fresh}});});
    assert.equal((await run(false)).hit,true);
    // It gets as far as the engine, which this test doesn't have.
    assert.equal((await run(true)).type,'error');
});
