import {Preparation} from './preparation-cache.mjs';
import {FramePacer} from './frame-pacer.mjs';
import {TileBuilder} from './tile-builder.mjs';
import {enterWorld} from './world-load.mjs';
import {FlagList} from './flags.mjs';

Error.stackTraceLimit=200;
let client;
const pacer=new FramePacer();
let mobileView, keyboardRects;
let earlySize=null;             // The last size the page had while the engine was being made.
let earlyChannels=null;         // The same for whom a viewer can click.
let preparation;
let flags;
let tiles;
let mountedFiles=[];
let mountedIndex=new Map();
function setMounted(files) {
    mountedFiles=files;
    mountedIndex=new Map(files.map(([path],index)=>[path.slice(path.indexOf('/')+1).toLowerCase(),index]));
}
// The array is shared with the preparation, which would otherwise download the file again.
function replaceMounted(name,file) {
    const index=mountedIndex.get(name.toLowerCase());
    if (index!==undefined) mountedFiles[index]=[mountedFiles[index][0],file];
}
let deliverFiles;
const delivered=new Promise(resolve=>{deliverFiles=resolve;});
let preparationArgs=null;
let refreshWaiter=null;
const staleError=error=>error?.name==='NotReadableError' || /state had changed|NotReadable|could not be read/i.test(String(error?.message ?? error));
let loading=false;
let choosing=false;   // The character screen is open.
let gameLoading=false;
let loadEpoch=0;
let pendingPackets=[];
let pendingBytes=0;
let refusedSince=null;   // When the server first refused a file of the world that is loading.
let refusedEnd;
const REFUSED="The server can't send a game file right now. The game goes on once it does.";
const GIVEN_UP="The server still can't send a game file. Log in again to retry, or reload the page.";
const REFUSED_PAUSE=5000;
const REFUSED_LIMIT=5*60*1000;

// What the server sends while a world loads waits until the player is there.
function keepForLater(packet) {
    if (pendingBytes+packet.byteLength>8*1024*1024) throw new Error(refusedSince!==null?GIVEN_UP:'Incoming queue exceeded while loading');
    pendingPackets.push(packet);pendingBytes+=packet.byteLength;
}

// Some minutes after the first refusal the world is given up, before too much has piled up of what happens in it meanwhile.
// Once the file has come, loading may take its time. Should the attempt fail after all, the minutes count from the first refusal.
function refused(on) {
    clearTimeout(refusedEnd);
    if (!on || !loading) return;
    refusedSince??=Date.now();
    const epoch=loadEpoch;
    refusedEnd=setTimeout(()=>idle(()=>{if (loading && epoch===loadEpoch) disconnected(new Error(GIVEN_UP));}),refusedSince+REFUSED_LIMIT-Date.now());
}

function endRefusals() {
    refused(false);
    refusedSince=null;
}

function cancelPreparation() {
    loadEpoch++;
    loading=false;
    endRefusals();
    pendingPackets=[];
    pendingBytes=0;
    preparation?.cancel();
}

// The page pauses its background download while the game loads a world or the people of the character screen.
function reportLoading() {
    if (failed) return;
    const value=loading || (choosing && client.waits_for_files());
    if (value===gameLoading) return;
    gameLoading=value;
    postMessage({type:'gameLoading',value});
}

let failed = false;
let panicReason;
const reportError = console.error.bind(console);
console.error = (...values) => {
    const message = values.filter(value => typeof value === 'string').join(' ');
    if (!panicReason && message.includes('panicked at')) panicReason = message;
    reportError(...values);
};
let canvas;
let cursorRequest;
let socket;
let gateway;
let gameConnected = false;
const status = text => postMessage({ type: 'status', text });
const stage = (op,key,detail) => postMessage({type:'stage',op,key,detail});
const failure = error => {
    if (failed) return;
    failed = true;
    tiles?.cancel();
    cancelPreparation();
    const previous = socket;
    socket = null;
    gameConnected = false;
    client = null;
    if (previous) previous.close();
    postMessage({ type: 'error', text: panicReason || String(error?.stack || error?.message || error) });
};

