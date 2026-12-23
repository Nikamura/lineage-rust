import test from 'node:test';
import assert from 'node:assert/strict';
import {upgrade,upgradeOrder,Gate} from './upgrade.mjs';

const remote=(name,size)=>[`client/${name}`,{url:`https://cdn.test/${name}`,size,sha256:'ab12'}];
const local=name=>[`client/${name}`,new File([new Uint8Array(1)],name)];

function memoryCache() {
    const map=new Map();
    return {
        async match(key) {const stored=map.get(key);return stored?new Response(stored.slice()):undefined;},
        async put(key,response) {map.set(key,new Uint8Array(await response.arrayBuffer()));},
        async delete(key) {return map.delete(key);},
        async keys() {return [...map.keys()].map(url=>({url}));},
    };
}

const files=()=>[remote('Maps/22_22.unr',4),remote('Sounds/b.uax',2),local('system/a.ini'),remote('Animations/x.ukx',3),remote('Sounds/a.uax',1),remote('Other/z.bin',1)];
const fetcher=async url=>new Response(new Uint8Array(Number(url.endsWith('22_22.unr')?4:url.includes('b.uax')?2:url.includes('x.ukx')?3:1)));

test('só entradas remotas sobem, por prioridade de pasta e depois por tamanho',()=>{
    assert.deepEqual(upgradeOrder(files()).map(([name])=>name),['client/Sounds/a.uax','client/Sounds/b.uax','client/Animations/x.ukx','client/Maps/22_22.unr','client/Other/z.bin']);
});

test('cada arquivo baixado é entregue ao motor com o caminho relativo',async()=>{
    const sent=[];
    const result=await upgrade(files(),{cache:memoryCache(),fetcher,send:(name,file)=>sent.push([name,file.size])});
    assert.deepEqual(sent.map(([name])=>name).sort(),['Animations/x.ukx','Maps/22_22.unr','Other/z.bin','Sounds/a.uax','Sounds/b.uax']);
    assert.equal(result.files,5);
    assert.equal(result.bytes,11);
});

test('o orçamento de bytes interrompe a subida',async()=>{
    const sent=[];
    const result=await upgrade(files(),{cache:memoryCache(),fetcher,concurrency:1,budgetBytes:3,send:name=>sent.push(name)});
    assert.deepEqual(sent,['Sounds/a.uax','Sounds/b.uax']);
    assert.equal(result.bytes,3);
});

test('downloads that run at the same time stay within the budget together',async()=>{
    const all=files(),urgent=new Set(all.map(([name])=>name.slice(name.indexOf('/')+1).toLowerCase()));
    const asked=[];
    const result=await upgrade(all,{cache:memoryCache(),urgent,fetcher:async(url,options)=>{asked.push(url);return fetcher(url,options);},budgetBytes:3,send:()=>{}});
    // The smallest first: 1 + 1, and the next one has 2.
    assert.equal(asked.length,2);
    assert.equal(result.bytes,2);
});

test('falha de rede em um arquivo não impede os outros',async()=>{
    const sent=[];
    const flaky=async url=>url.includes('a.uax')?new Response('',{status:500}):fetcher(url);
    await upgrade(files(),{cache:memoryCache(),fetcher:flaky,pause:0,send:name=>sent.push(name)});
    assert.ok(!sent.includes('Sounds/a.uax'));
    assert.equal(sent.length,4);
});

test('the first sets go ahead of the folder priority, smallest file first',()=>{
    const first=[new Set(['other/z.bin']),new Set(['maps/22_22.unr','sounds/b.uax'])];
    assert.deepEqual(upgradeOrder(files(),first).map(([name])=>name),['client/Other/z.bin','client/Sounds/b.uax','client/Maps/22_22.unr','client/Sounds/a.uax','client/Animations/x.ukx']);
});

const settle=()=>new Promise(resolve=>setTimeout(resolve,20));

test('a closed gate holds the downloads back, but not what the cache has',async()=>{
    const cache=memoryCache();
    await cache.put('https://cdn.test/Animations/x.ukx?v=ab12',new Response(new Uint8Array(3)));
    const sent=[],asked=[],gate=new Gate(false);
    const running=upgrade(files(),{cache,gate,fetcher:async url=>{asked.push(url);return fetcher(url);},send:name=>sent.push(name)});
    await settle();
    assert.deepEqual([sent,asked],[['Animations/x.ukx'],[]]);
    gate.reopen();
    const result=await running;
    assert.equal(result.files,5);
    assert.equal(result.bytes,11);
    assert.equal(asked.length,4);
    assert.equal(new Set(sent).size,5);
});

test('closing the gate stops the running downloads, which start again when it opens',async()=>{
    const sent=[],gate=new Gate();
    let asked=0,stopped=0,hang=true;
    const slow=(url,{signal})=>{
        asked++;
        return hang?new Promise((_,reject)=>signal.addEventListener('abort',()=>{stopped++;reject(signal.reason);})):fetcher(url);
    };
    const running=upgrade(files(),{cache:memoryCache(),gate,fetcher:slow,send:name=>sent.push(name)});
    await settle();
    assert.equal(asked,3);
    gate.close();
    await settle();
    assert.deepEqual([asked,stopped,sent.length],[3,3,0]);
    hang=false;
    gate.reopen();
    assert.equal((await running).files,5);
    assert.equal(asked,3+5);
});

