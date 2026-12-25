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
    const context = vm.createContext({clearTimeout(){},postMessage:message=>messages.push(message),console:{error(){},warn(){}},WebAssembly,state,performance:{now:()=>0},FramePacer,TileBuilder,enterWorld,requestAnimationFrame:callback=>{state.nextFrame=callback;}});
    vm.runInContext(source+`\nclient={lobby_error(text){state.lobbyError=text;},disconnect(){state.disconnects++;},pointer(){state.inputs++;},compiling(){return false;},can_return(){return false;}};socket={close(){state.closed++;}};`,context);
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
            client.begin_world=scene=>{state.order.push(scene || 'original');state.scene=scene;};
            client.step_world=()=>{if (state.scene==='damaged') throw new Error('scene cache: Truncated');return '{"entered":true}';};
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
        client.begin_world=(scene,trace)=>{state.original=scene===undefined && trace===undefined;};client.step_world=()=>'{"entered":true}';
        client.loading_stats=()=>"{}";
        preparation={run:()=>Promise.reject(new Error("QuotaExceededError")),cancel(){}};
        loadWorld("23_24");
    `);
    assert.equal(state.original,true);
    assert.equal(messages.some(message=>message.type==='warning'),true);
    assert.equal(messages.some(message=>message.type==='entered'),true);
});

// The server refuses game files twice before it sends them.
const refusing=`
    state.waits=[];
    state.now=0;Date.now=()=>state.now;state.ends=[];
    var clearTimeout=id=>{if (id!==undefined && id===refusedEnd) refusedEnd=undefined;};
    var setTimeout=(task,delay)=>{if (delay>60000) {state.ends.push({task,delay});return state.ends.length;}
        state.waits.push(delay);if (state.leave) disconnected(new Error('closed'));Promise.resolve().then(task);};
    client.settings=()=>"{}";
    client.loading_stats=()=>"{}";
    state.runs=0;state.steps=0;
    const refuse=()=>Object.assign(new Error('refused'),{refused:true});