// ?watch=Name: plays the feed of somebody else's game (server: custom/LiveMap/BotTv.java). Nothing is ever sent back.
let watching;
let started=false;
let channel;   // The last one asked for, which may change while the engine is still starting.
// Whoever is only on their way into the picture stays out of it: the old one stands until the next feed.
const leaveFeed=()=>idle(()=>client?.leave_feed?.());
// The server frees the seat of a feed left behind only when it next writes to it. Until then somebody who changes channels
// quickly can take all seats of their address by themselves, which isn't worth a message.
const SEAT_FREED=10000;
let leftAt=-Infinity;
async function watch(name,url,calm) {
    if (watching?.seated) leftAt=performance.now();
    watching?.abort.abort();
    // A map still loading for them would end in their picture, under the name of the next channel.
    const behind=loading;
    cancelPreparation();
    idle(()=>client?.abandon_feed?.(behind));
    const mine=watching={abort:new AbortController(),url,name};
    if (!name) return;
    const current=()=>watching===mine && !failed,since=performance.now();
    while (current()) {
        let reason='lost';
        try {
            const feed=await fetch(`${url}?name=${encodeURIComponent(name)}`,{signal:mine.abort.signal,cache:'no-store'});
            if (!feed.ok) {
                reason=feed.status===404?'offline':feed.status===503?'full':'lost';
                if (reason==='full' && performance.now()-leftAt<SEAT_FREED) {
                    await new Promise(resolve=>setTimeout(resolve,1000));
                    continue;
                }
            } else {
                mine.seated=true;
                await settled();
                if (!current()) return;
                cancelPreparation();
                client.spectate(performance.now()-since,Boolean(calm));
                postMessage({type:'onAir',name});
                const reader=feed.body.getReader();
                mine.retune=()=>reader.cancel().catch(()=>{});
                for (;;) {
                    const {done,value}=await reader.read();
                    await settled();
                    if (!current()) return;
                    if (done) break;
                    if (loading) {
                        keepForLater(value);
                    } else receive(value,true);
                }
            }
        } catch (error) {
            if (!current()) return;
            if (panicReason || error instanceof WebAssembly.RuntimeError) {failure(error);return;}
            console.warn('Feed:',error.message || error);
        }
        leaveFeed();
        postMessage({type:'offAir',name,reason});
        await new Promise(resolve=>setTimeout(resolve,5000));
    }
}

// The way back into the world after a lost connection. A wrong password ends it.
const WAITS=[10,10,15,20,30];   // Seconds. The server needs a minute or two, and should be gone before the first try.
const SPREAD=.5;                // By chance up to so much longer, so that not everybody comes at once.
const PATIENCE=15*60*1000;
const ATTEMPT_LIMIT=30000;
const SETTLED=60000;            // Back for so long, the next loss starts over.
const RETURNS=3;                // More often in a row, something throws the player out each time.
let returning=null;             // {announced,since,tries,returns,timer}
let returned=null;              // The last one that worked, with the time.
function lost(error,announced=false) {
    if (!client || failed || watching || panicReason) {disconnected(error);return;}
    try {
        // A kick may still wait behind the loading world.
        for (const packet of pendingPackets) client.overhear(new Uint8Array(packet));
        if (!client.can_return()) {disconnected(error);return;}
        const now=Date.now();
        if (!returning) returning=returned && now-returned.at<SETTLED?returned:{since:now,tries:0,returns:0};
        if (announced) returning.announced=true;
        if (now-returning.since>PATIENCE || returning.returns>=RETURNS) {disconnected(error);return;}
        cancelPreparation();
        tiles?.cancel();
        choosing=false;
        const previous=socket;
        socket=null;
        gameConnected=false;
        previous?.close();
        client.prepare_return();
        const wait=WAITS[Math.min(returning.tries++,WAITS.length-1)];
        returnAfter(wait*1000*(1+SPREAD*Math.random()),()=>{
            // The timer of a sleeping tab can ring hours late.
            if (Date.now()-returning.since>PATIENCE) {disconnected(error);return;}
            client.return_login();
            connect(false);
            returnAfter(ATTEMPT_LIMIT,()=>lost(new Error('The server did not answer')));
        });
        postMessage({type:'returning',announced:Boolean(returning.announced)});
    } catch (failed) {disconnected(failed);}
}
function returnAfter(delay,task) {
    clearTimeout(returning.timer);
    const mine=returning.timer=setTimeout(()=>idle(()=>{
        if (returning?.timer!==mine) return;
        try {task();} catch (error) {disconnected(error);}
    }),delay);
}
function endReturn() {
    if (returning) clearTimeout(returning.timer);
    returning=null;
}

