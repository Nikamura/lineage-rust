import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import vm from 'node:vm';
import {FramePacer} from './frame-pacer.mjs';
import {TileBuilder} from './tile-builder.mjs';
import {enterWorld} from './world-load.mjs';

const source = readFileSync(new URL('./worker.js', import.meta.url), 'utf8').replace(/^(import .*;\n)+/,'').replaceAll('import.meta.url', '"http://localhost/worker.js"');
function worker() {
    const messages = [];
    const state = {disconnects:0,closed:0,inputs:0};
    const context = vm.createContext({postMessage:message=>messages.push(message),console:{error(){},warn(){}},WebAssembly,state,performance:{now:()=>0},FramePacer,TileBuilder,enterWorld,requestAnimationFrame:callback=>{state.nextFrame=callback;}});
    vm.runInContext(source+`\nclient={lobby_error(text){state.lobbyError=text;},disconnect(){state.disconnects++;},pointer(){state.inputs++;},compiling(){return false;}};socket={close(){state.closed++;}};`,context);
    return {messages,state,run:code=>vm.runInContext(code,context)};
}

test('a WASM trap stops access and retains the original error',()=>{
    const {messages,state,run}=worker();
    run('disconnected(new WebAssembly.RuntimeError("unreachable"));onmessage({data:{type:"pointer",values:[]}});failure(new Error("recursive use"));');
    assert.equal(state.disconnects,0);
    assert.equal(state.inputs,0);
    assert.equal(state.closed,1);
    assert.equal(messages.length,1);
    assert.match(messages[0].text,/unreachable/);
});

test('the Rust panic message takes precedence over the follow-up trap',()=>{
    const {messages,state,run}=worker();
    run('console.error("panicked at render.rs:10: validation failed");disconnected(new WebAssembly.RuntimeError("unreachable"));');
    assert.equal(messages[0].text,'panicked at render.rs:10: validation failed');
    assert.equal(state.disconnects,0);
});

test('an ordinary network disconnect still resets the client',()=>{
    const {messages,state,run}=worker();
    run('disconnected(new Error("Conexão encerrada"));');
    assert.equal(state.disconnects,1);
    assert.equal(state.closed,1);
    assert.equal(messages[0].type,'disconnected');
    assert.equal(state.lobbyError,'Conexão encerrada');
});

test('disconnect cancels preparation and discards queued packets',()=>{
    const {state,run}=worker();
    run('preparation={cancel(){state.cancelled=true;}};loading=true;pendingPackets=[new ArrayBuffer(4)];pendingBytes=4;disconnected(new Error("closed"));');
    assert.equal(state.cancelled,true);
    assert.equal(run('pendingPackets.length'),0);
    assert.equal(run('pendingBytes'),0);
    assert.equal(run('loading'),false);
});

test('late preparation cannot install a world after disconnect',async()=>{
    const {state,run}=worker();
    const task=run('client.settings=()=>"{}";client.begin_world=()=>{state.installed=true;};preparation={run:()=>new Promise(resolve=>{state.resolve=resolve;}),cancel(){}};loadWorld("23_24");');
    run('disconnected(new Error("closed"));state.resolve({scene:{},trace:{}});');
    await task;
    assert.equal(state.installed,undefined);
});

test('prepared entry installs before draining packets in arrival order',async()=>{
    const {state,run}=worker();
    const task=run(`
        state.order=[];
        client.settings=()=>"{}";
        client.begin_world=(scene,trace)=>{state.order.push(["install",scene,trace]);};
        client.step_world=()=>'{"entered":true}';
        client.loading_stats=()=>"{}";
        client.game_receive=bytes=>{state.order.push(["packet",bytes[0]]);return "{}";};
        preparation={run:()=>new Promise(resolve=>{state.resolve=resolve;}),cancel(){}};
        loadWorld("23_24");
    `);
    run('pendingPackets=[new Uint8Array([1]).buffer,new Uint8Array([2]).buffer];pendingBytes=2;state.resolve({scene:"scene",trace:"trace",hit:true,prepareMs:123});');
    await task;
    assert.deepEqual(JSON.parse(JSON.stringify(state.order)),[['install','scene','trace'],['packet',1],['packet',2]]);
    assert.equal(run('loading'),false);
});