`;

test('a world whose files the server refuses to the preparation waits behind the loading screen',async()=>{
    const {state,messages,run}=worker();
    await run(refusing+`
        client.begin_world=scene=>{if (!scene) throw new Error('the original files are refused as well');};client.step_world=()=>'{"entered":true}';
        preparation={run:()=>++state.runs<3?Promise.reject(refuse()):Promise.resolve({scene:'s',trace:'t'}),cancel(){}};
        loadWorld("23_24");
    `);
    assert.equal(state.runs,3);
    assert.deepEqual(Array.from(state.waits.slice(0,2)),[5000,5000]);
    assert.equal(messages.filter(message=>message.type==='status' && /can't send a game file/.test(message.text)).length,2);
    assert.equal(messages.some(message=>message.type==='warning' || message.type==='disconnected'),false);
    assert.equal(messages.some(message=>message.type==='entered'),true);
});

test('a world with holes is not entered but installed again, from the same preparation',async()=>{
    const {state,messages,run}=worker();
    await run(refusing+`
        state.refused=false;
        client.world_refused=()=>state.refused;
        client.begin_world=()=>{state.refused=false;};
        client.step_world=()=>{if (++state.steps<3) {state.refused=true;throw 'refused';}return '{"entered":true}';};
        preparation={run:()=>{state.runs++;return Promise.resolve({scene:'s',trace:'t',hit:true});},cancel(){}};
        loadWorld("23_24");
    `);
    assert.equal(state.steps,3);
    assert.equal(state.runs,1);
    assert.equal(messages.some(message=>message.type==='entered'),true);
    assert.equal(messages.some(message=>message.type==='disconnected'),false);
});

test('waiting for a refused file ends some minutes after the first refusal, even in an attempt that never ends',async()=>{
    const {state,messages,run}=worker();
    await run(refusing+`
        client.begin_world=()=>{state.original=true;};
        preparation={run:()=>{state.runs++;state.now+=60000;return state.runs<3?Promise.reject(refuse()):new Promise((resolve,reject)=>{preparation.reject=reject;});},
            cancel(){preparation.reject?.(new Error('cancelled'));}};
        void loadWorld("23_24");
    `);
    await new Promise(resolve=>setImmediate(resolve));
    assert.equal(state.runs,3);
    assert.equal(messages.some(message=>message.type==='disconnected'),false);
    assert.equal(state.ends.at(-1).delay,4*60000,'counted from the first refusal');
    state.ends.at(-1).task();
    await new Promise(resolve=>setImmediate(resolve));
    assert.equal(state.runs,3);
    assert.equal(state.original,undefined);
    assert.equal(messages.filter(message=>message.type==='disconnected').length,1);
    assert.equal(messages.some(message=>message.type==='warning'),false);
    assert.match(messages.at(-1).text,/Log in again to retry/);
    assert.match(state.lobbyError,/Log in again to retry/);
    assert.equal(run('refusedEnd'),undefined);
    run('pendingBytes=8*1024*1024;');
    assert.throws(()=>run('keepForLater(new ArrayBuffer(1))'),/queue exceeded/);
    assert.throws(()=>run('refusedSince=1;keepForLater(new ArrayBuffer(1))'),/Log in again to retry/);
});

test('the time for a refused file starts with the first refusal and stops once the file or the world is there',async()=>{
    const {state,messages,run}=worker();
    await run(refusing+`
        client.begin_world=()=>{};client.step_world=()=>'{"entered":true}';
        preparation={run:()=>new Promise(resolve=>{state.resolve=resolve;}),cancel(){}};
        void loadWorld("23_24");
        refused(true);state.now+=60000;refused(false);
    `);
    assert.equal(state.ends.length,1);
    assert.equal(run('refusedEnd'),undefined);
    run('refused(true)');
    assert.equal(state.ends.at(-1).delay,4*60000);
    state.resolve({scene:'s',trace:'t'});
    await new Promise(resolve=>setImmediate(resolve));
    assert.equal(messages.some(message=>message.type==='entered'),true);
    assert.equal(run('refusedEnd'),undefined);
    assert.equal(run('refusedSince'),null);
    run('refused(true)');
    assert.equal(state.ends.length,2,'a neighbouring tile that is refused later ends nothing');
});

test('a map that can never be shown leads back to the login screen with the reason',()=>{
    const {state,messages,run}=worker();
    run(`
        client.frame=()=>{};client.settings_revision=()=>0;client.viewer_layout_revision=()=>0;client.game_cursor_request=()=>'0';client.crest_request=()=>undefined;client.audio_commands=()=>[];
        client.preferences=()=>'';client.saved_login=()=>'';client.frame_limit=()=>0;client.lobby_actions=()=>'[]';
        client.map_failure=()=>{const reason=state.reason;state.reason=undefined;return reason;};
        beginFrames('');state.nextFrame(1000);
    `);
    assert.equal(messages.some(message=>message.type==='disconnected'),false);
    state.reason="This map can't be loaded: gone";
    state.nextFrame(2000);
    assert.equal(messages.find(message=>message.type==='disconnected').text,"This map can't be loaded: gone");
    assert.equal(state.lobbyError,"This map can't be loaded: gone");
    assert.equal(run('failed'),false);
});

test('waiting for a refused file ends with the connection',async()=>{
    const {state,messages,run}=worker();
    await run(refusing+`
        state.leave=true;
        preparation={run:()=>{state.runs++;return Promise.reject(refuse());},cancel(){}};
        loadWorld("23_24");
    `);
    assert.equal(state.runs,1);
    assert.equal(messages.filter(message=>message.type==='disconnected').length,1);
    assert.equal(messages.some(message=>message.type==='entered'),false);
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
        client.settings_revision=()=>0;client.viewer_layout_revision=()=>0;
        client.game_cursor_request=()=>'0';
        client.crest_request=()=>undefined;client.audio_commands=()=>[];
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
        client.settings_revision=()=>0;client.viewer_layout_revision=()=>0;
        client.game_cursor_request=()=>'0';
        client.crest_request=()=>undefined;client.audio_commands=()=>[];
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
        client.begin_world=(scene,trace)=>{state.direct=scene===undefined && trace===undefined;};client.step_world=()=>'{"entered":true}';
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
        client.begin_world=()=>{state.installed=true;};client.step_world=()=>'{"entered":true}';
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

test('the seat of the last feed is waited for, and a server that stays full is told',async()=>{
    const {messages,state,run}=worker();
    run(station+`state.clock=0;var performance={now:()=>state.clock};const asks=fetch;
        setTimeout=(task,delay)=>{if (delay<5000) Promise.resolve().then(task);};
        fetch=async url=>state.full?(state.asked.push(url),state.clock+=1500,{ok:false,status:503}):asks(url);
        void watch("Tilda","/feed");`);
    await turn();
    state.full=true;
    run('void watch("Vexis","/feed");');
    await turn();
    assert.deepEqual(messages.map(message=>[message.type,message.name,message.reason]),[['onAir','Tilda',undefined],['offAir','Vexis','full']]);
    assert.equal(state.asked.length,8,'seven tries in ten seconds');
    // Whoever comes new to a full server hears it at once.
    const fresh=worker();
    fresh.run(station+'fetch=async()=>({ok:false,status:503});void watch("Tilda","/feed");');
    await turn();
    assert.equal(fresh.messages[0].reason,'full');
});

test('a click on somebody goes to the page, but only while watching',()=>{
    const {messages,run}=worker();
    run(`client.set_channels=names=>{client.names=names;};client.picked_channel=()=>{const name=client.names?.[0];client.names=undefined;return name;};
        onmessage({data:{type:'channels',names:['Vexis']}});onmessage({data:{type:'pointer',values:[]}});`);
    assert.equal(messages.length,0);
    run(`watching={name:'Tilda',abort:{abort(){}}};onmessage({data:{type:'channels',names:['Vexis']}});
        onmessage({data:{type:'pointer',values:[]}});onmessage({data:{type:'pointer',values:[]}});`);
    assert.equal(JSON.stringify(messages),'[{"type":"pick","name":"Vexis"}]');
    run(`globalThis.kept=client;client=undefined;onmessage({data:{type:'channels',names:['Aldric']}});onmessage({data:{type:'channels',names:['Corin']}});client=kept;`);
    assert.equal(JSON.stringify(run('earlyChannels')),'["Corin"]','the last list waits for the engine');
});

test('the engine learns how long the next feed took and who wants no camera flights',async()=>{
    const {state,run}=worker();
    run(station+`state.told=[];client.spectate=(waited,calm)=>{state.told.push([waited,calm]);};
        var performance={now:()=>state.clock ?? 0};const asks=fetch;fetch=async url=>{const answer=await asks(url);state.clock=(state.clock ?? 0)+700;return answer;};
        void watch("Tilda","/feed",true);`);
    await turn();
    run('void watch("Vexis","/feed");');
    await turn();
    assert.equal(JSON.stringify(state.told),'[[700,true],[700,false]]');
});

// As the engine does: whoever arrives waits, and takes over in a later frame.
const waitingRoom=`
    state.picture='Alba';
    client.game_receive=bytes=>{state.waiting=String.fromCharCode(...bytes);return '{"entered":false}';};
    client.leave_feed=client.abandon_feed=()=>{state.waiting=undefined;};
    client.frame=()=>{if (state.waiting) {state.picture=state.waiting;state.waiting=undefined;state.exchanged=true;}};
    client.exchanged=()=>{const was=Boolean(state.exchanged);state.exchanged=false;return was;};
    for (const name of ['settings_revision','viewer_layout_revision','frame_limit']) client[name]=()=>0;
    for (const name of ['saved_login','preferences','settings','viewer_layout','crest_request','game_cursor_request']) client[name]=()=>'';
    client.lobby_actions=client.performance_stats=()=>'[]';client.audio_commands=()=>[];
    beginFrames('');