function disconnected(error) {
    endReturn();
    cancelPreparation();
    choosing=false;
    if (watching && !panicReason && !(error instanceof WebAssembly.RuntimeError)) {
        console.warn('Feed:',error.message || error);
        watching.retune?.();
        return;
    }
    const previous = socket;
    socket = null;
    gameConnected = false;
    if (previous) previous.close();
    if (panicReason || error instanceof WebAssembly.RuntimeError || String(error?.message || error).includes('recursive use')) {
        failure(error);
        return;
    }
    tiles?.cancel();
    try { client.disconnect(); client.lobby_error(String(error.message || error)); } catch (cleanupError) { failure(panicReason ? cleanupError : error); return; }
    postMessage({type:'disconnected',text:String(error.message || error)});
}

function send(bytes) {
    if (!socket || socket.readyState !== WebSocket.OPEN) throw new Error('Connection unavailable');
    if (socket.bufferedAmount + bytes.length > 1024 * 1024) {
        socket.close();
        throw new Error('Slow connection: send queue exceeded');
    }
    socket.send(new Uint8Array(bytes));
}

function flush() {
    if (gameConnected && socket?.readyState === WebSocket.OPEN) for (const bytes of JSON.parse(client.outgoing())) send(bytes);
}

function connect(game) {
    if (socket) { const previous = socket; socket = null; previous.close(); }
    gameConnected = game;
    const current = new WebSocket(`${gateway}/${game ? 'game' : 'login'}`);
    current.binaryType = 'arraybuffer';
    socket = current;
    current.onopen = () => idle(() => {
        if (current !== socket || !game) return;
        try { send(client.game_start()); } catch (error) { disconnected(error); }
    });
    current.onerror = () => idle(() => { if (current === socket) lost(new Error('Could not connect to the gateway')); });
    current.onclose = () => idle(() => { if (current === socket) lost(new Error('Connection closed')); });
    current.onmessage = ({data}) => idle(() => {
        if (current !== socket) return;
        try {
            if (!(data instanceof ArrayBuffer)) throw new Error('Gateway sent a non-binary message');
            if (game && loading) {
                keepForLater(data);
                return;
            }
            receive(data,game);
        } catch (error) { disconnected(error); }
    });
}

function lobbyActions() {
    for (const action of JSON.parse(client.lobby_actions())) {
        if (action.kind==='connect') connect(false);
        else if (action.kind==='send') send(action.bytes);
        else if (action.kind==='back' || action.kind==='exit') {
            for (const bytes of action.packets) if (socket?.readyState===WebSocket.OPEN) send(bytes);
            const previous=socket;socket=null;gameConnected=false;choosing=false;
            previous?.close();
            postMessage({type:action.kind==='exit'?'exit':'lobby'});
        }
    }
}

function applyResult(result) {
    for (const bytes of result.outgoing || []) send(bytes);
    if (result.servers) postMessage({type:'lobby'});
    if (result.characters) {endReturn();choosing=true;postMessage({type:'lobby'});}
    if (result.entered) {
        if (returning) returned={...returning,returns:returning.returns+1,announced:false,at:Date.now()};
        endReturn();
        choosing=false;postMessage({type:'entered',name:watching?.name});
    }
    if (result.connectGame) connect(true);
    else flush();
}