test('a damaged prepared map is prepared anew once',async()=>{
    for (const again of ['Promise.resolve({scene:"new",trace:"new",hit:false})','Promise.reject(new Error("quota"))']) {
        const {state,messages,run}=worker();
        await run(`
            state.order=[];
            client.settings=()=>"{}";
            client.begin_world=scene=>{state.order.push(scene);state.scene=scene;};
            client.step_world=()=>{if (state.scene==='damaged') throw new Error('scene cache: Truncated');return '{"entered":true}';};
            client.finish_world=()=>{state.order.push('original');return '{"entered":true}';};
            client.loading_stats=()=>"{}";
            preparation={run:(tile,settings,neighbour,fresh)=>{state.order.push(Boolean(fresh));return fresh?${again}:Promise.resolve({scene:'damaged',trace:'damaged',hit:true});},cancel(){}};
            loadWorld("23_24");
        `);
        assert.deepEqual(Array.from(state.order),[false,'damaged',true,again.includes('new",hit')?'new':'original']);
        assert.equal(messages.some(message=>message.type==='entered'),true);
        assert.equal(messages.some(message=>message.type==='disconnected'),false);
    }
});

test('a freshly prepared map that is damaged ends the attempt',async()=>{
    const {state,messages,run}=worker();
    await run(`
        client.settings=()=>"{}";
        client.begin_world=()=>{throw new Error('scene cache: Truncated');};
        preparation={run:()=>{state.runs=(state.runs||0)+1;return Promise.resolve({scene:'damaged',trace:'damaged',hit:state.runs===1});},cancel(){}};
        loadWorld("23_24");
    `);
    assert.equal(state.runs,2);
    assert.equal(messages.at(-1).type,'disconnected');
});

test('disconnect ends the preparation of the next map tile',()=>{
    const {state,run}=worker();
    run('tiles={cancel(){state.cancelled=true;}};disconnected(new Error("closed"));');
    assert.equal(state.cancelled,true);
});

test('cache failure keeps the original load path available',async()=>{
    const {state,messages,run}=worker();
    await run(`
        client.settings=()=>"{}";
        client.finish_world=(scene,trace)=>{state.original=scene===undefined && trace===undefined;return '{"entered":true}';};
        client.loading_stats=()=>"{}";
        preparation={run:()=>Promise.reject(new Error("QuotaExceededError")),cancel(){}};
        loadWorld("23_24");
    `);
    assert.equal(state.original,true);
    assert.equal(messages.some(message=>message.type==='warning'),true);
    assert.equal(messages.some(message=>message.type==='entered'),true);
});

test('lobby transport sends native packets and closes only after logout is queued',()=>{
    const {state,messages,run}=worker();
    run(`
        var WebSocket={OPEN:1};
        state.order=[];
        socket={readyState:1,bufferedAmount:0,send:bytes=>state.order.push([...bytes]),close:()=>state.order.push('close')};
        client.lobby_actions=()=>JSON.stringify([{kind:'send',bytes:[1,2]},{kind:'back',packets:[[3,4]]}]);
        lobbyActions();
    `);
    assert.deepEqual(JSON.parse(JSON.stringify(state.order)),[[1,2],[3,4],'close']);
    assert.equal(messages.at(-1).type,'lobby');
});
test('lobby frames keep rendering during background preparation without reentering WASM',()=>{
    const {state,run}=worker();
    run(`
        client.frame=()=>{state.frames=(state.frames||0)+1;state.inFrame=false;};
        client.settings_revision=()=>0;
        client.game_cursor_request=()=>'0';
        client.audio_commands=()=>[];
        client.preferences=()=>'';
        client.saved_login=()=>'';
        client.frame_limit=()=>0;
        client.lobby_actions=()=>{if(state.inFrame) throw new Error('reentrant');return '[]';};
        loading=true;
        beginFrames('');
        state.inFrame=true;
        state.nextFrame(1000);
    `);
    assert.equal(state.frames,1);
    assert.equal(run('failed'),false);
    assert.equal(run('loading'),true);
});

test('a chosen frame limit is kept and leaves out frames of the screen',()=>{
    const {messages,state,run}=worker();
    run(`
        state.frames=0;
        state.limit=0;
        client.frame=()=>{state.frames++;};
        client.settings_revision=()=>0;
        client.game_cursor_request=()=>'0';
        client.audio_commands=()=>[];
        client.preferences=()=>'';
        client.saved_login=()=>'';
        client.lobby_actions=()=>'[]';
        client.frame_limit=()=>state.limit;
        beginFrames('');
    `);
    const second=()=>{state.frames=0;for (let i=0;i<120;i++) state.nextFrame(state.time=(state.time || 0)+1000/120);return state.frames;};
    assert.equal(second(),120);
    state.limit=60;
    second();
    assert.ok(Math.abs(second()-60)<=1);
    assert.deepEqual(JSON.parse(JSON.stringify(messages.filter(message=>message.type==='frameLimit'))),[{type:'frameLimit',value:60}]);
    run('onmessage({data:{type:"active",value:false}})');
    second();
    assert.ok(Math.abs(second()-15)<=1);
    run('onmessage({data:{type:"active",value:true}})');
    second();
    assert.ok(Math.abs(second()-60)<=1);
});