test('a lost connection delays a file and a missing one is left out',async()=>{
    let offline=6;
    const asked=[];
    const flaky=async url=>{
        asked.push(url);
        if (offline-->0) throw new TypeError('Failed to fetch');
        return url.includes('z.bin')?new Response('',{status:404}):fetcher(url);
    };
    const result=await upgrade(files(),{cache:memoryCache(),fetcher:flaky,pause:1,send:()=>{}});
    assert.equal(result.files,4);
    assert.equal(asked.length,6+5);
});

test('without a network only a few requests go out, and a file is given up in the end',async()=>{
    let asked=0;
    const result=await upgrade(files(),{cache:memoryCache(),pause:0,fetcher:async()=>{asked++;throw new TypeError('Failed to fetch');},send:()=>{}});
    assert.deepEqual([result.files,asked],[0,5*8]);
});

test('a connection lost in the middle of a file delays it too',async()=>{
    const cache=memoryCache(),{put}=cache;
    let cuts=2;
    cache.put=async(...entry)=>{
        if (cuts-->0) throw new DOMException('Cache.put() encountered a network error','NetworkError');
        return put(...entry);
    };
    assert.equal((await upgrade(files(),{cache,fetcher,pause:1,send:()=>{}})).files,5);
});

test('the urgent files are asked for together, and the others only once they are there',async()=>{
    const asked=[],waiting=[];
    const running=upgrade(files(),{cache:memoryCache(),concurrency:1,urgent:new Set(['maps/22_22.unr','other/z.bin']),send:()=>{},fetcher:url=>{
        asked.push(url.split('/').pop());
        return asked.length>2?fetcher(url):new Promise(resolve=>waiting.push(()=>resolve(fetcher(url))));
    }});
    await settle();
    assert.deepEqual(asked,['z.bin','22_22.unr']);
    waiting[0]();
    await settle();
    assert.equal(asked.length,2);
    waiting[1]();
    assert.equal((await running).files,5);
    assert.deepEqual(asked.slice(2),['a.uax','b.uax','x.ukx']);
});

test('a big urgent file comes in parts and is stored whole',async()=>{
    const size=9*1048576,body=Uint8Array.from({length:size},(_,index)=>index>>>16);
    const big=remote('SysTextures/effects.utx',size),cache=memoryCache(),asked=[];
    let sent;
    const parts=async(url,{headers})=>{
        asked.push(headers.Range);
        const [from,to]=headers.Range.slice(6).split('-').map(Number);
        return new Response(body.slice(from,to+1),{status:206});
    };
    const result=await upgrade([big],{cache,urgent:new Set(['systextures/effects.utx']),fetcher:parts,send:(name,file)=>{sent=file;}});
    assert.deepEqual(asked,['bytes=0-4194303','bytes=4194304-8388607','bytes=8388608-9437183']);
    assert.equal(result.bytes,size);
    assert.ok(Buffer.from(await sent.arrayBuffer()).equals(Buffer.from(body)));
    assert.equal((await (await cache.match('https://cdn.test/SysTextures/effects.utx?v=ab12')).blob()).size,size);
});

test('a new spell file gets its place even if the cache alone would fill the budget',async()=>{
    const cache=memoryCache();
    await upgrade([remote('Maps/22_22.unr',4)],{cache,fetcher,send:()=>{}});
    const sent=[];
    await upgrade([remote('Maps/22_22.unr',4),remote('Animations/x.ukx',3)],{cache,urgent:new Set(['animations/x.ukx']),fetcher,budgetBytes:4,send:name=>sent.push(name)});
    assert.deepEqual(sent,['Animations/x.ukx']);
});

test('when one part of a big file fails, the others stop before it is asked for again',async()=>{
    const size=9*1048576;
    const running=new Set();
    let first=true;
    const flaky=async(url,{headers,signal})=>{
        const [from,to]=headers.Range.slice(6).split('-').map(Number);
        if (first) {
            if (from) {first=false;throw new TypeError('Failed to fetch');}
            running.add(from);
            await new Promise((_,reject)=>signal.addEventListener('abort',()=>{running.delete(from);reject(signal.reason);}));
        }
        return new Response(new Uint8Array(to-from+1),{status:206});
    };
    let sent;
    await upgrade([remote('SysTextures/Effects.utx',size)],{cache:memoryCache(),urgent:new Set(['systextures/effects.utx']),fetcher:flaky,pause:5,send:(name,file)=>{sent=file;}});
    assert.equal(sent.size,size);
    assert.equal(running.size,0);
});

test('a cut answer that looks complete is asked for again, but not without end',async()=>{
    const asked=[],sent=[];
    const cut=async url=>{
        asked.push(url.split('/').pop());
        return new Response(url.endsWith('once.utx') && asked.filter(name=>name==='once.utx').length>1?'1234':'12');
    };
    const cache=memoryCache();
    await upgrade([remote('Textures/once.utx',4),remote('Textures/shorter.utx',4)],{cache,fetcher:cut,pause:1,send:name=>sent.push(name)});
    assert.deepEqual(sent,['Textures/once.utx']);
    assert.deepEqual(asked.sort(),['once.utx','once.utx','shorter.utx','shorter.utx','shorter.utx']);
    assert.equal(await cache.match('https://cdn.test/Textures/shorter.utx?v=ab12'),undefined);
});