function receive(data,game) {
    const result=JSON.parse(game?client.game_receive(new Uint8Array(data)):client.login_receive(new Uint8Array(data)));
    if (result.notYet) {lost(new Error('The server is not open yet'));return;}
    applyResult(result);
    if (result.closing) {lost(new Error('Connection closed'),true);return;}
    if (result.loadWorld) {
        if (returning) clearTimeout(returning.timer);
        void loadWorld(result.loadWorld);
    }
}

function reportStale() {
    if (!client || failed || depth>0 || deferred.length) return;
    try {
        const paths=JSON.parse(client.stale_paths());
        if (paths.length) postMessage({type:'stale',paths});
    } catch (error) {failure(error);}
}

function refreshAll() {
    return new Promise(resolve=>{
        refreshWaiter=resolve;
        postMessage({type:'stale',all:true});
        setTimeout(()=>{if (refreshWaiter===resolve) {refreshWaiter=null;resolve(false);}},60000);
    });
}

function refreshFile(name,file) {
    client.refresh_file(name,file);
    replaceMounted(name,file);
}

// A new scene stays behind the loading screen until its shaders are compiled. That takes a second or two the first time and
// next to nothing afterwards, when the browser has them. Should one never arrive, the scene is shown without it.
async function shadersReady() {
    const limit=performance.now()+20000;
    while (!failed && client?.compiling() && performance.now()<limit) await new Promise(resolve=>setTimeout(resolve,10));
}

// Tries again while the server refuses some of the game files, rather than show a world with holes, until `refused` gives up.
// A file that is missing for good is no reason to wait.
// Returns nothing if `current` turned false.
async function whileRefused(current,attempt) {
    for (;;) {
        try {return await attempt();}
        catch (error) {if (!error?.refused || !current()) throw error;}
        refused(true);
        status(REFUSED);
        await new Promise(resolve=>setTimeout(resolve,REFUSED_PAUSE));
        if (!current()) return;
    }
}

async function entered(file,current) {
    try {return await enterWorld(client,file,current);}
    catch (error) {
        if (!panicReason && !(error instanceof WebAssembly.RuntimeError) && client?.world_refused?.()) throw Object.assign(new Error(REFUSED),{refused:true});
        throw error;
    }
}

// Installs a prepared map or lobby. One from the cache may be damaged, so it is prepared anew, once.
async function installed(tile,prepared,current,install) {
    try {return await install(prepared);}
    catch (error) {
        if (!prepared?.hit || panicReason || error instanceof WebAssembly.RuntimeError) throw error;
        if (!current()) return;
        console.warn('Prepared map:',error.message || error);
    }
    let fresh;
    try {fresh=await whileRefused(current,()=>preparation.run(tile,client.settings(),undefined,true));}
    catch (error) {
        if (current()) postMessage({type:'warning',text:`Background preparation unavailable: ${error.message}. Loading from the original files.`});
    }
    await settled();
    if (current()) return install(fresh);
}

async function loadWorld(tile) {
    const epoch=++loadEpoch;
    loading=true;
    endRefusals();
    reportLoading();
    let prepared;
    const current=()=>epoch===loadEpoch && !failed;
    const prepare=()=>whileRefused(current,()=>preparation?.run(tile,client.settings()));
    try {
        stage('begin','world-prepare');
        try {prepared=await prepare();}
        catch (error) {
            if (epoch!==loadEpoch || failed) return;
            if (staleError(error) && await refreshAll()) {
                try {prepared=await prepare();}
                catch (retry) {if (!current()) return;postMessage({type:'warning',text:`Background preparation unavailable: ${retry.message}. Loading from the original files.`});}
            }
            else postMessage({type:'warning',text:`Background preparation unavailable: ${error.message}. Loading from the original files.`});
        }
        await settled();
        if (epoch!==loadEpoch || failed) return;
        stage('complete','world-prepare',prepared?(prepared.hit?'warm cache':'cold cache'):'no cache');
        status(prepared?.hit?'Installing map from cache…':'Installing map and interface…');
        const world=await installed(tile,prepared,current,file=>{
            prepared=file;
            return whileRefused(current,()=>entered(file,current));
        });
        if (!current()) return;
        const result=JSON.parse(world);
        await shadersReady();
        if (epoch!==loadEpoch || failed) return;
        applyResult(result);
        postMessage({type:'loadingStats',...JSON.parse(client.loading_stats()),cacheHit:prepared?.hit || false,prepareMs:prepared?.prepareMs || 0});
        loading=false;
        endRefusals();
        const queued=pendingPackets;
        pendingPackets=[];pendingBytes=0;
        for (const packet of queued) {
            if (epoch!==loadEpoch) return;
            receive(packet,true);
        }
    } catch (error) {disconnected(error);}
}