test('events that arrive while the client is busy wait until it is free',()=>{
    const {state,run}=worker();
    run(`
        const timers=[];
        globalThis.setTimeout=callback=>{timers.push(callback);};
        state.order=[];
        client=guarded({
            busy(){onmessage({data:{type:'pointer',values:[]}});reportStale();state.order.push('busy');},
            pointer(){state.order.push('pointer');},
            stale_paths(){state.order.push('stale');return '[]';},
        });
        client.busy();
        state.before=state.order.slice();
        while (timers.length) timers.shift()();
    `);
    assert.deepEqual(Array.from(state.before),['busy']);
    assert.deepEqual(Array.from(state.order),['busy','pointer']);
});

test('streamed world entry skips prepared files without a cache warning',async()=>{
    const {state,messages,run}=worker();
    await run(`
        client.finish_world=(scene,trace)=>{state.direct=scene===undefined && trace===undefined;return '{"entered":true}';};
        client.loading_stats=()=>"{}";
        loadWorld("23_24");
    `);
    assert.equal(state.direct,true);
    assert.equal(messages.some(message=>message.type==='warning'),false);
    assert.equal(messages.some(message=>message.type==='entered'),true);
    assert.equal(run('loading'),false);
});

// Starts to enter a world whose shaders are still compiling. `tick` lets one waiting timer go off.
async function compilingWorld() {
    const context=worker();
    const turn=()=>new Promise(resolve=>setImmediate(resolve));
    const task=context.run(`
        state.timers=[];
        globalThis.setTimeout=callback=>{state.timers.push(callback);};
        state.compiling=true;
        client.compiling=()=>state.compiling;
        client.finish_world=()=>{state.installed=true;return '{"entered":true}';};
        client.loading_stats=()=>"{}";
        client.game_receive=bytes=>{state.received=bytes[0];return "{}";};
        loadWorld("23_24");
    `);
    await turn();
    return {...context,task,tick:async()=>{context.state.timers.shift()();await turn();}};
}

test('a new world stays behind the loading screen until its shaders are compiled',async()=>{
    const {state,messages,run,task,tick}=await compilingWorld();
    run('pendingPackets.push(new Uint8Array([7]).buffer);');
    await tick();
    assert.equal(state.installed,true);
    assert.equal(run('loading'),true);
    assert.equal(state.received,undefined);
    assert.equal(messages.some(message=>message.type==='entered'),false);
    state.compiling=false;
    await tick();
    await task;
    assert.equal(run('loading'),false);
    assert.equal(state.received,7);
    assert.equal(messages.some(message=>message.type==='entered'),true);
});

test('a world whose shaders were still compiling is not entered after a disconnect',async()=>{
    const {state,messages,run,task,tick}=await compilingWorld();
    run('disconnected(new Error("closed"));');
    state.compiling=false;
    await tick();
    await task;
    assert.equal(messages.some(message=>message.type==='entered'),false);
    assert.equal(run('failed'),false);
});

test('a file that finishes downloading replaces the remote one for the engine and the next preparation, even while loading',()=>{
    const {state,run}=worker();
    run('client.replace_file=(name,file)=>{state.replaced=[name,file];};globalThis.shared=[["client/Maps/A.unr",{url:"a"}],["client/Maps/B.unr",{url:"b"}]];setMounted(shared);loading=true;onmessage({data:{type:"upgrade",name:"maps/a.unr",file:"local"}});');
    assert.deepEqual([...state.replaced],['maps/a.unr','local']);
    assert.equal(run('shared[0][1]'),'local');
    assert.equal(run('shared[1][1].url'),'b');
});

test('the game files can arrive after the engine started',async()=>{
    const {run}=worker();
    run('client=undefined;onmessage({data:{type:"files",files:[],gateway:"wss://x/gw"}});');
    assert.equal((await run('delivered')).gateway,'wss://x/gw');
});