`;
const letters=text=>[...text].map(letter=>letter.charCodeAt(0));
for (const [what,leave] of [
    ['another channel',({run,state})=>{run('const answer=fetch;fetch=()=>new Promise(()=>{});void watch("Cleo","/feed");');return state;}],
    ['no channel',({run})=>run('void watch("","/feed");')],
    ['the end of the feed',({state})=>state.feed.end()],
    ['an error in the feed',({run,state})=>{run("client.game_receive=()=>{throw new Error('damaged');};");state.feed.send([1]);}],
]) test(`whoever waits for the exchange never appears after ${what}`,async()=>{
    const context=worker(),{messages,state,run}=context;
    run(station+waitingRoom+'void watch("Bora","/feed");');
    await turn();
    state.feed.send(letters('Bora'));
    await turn();
    assert.equal(state.waiting,'Bora');
    leave(context);
    await turn();
    state.nextFrame(1000);
    assert.equal(state.picture,'Alba');
    assert.equal(messages.some(message=>message.type==='entered'),false);
});

// The engine asks for the map of the first one watched, which is still being prepared when the viewer goes on.
const farAway=station+`
    client.settings=()=>'{}';client.leave_feed=()=>{};client.abandon_feed=behind=>{(state.abandoned??=[]).push(behind);};client.loading_stats=()=>'{}';
    client.begin_world=()=>{state.begun=true;};client.step_world=()=>{state.stepped=true;return '{"entered":true}';};
    client.game_receive=bytes=>{state.received.push([...bytes]);return bytes[0]===1?'{"loadWorld":"23_24"}':'{}';};
    preparation={run:()=>new Promise(resolve=>{state.prepared=resolve;}),cancel(){state.cancelled=(state.cancelled??0)+1;}};