async function response(path) {
    const result = await fetch(path);
    if (!result.ok) throw new Error(`${path}: HTTP ${result.status}`);
    return result;
}

// Reads the game tables while the other worker builds the lobby, which takes longer.
function preloadTables(stats) {
    if (stats.tile!=='lobby' || stats.phase!=='read') return;
    idle(()=>{
        try {client?.preload_tables();}
        catch (error) {console.warn('Tables:',error.message || error);}
    });
}

// Compiled once for this worker and the preparation. A server without the WebAssembly type gets the slower path.
async function compiled(url) {
    try {return await WebAssembly.compileStreaming(fetch(url));}
    catch {return null;}
}

// The game's option file starts everybody with the blurriest textures. A phone keeps them, for its memory and battery, and so
// does a game folder the player opened, which holds their own options.
function startingOptions(data) {
    if (!data.trusted || data.streaming || mobileView) return;
    try {client.start_sharp();}
    catch (error) {console.warn('Starting options:',error.message || error);}
}
// Everybody else starts with sound. The browser plays none before the first click or key press.
function startingSound(data) {
    try {
        if (data.trusted) client.start_with_sound();
        client.heed_mute();
    }
    catch (error) {console.warn('Starting sound:',error.message || error);}
}

// The engine starts while the page is still downloading the game files, which arrive in a later message.
async function start(data) {
    const version=new URL(import.meta.url).searchParams.get('v') || 'lobby-1';
    const {default:init,WebClient,set_chronicle,report_refusals}=await import(`./pkg/killer_web.js?v=${encodeURIComponent(version)}`);
    const wasmUrl=new URL('./pkg/killer_web_bg.wasm',import.meta.url);
    wasmUrl.searchParams.set('v',version);
    const module=await compiled(wasmUrl);
    await init({module_or_path:module || fetch(wasmUrl)});
    if (data.chronicle && !set_chronicle(data.chronicle)) throw new Error(`Unknown chronicle: ${data.chronicle}`);
    report_refusals(on=>{refused(on);if (loading) status(on?REFUSED:'Loading the map…');});
    canvas = data.canvas;
    client = guarded(await WebClient.create(canvas, data.scale));
    mobileView=data.mobileView;
    if (mobileView) client.set_mobile_view(...mobileView);
    if (earlySize) {resize(earlySize);earlySize=null;}
    const sheet=new URL('./art/flags.webp',import.meta.url);
    sheet.searchParams.set('v',version);
    if (data.countries) flags=new FlagList(data.countries,sheet,{sheet:(...picture)=>client.set_flag_sheet(...picture),list:(names,cells)=>client.set_flags(names,cells),developers:(names,developers)=>client.set_developers(names,developers)},()=>!failed && settled());
    client.set_progress((name)=>stage('complete',name));
    client.set_frame_limit(data.frameLimit || 0);
    client.restore_viewer_layout(data.viewerLayout || '');
    if (earlyChannels) {client.set_channels(earlyChannels);earlyChannels=null;}
    beginFrames(data.preferences);
    postMessage({type:'engineReady'});
    client.restore_preferences(data.preferences);
    client.restore_saved_login(data.login || '');
    try {client.restore_settings(data.settings || '{}');}
    catch {postMessage({type:'warning',text:'The saved settings are invalid. Using the original files for this session.'});}
    Object.assign(data,await delivered);
    const url=new URL(data.gateway);
    if (!['ws:','wss:'].includes(url.protocol) || url.username || url.password || url.search || url.hash) throw new Error('Invalid gateway address');
    gateway=url.href.replace(/\/$/,'');
    stage('complete','engine');
    if (data.files) {
        status(data.trusted?'Opening game files…':'Reading the local client files…');
        stage('begin','mount');
        const mounted=client.mount_files(data.files);
        stage('complete','mount',`${mounted} files`);
        try {
            const bytes=client.loading_image();
            const header=new DataView(bytes.buffer,bytes.byteOffset,8);
            const rgba=bytes.slice(8);
            postMessage({type:'loadingImage',width:header.getUint32(0,true),height:header.getUint32(4,true),rgba},[rgba.buffer]);
        } catch (error) {postMessage({type:'warning',text:`Loading image: ${error.message || error}`});}
        try {postMessage({type:'gameCursors',resources:client.game_cursors()});}
        catch (error) {postMessage({type:'warning',text:`Cursor: ${error.message || error}`});}
        setMounted(data.files);
        startingOptions(data);
        startingSound(data);
        preparationArgs=[version,status,stats=>{postMessage({...stats,type:'preparationStats'});preloadTables(stats);},Boolean(data.trusted),module,refused];
        // A prepared map is itself a disk-backed File from a second
        // worker. In streaming mode build it directly in the engine.
        if (!data.streaming) {
            preparation=new Preparation(mountedFiles,...preparationArgs);
            tiles=new TileBuilder(client,()=>preparation,idle);
            client.enable_tile_worker();
            setInterval(reportStale,1000);
        }
        setInterval(()=>idle(reportLoading),250);
        client.enable_background_loading();
        if (data.mode==='demo') {
            status('Loading Giran preview…');
            if (data.crowd) client.set_demo_crowd(data.crowd,Boolean(data.varied));
            let prepared;
            try {prepared=await preparation?.run('22_22',client.settings());}
            catch (error) {postMessage({type:'warning',text:`Cache unavailable: ${error.message}`});}
            await settled();
            if (prepared) client.load_prepared_tile('22_22',prepared.scene,prepared.trace);
            else client.load_tile('22_22');
        }
        else if (data.watch) {
            stage('begin','tune',data.watch);
        }
        else {
            status('Preparing lobby…');
            stage('begin','prepare');
            let prepared;
            try {prepared=await preparation?.run('lobby',client.settings());}
            catch (error) {postMessage({type:'warning',text:`Lobby cache unavailable: ${error.message}`});}
            await settled();
            stage('complete','prepare',prepared?(prepared.hit?'warm cache':'cold cache'):'no cache');
            status('Installing lobby…');
            await installed('lobby',prepared,()=>!failed,file=>{
                prepared=file;
                if (file) client.load_prepared_lobby(file.scene);
                else client.load_lobby();
            });
            postMessage({type:'loadingStats',cacheHit:prepared?.hit || false,prepareMs:prepared?.prepareMs,stages:JSON.parse(client.loading_stats())});
        }
    } else {
        client.set_environment(await (await response('./data/timeenv.txt')).text(), 12);
        const files = await (await response('./data/manifest.json')).json();
        for (const [index, name] of files.entries()) {
            status(`Loading Giran… ${index + 1}/${files.length}`);
            const bytes = await (await response(`./data/${name}`)).arrayBuffer();
            const header = new DataView(bytes);
            client.load_scene(name, new Uint8Array(bytes), header.getBigUint64(12, true), header.getBigUint64(20, true));
        }
    }
    await shadersReady();
    if (data.watch) {started=true;void watch(channel.name,channel.url);}
    postMessage({ type: 'ready', localFiles: Boolean(data.files) });
}