test('only a computer with our game files starts with sharp textures',()=>{
    const {state,run}=worker();
    run(`
        state.sharp=[];
        const start=(name,data,view)=>{client.start_sharp=()=>{state.sharp.push(name);};mobileView=view;startingOptions(data);};
        start('computer',{trusted:true,streaming:false});
        start('touch controls',{trusted:true,streaming:false},[3,0,0,0,0]);
        start('streaming',{trusted:true,streaming:true});
        start('own folder',{trusted:false,streaming:false});
    `);
    assert.deepEqual(Array.from(state.sharp),['computer']);
});

test('the game starts even if its options cannot be changed',()=>{
    const {run}=worker();
    run(`console.warn=()=>{};client.start_sharp=()=>{throw new Error('no option.ini');};startingOptions({trusted:true,streaming:false});`);
    assert.equal(run('failed'),false);
});

// A server whose feeds end when told to. `next()` waits for the worker to ask for one.
const station=`
    state.asked=[];state.spectated=0;state.received=[];
    client.spectate=()=>{state.spectated++;};
    client.game_receive=bytes=>{state.received.push([...bytes]);return '{}';};
    client.outgoing=()=>'[]';
    var setTimeout=(task,delay)=>{if (delay>=5000) state.retry=task; else queueMicrotask(task);};
    var AbortController=class {constructor(){this.signal={};}abort(){this.signal.aborted=true;}};
    var fetch=async url=>{
        state.asked.push(url);
        const chunks=[],waiting=[];
        const push=value=>waiting.length?waiting.shift()(value):chunks.push(value);
        state.feed={send:bytes=>push({value:new Uint8Array(bytes)}),end:()=>push({done:true})};
        return {ok:!state.offline,status:state.offline?404:200,body:{getReader:()=>({cancel:async()=>push({done:true}),read:()=>chunks.length?Promise.resolve(chunks.shift()):new Promise(resolve=>waiting.push(resolve))})}};
    };
`;
const turn=()=>new Promise(resolve=>setImmediate(resolve));

test('a spectator feeds the client, answers nothing and tunes in again when the signal is lost',async()=>{
    const {messages,state,run}=worker();
    run(station+'void watch("Tilda","/feed");');
    await turn();
    assert.deepEqual([...state.asked],['/feed?name=Tilda']);
    state.feed.send([1,2]);
    await turn();
    assert.equal(JSON.stringify(state.received),'[[1,2]]');
    state.feed.end();
    await turn();
    assert.deepEqual(messages.map(message=>[message.type,message.reason]),[['onAir',undefined],['offAir','lost']]);
    state.offline=true;
    state.retry();
    await turn();
    assert.equal(messages.at(-1).reason,'offline');
    assert.equal(state.spectated,1,'the last picture stays until there is a new one');
    state.offline=false;
    state.retry();
    await turn();
    assert.equal(messages.at(-1).type,'onAir');
    assert.equal(state.spectated,2);
});

test('changing the channel drops what the old one still sends',async()=>{
    const {state,run}=worker();
    run(station+'void watch("Tilda","/feed");');
    await turn();
    const old=state.feed;
    run('void watch("Vexis","/feed");');
    await turn();
    old.send([9]);
    state.feed.send([1]);
    await turn();
    assert.deepEqual([...state.asked],['/feed?name=Tilda','/feed?name=Vexis']);
    assert.equal(JSON.stringify(state.received),'[[1]]');
});

test('a world that fails to load for a spectator retunes instead of opening the lobby',async()=>{
    const {messages,state,run}=worker();
    run(station+'void watch("Tilda","/feed");');
    await turn();
    run('disconnected(new Error("bad map"));');
    await turn();
    assert.equal(state.disconnects,0);
    assert.equal(messages.at(-1).type,'offAir');
});

test('the page hears once when a world starts to load and once when it is there',()=>{
    const {messages,run}=worker();
    run('loading=true;reportLoading();reportLoading();loading=false;reportLoading();reportLoading();');
    assert.deepEqual(messages.map(({type,value})=>[type,value]),[['gameLoading',true],['gameLoading',false]]);
});

test('the character screen counts as loading while it waits for files',()=>{
    const {messages,run}=worker();
    run('globalThis.waits=true;client.waits_for_files=()=>waits;reportLoading();choosing=true;reportLoading();waits=false;reportLoading();waits=true;reportLoading();disconnected(new Error("gone"));reportLoading();');
    assert.deepEqual(messages.filter(message=>message.type==='gameLoading').map(message=>message.value),[true,false,true,false]);
});