`;
for (const [what,next] of [
    ['a slow channel','fetch=()=>new Promise(()=>{});void watch("Cleo","/feed");'],
    ['a channel that is off the air','state.offline=true;void watch("Cleo","/feed");'],
    ['no channel','void watch("","/feed");'],
]) test(`a map that is loading for somebody never brings them into the picture after ${what}`,async()=>{
    const {messages,state,run}=worker();
    run(farAway+'void watch("Bora","/feed");');
    await turn();
    state.feed.send([1]);
    await turn();
    state.feed.send([2]);
    await turn();
    assert.equal(run('loading'),true);
    const before=state.cancelled;
    run(next);
    await turn();
    assert.equal(state.cancelled,before+1,'the preparation ends at once');
    state.prepared({scene:{},trace:{}});
    await turn();
    assert.deepEqual([state.begun,run('loading'),run('pendingPackets.length')],[undefined,false,0]);
    assert.equal(messages.some(message=>message.type==='entered'),false);
    assert.equal(JSON.stringify(state.received),'[[1]]');
});

for (const [what,setup] of [
    ['is being installed','enterWorld=async(client,file,current)=>{client.begin_world();await new Promise(resolve=>{state.goOn=resolve;});return current()?client.step_world():undefined;};'],
    ['is up but still compiles its shaders','client.compiling=()=>true;setTimeout=task=>{state.goOn=task;};'],
]) test(`the engine frees a world that ${what} when the viewer goes on`,async()=>{
    const {messages,state,run}=worker();
    run(farAway+setup+'void watch("Bora","/feed");');
    await turn();
    state.feed.send([1]);
    await turn();
    state.prepared({scene:{},trace:{}});
    await turn();
    assert.deepEqual([state.begun,run('loading')],[true,true]);
    assert.deepEqual([...state.abandoned],[false],'nothing to free at the first channel');
    run('client.compiling=()=>false;state.offline=true;void watch("Cleo","/feed");');
    state.goOn?.();
    await turn();await turn();
    assert.deepEqual([...state.abandoned],[false,true]);
    assert.equal(messages.some(message=>message.type==='entered'),false);
});

test('a map that is loading goes on when the feed only breaks off',async()=>{
    const {messages,state,run}=worker();
    run(farAway+'void watch("Bora","/feed");');
    await turn();
    state.feed.send([1]);
    await turn();
    state.feed.end();
    await turn();
    state.prepared({scene:{},trace:{}});
    await turn();
    assert.equal(messages.find(message=>message.type==='entered')?.name,'Bora');
    assert.deepEqual([...state.abandoned],[false],'nothing was freed under it');
});

test('the page hears of the next character when they take over the picture',async()=>{
    const {messages,state,run}=worker();
    run(station+waitingRoom+'void watch("Bora","/feed");');
    await turn();
    state.feed.send(letters('Bora'));
    await turn();
    const entered=()=>messages.filter(message=>message.type==='entered').map(message=>message.name);
    assert.deepEqual(entered(),[]);
    state.nextFrame(1000);state.nextFrame(2000);
    assert.deepEqual(entered(),['Bora']);
    assert.equal(state.picture,'Bora');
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

// A player in the world whose server the test takes down. `tick()` lets the time pass until the worker's next step.
function playing() {
    const context=worker();
    context.run(`
        state.now=1e6;state.calls=[];state.timers=[];
        Date.now=()=>state.now;state.chance=0;Math.random=()=>state.chance;
        var setTimeout=(task,delay)=>state.timers.push({task,delay});
        var clearTimeout=id=>{if (id) state.timers[id-1]=null;};
        var WebSocket=class {constructor(url){this.url=url;this.readyState=1;this.bufferedAmount=0;state.calls.push('open '+url);state.socket=this;}send(){}close(){}};
        WebSocket.OPEN=1;
        gateway='wss://x/gw';
        Object.assign(client,{
            can_return:()=>state.saved,
            overhear:bytes=>{if (bytes[0]===0x7e) state.saved=false;},
            prepare_return:()=>{state.calls.push('prepare');},
            return_login:()=>{state.calls.push('login');},
            login_receive:()=>state.answer(),
            game_receive:()=>state.answer(),
            game_start:()=>[],outgoing:()=>'[]',
        });
        state.saved=true;state.packet=new ArrayBuffer(2);
        connect(true);
        state.calls.length=0;
    `);
    const {state}=context;
    return {...context,
        tick() {
            const index=state.timers.findIndex(Boolean),timer=state.timers[index];
            if (!timer) return null;
            state.timers[index]=null;
            state.now+=timer.delay;
            timer.task();
            return timer.delay/1000;
        },
        hear(answer) {state.answer=()=>{if (answer instanceof Error) throw answer;return JSON.stringify(answer);};state.socket.onmessage({data:state.packet});},
        types:()=>context.messages.map(message=>message.type),
    };
}

test('after a restart the client logs in again until the server is open, and enters',()=>{
    const {state,messages,tick,hear,run,types}=playing();
    hear({closing:true});
    assert.deepEqual(messages.map(({type,announced})=>[type,announced]),[['returning',true]]);
    const waits=[tick()];
    state.socket.onerror();
    waits.push(tick());
    hear({notYet:true});
    waits.push(tick());
    assert.deepEqual(waits,[10,10,15]);
    assert.deepEqual([...state.calls],['prepare','login','open wss://x/gw/login','prepare','login','open wss://x/gw/login','prepare','login','open wss://x/gw/login']);
    hear({connectGame:true});
    assert.equal(state.calls.at(-1),'open wss://x/gw/game');
    hear({entered:true});
    assert.equal(types().at(-1),'entered');
    assert.equal(run('returning'),null);
    assert.equal(tick(),null,'nothing is left to do');
    assert.equal(state.disconnects,0);
});

test('a login refused on the way back is never tried again',()=>{
    const {state,tick,hear,types}=playing();
    state.socket.onclose();
    tick();
    hear(new Error('login refused (credentials): incorrect password'));
    assert.equal(state.lobbyError,'login refused (credentials): incorrect password');
    assert.equal(types().at(-1),'disconnected');
    assert.equal(tick(),null);
    assert.equal(state.calls.filter(call=>call==='login').length,1);
});

test('once sent away, a lost connection leads to the login screen',()=>{
    const {state,tick,types}=playing();
    state.saved=false;
    state.socket.onclose();
    assert.deepEqual(types(),['disconnected']);
    assert.equal(tick(),null);
});

test('a server that stays silent is asked again, and not for longer than a quarter of an hour',()=>{
    const {state,tick,types}=playing();
    const start=state.now;
    state.socket.onclose();
    let steps=0;
    while (tick()!==null) assert.ok(++steps<200);
    assert.equal(types().at(-1),'disconnected');
    const minutes=(state.now-start)/60000;
    assert.ok(minutes>=15 && minutes<17,`${minutes}`);
});

test('a player who is thrown out right after each return is left at the login screen',()=>{
    const {state,tick,hear,types}=playing();
    for (let i=0;i<3;i++) {
        state.socket.onclose();
        assert.equal(types().at(-1),'returning');
        tick();
        hear({connectGame:true});
        hear({entered:true});
    }
    state.socket.onclose();
    assert.equal(types().at(-1),'disconnected');
});

test('a tab that slept past the quarter of an hour does not log in when it wakes',()=>{
    const {state,tick,types}=playing();
    state.socket.onclose();
    state.now+=60*60*1000;
    tick();
    assert.equal(types().at(-1),'disconnected');
    assert.equal(state.calls.includes('login'),false);
});

test('not everybody comes back in the same second',()=>{
    const {state,tick}=playing();
    state.chance=.9;
    state.socket.onclose();
    assert.equal(tick(),14.5);
});

test('a kick that waits behind the loading world counts before the way back starts',()=>{
    for (const [opcode,type] of [[0x7e,'disconnected'],[0x26,'returning']]) {
        const {state,run,types}=playing();
        state.packet=new Uint8Array([opcode]).buffer;
        run('loading=true;socket.onmessage({data:Object.setPrototypeOf(state.packet,ArrayBuffer.prototype)});');
        state.socket.onclose();
        assert.equal(types().at(-1),type);
    }
});

test('the player can stop the way back and log in by hand',()=>{
    const {state,run,tick,types}=playing();
    state.socket.onclose();
    run('onmessage({data:{type:"stopReturning"}});');
    assert.equal(types().at(-1),'disconnected');
    assert.equal(tick(),null);
    assert.equal(state.calls.includes('login'),false);
});

test('everybody who gets the game files from us starts with sound, touch controls and viewers too',()=>{
    const {state,run}=worker();
    run(`
        state.sound=[];state.heeded=[];
        const begin=(name,data)=>{client.start_with_sound=()=>{state.sound.push(name);};client.heed_mute=()=>{state.heeded.push(name);};startingSound(data);};
        begin('hosted',{trusted:true});
        begin('streaming',{trusted:true,streaming:true});
        begin('own folder',{trusted:false});
    `);
    assert.deepEqual(Array.from(state.sound),['hosted','streaming']);
    assert.deepEqual(Array.from(state.heeded),['hosted','streaming','own folder']);
});

test('a connection lost while the world loads in steps drops the half of it and goes the way back',async()=>{
    const {state,messages,run}=playing();
    const pictures=[];
    globalThis.requestAnimationFrame=callback=>{pictures.push(callback);};
    try {
        const task=run(`
            state.saved=true;state.steps=0;
            tiles={cancel(){state.calls.push('tile cancelled');},poll(){}};
            client.settings=()=>'{}';
            client.begin_world=()=>{};
            client.step_world=()=>{state.steps++;};
            preparation={run:()=>Promise.resolve({scene:'scene',trace:'trace',hit:true}),cancel(){}};
            loadWorld('23_24');
        `);
        await new Promise(resolve=>setImmediate(resolve));
        assert.equal(state.steps,1);
        run('state.calls.length=0;lost(new Error("Connection closed"));');
        assert.deepEqual(Array.from(state.calls),['tile cancelled','prepare']);
        pictures.shift()();
        await task;
        assert.equal(state.steps,1);
        assert.equal(run('loading'),false);
        assert.equal(messages.at(-1).type,'returning');
        assert.equal(messages.some(message=>['entered','disconnected'].includes(message.type)),false);
    } finally {delete globalThis.requestAnimationFrame;}
});

test('a connection lost while the map is prepared ends the preparation',async()=>{
    const {state,messages,run}=playing();
    const task=run(`
        state.saved=true;
        client.settings=()=>'{}';
        client.begin_world=()=>{state.begun=true;};
        preparation={run:()=>new Promise((resolve,reject)=>{state.reject=reject;}),cancel(){state.reject?.(new Error('Preparation cancelled'));}};
        loadWorld('23_24');
    `);
    run('lost(new Error("Connection closed"));');
    await task;
    assert.equal(state.begun,undefined);
    assert.equal(messages.at(-1).type,'returning');
    assert.equal(messages.some(message=>message.type==='warning'),false);
});

test('a chosen crest file reaches the client with the kind that was asked for',()=>{
    const {state,run}=playing();
    run(`
        client.crest_file=(kind,bytes)=>{state.crest=[kind,bytes.length];};
        handle({type:'crestFile',kind:'insignia',bytes:new Uint8Array(12)});
    `);
    assert.deepEqual(Array.from(state.crest),['insignia',12]);
});

test('where a viewer put the windows leaves the worker apart from the settings of the game they play',()=>{
    const {messages,state,run}=worker();
    run(`
        client.frame=()=>{};client.settings_revision=()=>0;client.game_cursor_request=()=>'0';client.crest_request=()=>undefined;client.audio_commands=()=>[];
        client.preferences=()=>'';client.saved_login=()=>'';client.frame_limit=()=>0;client.stats=()=>'{}';client.lobby_stage=()=>'';client.lobby_command=()=>'';client.take_command=()=>'';
        state.revision=0;client.viewer_layout_revision=()=>state.revision;client.viewer_layout=()=>'small place 12 left 5 top 7';
        beginFrames('');
    `);
    const step=time=>{const frame=state.nextFrame;state.nextFrame=undefined;frame(time);};
    step(0);step(20);
    assert.equal(messages.filter(message=>message.type==='viewerLayout').length,0);
    state.revision=1;
    step(40);step(60);
    assert.deepEqual(messages.filter(message=>message.type==='viewerLayout').map(message=>message.text),['small place 12 left 5 top 7']);
    assert.equal(messages.filter(message=>message.type==='settings').length,0);
});

test('a new density of the screen reaches the engine with the size, for a viewer and for a player',()=>{
    for (const watching of ['','{name:"Somebody",abort:new AbortController()}']) {
        const {state,run}=worker();
        run(`canvas={};client.resize=(...size)=>{state.size=size;};${watching && `watching=${watching};`}`.replace('new AbortController()','{}'));
        run('onmessage({data:{type:"resize",width:1600,height:900,scale:1.5}})');
        assert.deepEqual([...state.size],[1600,900,1.5]);
    }
});

test('the last size of the page while the engine is made is applied once it is there, for a viewer and for a player',async()=>{
    for (const watch of ['','Somebody']) {
        const messages=[],calls=[];
        let made;
        const engine={create:(canvas,scale)=>{calls.push(['create',scale]);return new Promise(resolve=>{made=()=>resolve(new Proxy({resize:(...size)=>calls.push(['resize',...size]),compiling:()=>false},{get:(target,key)=>key==='then'?undefined:target[key] ?? (()=>0)}));});}};
        const context=vm.createContext({clearTimeout(){},setTimeout(){},postMessage:message=>messages.push(message),console:{error(){},warn(){}},WebAssembly,URL,performance:{now:()=>0},FramePacer,TileBuilder,enterWorld,requestAnimationFrame(){},
            loadEngine:async()=>({default:async()=>{},WebClient:engine,set_chronicle:()=>true,report_refusals(){}})});
        vm.runInContext(source.replace(/await import\(/,'await loadEngine(')+'\ncompiled=async()=>({});',context);
        const send=data=>{context.message={data};vm.runInContext('onmessage(message)',context);};
        const canvas={width:800,height:600};
        send({type:'start',canvas,scale:1,watch,preferences:'',settings:'{}'});
        while (!made) await new Promise(resolve=>setImmediate(resolve));
        send({type:'resize',width:900,height:700,scale:1});
        send({type:'resize',width:1600,height:1200,scale:2});
        assert.deepEqual(calls,[['create',1]]);
        made();
        for (let i=0;i<20 && !messages.some(message=>message.type==='engineReady');i++) await new Promise(resolve=>setImmediate(resolve));
        assert.deepEqual(messages.filter(message=>message.type==='error'),[]);
        assert.deepEqual(calls,[['create',1],['resize',1600,1200,2]]);
        assert.deepEqual([canvas.width,canvas.height],[1600,1200]);
    }
});