let depth=0;
const deferred=[];
let draining=false;
function drain() {
    draining=false;
    while (deferred.length && depth===0 && !failed) deferred.shift()();
    if (deferred.length && !failed) scheduleDrain();
}
function scheduleDrain() {
    if (draining) return;
    draining=true;
    setTimeout(drain,0);
}
function idle(task) {
    if (depth>0 || deferred.length) {deferred.push(task);scheduleDrain();return;}
    task();
}
const settled=()=>new Promise(resolve=>idle(resolve));
function guarded(target) {
    return new Proxy(target,{get(object,name) {
        const value=object[name];
        if (typeof value!=='function') return value;
        return (...args)=>{
            depth++;
            try {return value.apply(object,args);}
            finally {depth--;if (depth===0 && deferred.length) scheduleDrain();}
        };
    }});
}

// The last choice a viewer made beside the picture. The engine takes it between two frames, and not while a map loads.
let viewerSettings=null;
function takeViewerSettings() {
    if (!viewerSettings || loading) return;
    const {text,frameLimit}=viewerSettings;
    viewerSettings=null;
    client.set_frame_limit(frameLimit || 0);
    try {client.set_viewer_settings(text);}
    catch (error) {if (error instanceof WebAssembly.RuntimeError) throw error;console.warn('Settings:',error.message || error);}
}

function beginFrames(initialPreferences) {
    let preferences = initialPreferences;
    let settingsRevision = client.settings_revision();
    let login = client.saved_login();
    let layoutRevision = client.viewer_layout_revision();
    pacer.limit = client.frame_limit();
    let measuredAt=performance.now(),frames=0,cpu=0,worst=0;
    const frame = time => {
        if (failed) return;
        if (depth>0 || !pacer.due(time)) {requestAnimationFrame(frame);return;}
        try {
            const frameStarted=performance.now();
            takeViewerSettings();
            client.frame(time / 1000);
            if (client.exchanged?.() && watching?.name) postMessage({type:'entered',name:watching.name});
            tiles?.poll();
            if (mobileView) {
                const rects=client.keyboard_targets();
                if (rects.toString()!==keyboardRects) {
                    keyboardRects=rects.toString();
                    postMessage({type:'keyboardTargets',rects});
                }
            }
            const key=client.game_cursor_request();
            if (key && key!==cursorRequest) {
                cursorRequest=key;
                try {
                    const bytes=key.startsWith('@') ? client.game_cursor_texture(key.slice(1)) : undefined;
                    postMessage({type:'cursorRequest',key,bytes});
                } catch (error) {console.warn('Cursor:',error.message || error);}
            }
            const duration=performance.now()-frameStarted;
            cpu+=duration;worst=Math.max(worst,duration);frames++;
            const now=performance.now();
            if (now-measuredAt>=1000) {
                postMessage({type:'performance',fps:frames*1000/(now-measuredAt),cpu:cpu/frames,worst,...JSON.parse(client.performance_stats())});
                void flags?.poll(now,client.wants_public());
                measuredAt=now;frames=0;cpu=0;worst=0;
            }
            const crest=client.crest_request();
            if (crest) postMessage({type:'crestRequest',kind:crest});
            const audio=client.audio_commands().map(([metadata,bytes])=>[JSON.parse(metadata),bytes]);
            if (audio.length) postMessage({type:'audio',commands:audio},audio.flatMap(([,bytes])=>bytes?[bytes.buffer]:[]));
            try {
                const lost=client.map_failure?.();
                if (lost) throw new Error(lost);
                lobbyActions(); flush();
            } catch (error) { disconnected(error); }
            const current = client.preferences();
            if (current !== preferences) { preferences = current; postMessage({type:'preferences',text:current}); }
            const revision = client.settings_revision();
            if (revision !== settingsRevision) {settingsRevision=revision;postMessage({type:'settings',text:client.settings()});}
            const savedLogin = client.saved_login();
            if (savedLogin !== login) { login = savedLogin; postMessage({type:'login',text:savedLogin}); }
            const layout = client.viewer_layout_revision();
            if (layout !== layoutRevision) {layoutRevision=layout;postMessage({type:'viewerLayout',text:client.viewer_layout()});}
            const limit = client.frame_limit();
            if (limit !== pacer.limit) {pacer.limit=limit;postMessage({type:'frameLimit',value:limit});}
            requestAnimationFrame(frame);
        } catch (error) { failure(error); }
    };
    requestAnimationFrame(frame);
}

function resize(size) {
    canvas.width = size.width;
    canvas.height = size.height;
    client.resize(size.width, size.height, size.scale);
    if (size.mobileView) client.set_mobile_view(...size.mobileView);
}

onmessage = ({ data }) => idle(()=>handle(data));

function handle(data) {
    if (failed) return;
    if (data.type === 'watch') {channel={name:data.name,url:data.feed};if (started) void watch(channel.name,channel.url,data.calm);return;}
    if (data.type === 'start') { channel={name:data.watch,url:data.feed};pacer.active=data.active!==false;start(data).catch(failure); return; }
    if (data.type === 'files') {deliverFiles(data);return;}
    if (data.type === 'active') {pacer.active=data.value;return;}
    if (!client) {if (data.type === 'resize') earlySize=data;if (data.type === 'channels') earlyChannels=data.names;return;}
    if (data.type === 'channels') {client.set_channels(data.names);return;}
    if (data.type === 'stopReturning') {if (returning) disconnected(new Error('Connection closed'));return;}
    if (data.type === 'refresh') {refreshFile(data.name,data.file);return;}
    if (data.type === 'refreshAll') {
        if (data.files) {
            client.mount_files(data.files);
            setMounted(data.files);
            preparation=new Preparation(mountedFiles,...preparationArgs);
        }
        const waiter=refreshWaiter;refreshWaiter=null;
        waiter?.(Boolean(data.files));
        return;
    }
    if ((loading || returning) && !['viewerSettings','resize','audioAvailable','audioEnded','upgrade'].includes(data.type)) return;
    try {
        if (data.type === 'audioAvailable') client.audio_available(data.value);
        else if (data.type === 'audioEnded') client.audio_ended(data.id);
        else if (data.type === 'statsRequest') postMessage({type:'remoteStats',stats:JSON.parse(client.remote_stats())});
        else if (data.type === 'upgrade') {client.replace_file(data.name,data.file);replaceMounted(data.name,data.file);}
        else if (data.type === 'openedRequest') postMessage({type:'opened',lobby:Boolean(data.lobby),paths:[...new Set([...JSON.parse(client.opened_paths()),...(preparation?.paths || [])])]});
        else if (data.type === 'resize') resize(data);
        else if (data.type === 'look') client.look(data.dx, data.dy);
        else if (data.type === 'movement') client.movement(...data.values);
        else if (data.type === 'touch') client.touch(...data.values);
        else if (data.type === 'pointer') {
            client.pointer(...data.values);
            const name=watching && client.picked_channel();
            if (name) postMessage({type:'pick',name});
        }
        else if (data.type === 'wheel') client.wheel(...data.values);
        else if (data.type === 'keyboard') client.keyboard(...data.values);
        else if (data.type === 'lobbyDemo') client.lobby_demo(data.name);
        else if (data.type === 'pasteKey') client.paste_key(...data.values);
        else if (data.type === 'paste') client.paste(data.text);
        else if (data.type === 'crestFile') client.crest_file(data.kind,data.bytes);
        else if (data.type === 'focus') client.focus(data.focused);
        else if (data.type === 'interface') client.show_interface(data.value);
        else if (data.type === 'director') client.direct(data.value);
        else if (data.type === 'viewerSettings') viewerSettings=data;
        else if (data.type === 'login') {
            const url = new URL(data.gateway);
            if (!['ws:','wss:'].includes(url.protocol) || url.username || url.password || url.search || url.hash) throw new Error('Invalid gateway address');
            gateway = url.href.replace(/\/$/, '');
            client.login_start(data.account,data.password);
            data.password = '';
            status('Connecting to the server…');
            connect(false);
        } else if (data.type === 'previewCharacter') client.preview_character(data.slot);
        else if (data.type === 'server') send(client.choose_server(data.id));
        else if (data.type === 'character') {client.choose_character(data.slot);flush();status('Entering the world…');}
    } catch (error) { failure(error); }
}
