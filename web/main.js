import {savedFolder,rememberFolder,allowFolder,folderFiles,folderFile} from './folder.mjs';
import {loadRemoteClient,streamAssets} from './remote.mjs';
import {prefetch,discardStale,openCache,learnPaths,wantedFiles,LOBBY_KEY} from './prefetch.mjs';
import {upgrade,Gate} from './upgrade.mjs';
import {config} from './config.mjs';
import {BrowserAudio} from './audio.mjs';
import {PointerDelta,TouchPointers,CursorBank,mobileControls,textTarget} from './pointer.mjs';
import {isPasteShortcut} from './paste-key.mjs';
import {withStyle} from './hud-style.mjs';
import {LoadingModel,LoadingView,LOBBY_STAGES,WORLD_STAGES,WATCH_STAGES} from './loading.mjs';
import {attachTouchKeyboard,touchDevice} from './touch-keyboard.mjs';
const canvas = document.querySelector('#game');
const status = document.querySelector('#status');
const welcome = document.querySelector('#welcome');
const folder = document.querySelector('#folder');
const gpuState = document.querySelector('#gpu-state');
const gatewayInput = document.querySelector('#gateway');
gatewayInput.value = config.gateway;
if (!config.gatewayEditable) document.querySelector('#gateway-field').hidden = true;
const play = document.querySelector('#play');
const showPerformance = new URLSearchParams(location.search).has('perf');
if (!config.clientUrl) {play.hidden = true;document.querySelector('#intro').textContent = 'Select your C4 client folder. The files are read on your computer and are not uploaded to a server.';}
if (gpuState) { const ok = Boolean(navigator.gpu); gpuState.dataset.state = ok ? 'ok' : 'missing'; gpuState.querySelector('b').textContent = ok ? 'WebGPU available' : 'WebGPU unavailable'; }
const styleSelect = document.querySelector('#hud-style');
const styleOptions = [...document.querySelectorAll('#hud-choice .option')];
const showStyle = () => styleOptions.forEach(option => option.setAttribute('aria-pressed', String(option.dataset.style === styleSelect.value)));
// Sieghardt build: always the original interface; the Modern HUD (auto-potions, Menu button) is not offered.
styleSelect.value = 'classic';
showStyle();
styleOptions.forEach(option => option.addEventListener('click', () => { styleSelect.value = option.dataset.style; showStyle(); }));
const loadingView=new LoadingView(document.querySelector('#loading'));
let loading=null;
let loadingTimer=0;
function showLoading(stages) {
    loading=new LoadingModel(stages);
    loadingView.noteText='';
    loadingView.show(loading);
    clearInterval(loadingTimer);
    loadingTimer=setInterval(()=>loadingView.render(),250);
}
function stageEvent(op,key,detail) {
    // Changing the channel keeps the last picture until the next one is ready.
    if (!loading && key.startsWith('world-') && !(spectator && worldVisible)) showLoading(WORLD_STAGES);
    if (!loading) return;
    if (op==='begin') loading.begin(key,detail); else loading.complete(key,detail);
    if (!detail || op==='complete') loadingView.noteText='';
    loadingView.render();
}
function hideLoading(summary=true) {
    clearInterval(loadingTimer);
    if (loading) {
        loading.finish();
        if (summary) console.info(loading.summary());
        loading=null;
    }
    loadingView.hide();
}
const workerUrl=new URL('./worker.js',import.meta.url);
workerUrl.searchParams.set('v',config.build || String(Date.now()));
const worker = new Worker(workerUrl, { type: 'module' });
let booted = false;
let started = false;
let broken = false;
let ready = false;
let engineReady=false;
let worldVisible=false;
const cursors=new CursorBank(image=>{
    const surface=document.createElement('canvas');
    surface.width=image.width;surface.height=image.height;
    surface.getContext('2d').putImageData(new ImageData(image.rgba,image.width,image.height),0,0);
    return `url("${surface.toDataURL()}") ${image.hotspot[0]} ${image.hotspot[1]}, default`;
});
const mode=new URLSearchParams(location.search).get('mode');
// ?watch=Name shows somebody else's game instead of the login screen. The page around it (the website's /tv/) may change the channel.
let watching=new URLSearchParams(location.search).get('watch') || '';
const spectator=Boolean(watching);
const VIEWER_LAYOUT='killer.viewer-layout';
const FIRST_STAGES=spectator?WATCH_STAGES:LOBBY_STAGES;
const feed=new URL(config.feed || '/live-api/tv/stream',location.href).href;
const controls=document.querySelector('#controls');
const requestedUI=new URLSearchParams(location.search).get('ui');
if (['auto','mobile','desktop'].includes(requestedUI)) controls.value=requestedUI;
let mobile=false,keyboardTargets=[];
let crestInput;
function viewSettings() {
    if (!mobile) return {};
    const style=getComputedStyle(document.querySelector('#safe-area'));
    const insets=['Left','Top','Right','Bottom'].map(side=>parseFloat(style['padding'+side]) || 0);
    return {mobileView:[devicePixelRatio,...insets]};
}
// ?lobby=login|servers|characters|create opens that screen with synthetic data and no server.
const lobbyDemo=new URLSearchParams(location.search).get('lobby');
const varied=new URLSearchParams(location.search).get('varied')==='1';
const crowd=Math.max(0,Math.min(2000,Number(new URLSearchParams(location.search).get('crowd'))||0));
const returning = document.querySelector('#returning');
returning.querySelector('button').addEventListener('click',()=>{worker.postMessage({type:'stopReturning'});canvas.focus();});
const notice = document.querySelector('#notice');
function warn(text) { notice.querySelector('span').textContent=text; notice.hidden=false; }
const audio=new BrowserAudio({available:value=>worker.postMessage({type:'audioAvailable',value}),ended:id=>worker.postMessage({type:'audioEnded',id}),warning:warn});
audio.bindGestures(document);
notice.querySelector('button').addEventListener('click',()=>{notice.hidden=true;canvas.focus();});

const tell=message=>{if (parent!==window) parent.postMessage(message,location.origin);};
function tune(name) {
    watching=name;
    worker.postMessage({type:'watch',name,feed});
}
if (spectator) {
    let hiddenTimer=0,paused='';
    addEventListener('message',({data,origin,source})=>{
        if (origin!==location.origin || source!==parent) return;
        if (data?.type==='interface' || data?.type==='director') {worker.postMessage({type:data.type,value:Boolean(data.value)});return;}
        if (data?.type==='mute') {audio.mute(Boolean(data.value));return;}
        if (data?.type!=='watch' || typeof data.name!=='string') return;
        if (paused) paused=data.name; else if (data.name!==watching) tune(data.name);
    });
    // A tab nobody looks at gives up its seat.
    document.addEventListener('visibilitychange',()=>{
        clearTimeout(hiddenTimer);
        if (document.hidden) hiddenTimer=setTimeout(()=>{paused=watching;tune('');},60000);
        else if (paused) {const name=paused;paused='';tune(name);}
    });
}

// A game beside the window in use draws slowly. In a frame the page around it has the focus, and somebody may be watching.
const embedded=parent!==window;
const windowActive=()=>embedded || document.hasFocus();

let hosted=false;
// Starts the engine ahead of the game files, so it loads while they download.
function boot() {
    if (booted) return !broken;
    if (!navigator.gpu || !canvas.transferControlToOffscreen) {
        hideLoading(false);
        status.hidden = false;
        status.textContent = 'This browser must support WebGPU and OffscreenCanvas. Use an up-to-date Chrome or Edge over HTTPS or localhost.';
        return false;
    }
    booted = true;
    canvas.width = Math.max(1, Math.round(innerWidth * devicePixelRatio));
    canvas.height = Math.max(1, Math.round(innerHeight * devicePixelRatio));
    const surface = canvas.transferControlToOffscreen();
    let preferences = '';
    let settings = '{}';
    let login = '';
    let viewerLayout = '';
    if (spectator) try { viewerLayout = localStorage.getItem(VIEWER_LAYOUT) || ''; } catch {}
    let frameLimit = 0;
    try { frameLimit = Number(localStorage.getItem('killer.frame-limit')) || 0; } catch {}
    if (!spectator) try { login = localStorage.getItem('killer.login') || ''; } catch {}
    try { preferences = localStorage.getItem('killer.hud') || ''; settings = localStorage.getItem('killer.settings') || '{}'; } catch {warn('Could not read the preferences saved in this browser.');}
    preferences = withStyle(preferences, document.querySelector('#hud-style').value);
    try { localStorage.setItem('killer.hud', preferences); } catch {}
    const chronicle = new URLSearchParams(location.search).get('chronicle') || config.chronicle || '';
    mobile=!spectator && mobileControls(controls.value);
    if (mobile) {
        document.body.classList.add('mobile');
        const safe=document.createElement('div');
        safe.id='safe-area';
        safe.style.cssText='position:fixed;visibility:hidden;pointer-events:none;padding:env(safe-area-inset-top) env(safe-area-inset-right) env(safe-area-inset-bottom) env(safe-area-inset-left)';
        document.body.append(safe);
    }
    worker.postMessage({ type: 'start', ...viewSettings(), canvas: surface, mode, watch: watching, feed, crowd, varied, scale: devicePixelRatio, preferences, settings, login, chronicle, frameLimit, viewerLayout, active: windowActive() }, [surface]);
    return true;
}
function start(files,trusted=false,streaming=false) {
    if (started || !boot()) return;
    started = true;
    hosted=trusted;
    welcome.hidden = true;
    status.hidden = true;
    if (!loading) showLoading(FIRST_STAGES);
    stageEvent('begin','engine');
    worker.postMessage({type:'files',files,trusted,streaming,gateway:document.querySelector('#gateway').value});
}

let remoteStats=null;
let upgraded=null;
let pendingUpgrade=null;
// The background download shares the line with the game. It waits until there is something to look at, and whenever the
// character screen or a world loads.
const backgroundGate=new Gate(false);
let somethingToSee=false,gameLoading=false,gateTimer=0;
function updateGate() {
    clearTimeout(gateTimer);
    if (!somethingToSee || gameLoading) backgroundGate.close();
    // The game asks for a file as soon as it has read the one before.
    else gateTimer=setTimeout(()=>backgroundGate.reopen(),500);
}
function showing() {somethingToSee=true;updateGate();}
let statsTimer=0;
let openedTimer=0;
function requestOpened(delay) {
    clearTimeout(openedTimer);
    openedTimer=setTimeout(()=>worker.postMessage({type:'openedRequest'}),delay);
}
async function refreshStale({paths=[],all=false}) {
    if (hosted) {
        if (all) worker.postMessage({type:'refreshAll',files:null});
        warn('A cached game file could not be read. ');
        const link=document.createElement('a');
        const url=new URL(location.href);
        url.searchParams.set('stream','1');
        link.href=url.href;
        link.textContent='Restart with direct downloads';
        notice.querySelector('span').append(link);
        return;
    }
    if (!openedHandle) {
        if (all) worker.postMessage({type:'refreshAll',files:null});
        warn('Client files changed on disk after they were opened. Reload the page and choose the folder again.');
        return;
    }
    try {
        if (all) {worker.postMessage({type:'refreshAll',files:await folderFiles(openedHandle)});return;}
        for (const path of paths) {
            const file=await folderFile(openedHandle,path);
            if (file) worker.postMessage({type:'refresh',name:path,file});
        }
    } catch (error) {
        if (all) worker.postMessage({type:'refreshAll',files:null});
        warn(`Could not reread the client folder: ${error.message}`);
    }
}

const megabytes=bytes=>(bytes/1048576).toFixed(0);
const pathList=list=>Array.isArray(list)?list.filter(path=>typeof path==='string'):[];
// The files that are opened before the first screen, those of the character screens, of spells and dropped items, and the world's.
async function preloadLists() {
    const read=async name=>{
        try {
            const response=await fetch(name,{cache:'no-cache'});
            return response.ok?await response.json():null;
        } catch {return null;}
    };
    const [screens,world]=await Promise.all([read('./preload-lobby.json'),read('./preload.json')]);
    return {lobby:pathList(screens?.lobby),characters:pathList(screens?.characters),effects:pathList(screens?.effects),world:pathList(world)};
}

worker.addEventListener('message', ({ data }) => {
    if (data.type==='keyboardTargets') {keyboardTargets=data.rects;return;}
    if (data.type==='gameLoading') {gameLoading=data.value;updateGate();return;}
    if (data.type==='returning') {
        hideLoading(false);
        returning.querySelector('b').textContent=data.announced?'Server restarting…':'Connection lost.';
        returning.hidden=false;
        return;
    }
    if (['lobby','disconnected','entered','exit','error'].includes(data.type)) returning.hidden=true;
    if (data.type === 'opened') {
        try {learnPaths(localStorage,data.paths);if (data.lobby) learnPaths(localStorage,data.paths,20000,LOBBY_KEY);} catch {}
    } else if (data.type === 'remoteStats') {
        remoteStats=data.stats;
    } else if (data.type === 'performance') {

        if (!worldVisible || !showPerformance) {document.querySelector('#performance').hidden=true;return;}
        const panel=document.querySelector('#performance');
        panel.hidden=false;panel.querySelector('summary').textContent=`${Math.round(data.fps)} FPS`;
        const width=panel.offsetWidth,height=panel.offsetHeight;
        const left=innerWidth-width-18;
        const top=Array.from({length:Math.max(0,Math.floor((innerHeight-height-128)/36)+1)},(_,i)=>112+i*36).find(y=>(data.panels||[]).every(([x,py,w,h])=>left+width<=x || left>=x+w || y+height<=py || y>=py+h));
        panel.hidden=top===undefined && !panel.open;
        panel.style.top=`${top??112}px`;
        const names=['World/maps','Characters','Loading/effects','Interface'];
        panel.querySelector('pre').textContent=`CPU: ${data.cpu.toFixed(1)} ms · peak ${data.worst.toFixed(1)} ms\n${names.map((name,i)=>`${name}: ${data.stages[i].toFixed(1)} ms`).join('\n')}\nRender (CPU): ${data.render.toFixed(1)} ms\nHUD: ${data.hud.toFixed(1)} ms${data.loads&&data.loads.count?`\nLoads: ${data.loads.count} · ${data.loads.total.toFixed(0)} ms · peak ${data.loads.worst.toFixed(1)} ms`:''}\nEntities: ${data.entities} · pieces: ${data.pieces}\nSIMD: ${data.simd?'on':'off'}`;
        if (remoteStats) panel.querySelector('pre').textContent+=`\nR2: ${remoteStats.requests} reads · ${(remoteStats.bytes/1048576).toFixed(0)} MB · ${remoteStats.ms.toFixed(0)} ms${upgraded?` · ${upgraded.files}/${upgraded.total} local`:''}`;
        if (data.ground) {
            const ground=data.ground;
            const floor=ground.floor===null?'not found':ground.floor.toFixed(1);
            panel.querySelector('pre').textContent+=`\nMap: ${ground.tile} · ${ground.loaded?'loaded':'waiting to load'}\nPosition: ${ground.position.map(value=>value.toFixed(1)).join(', ')}\nFeet: ${ground.feet.toFixed(1)} · floor: ${floor}\nFloor triangles: ${ground.triangles}`;
        }
    } else if (data.type === 'gameCursors') {
        canvas.style.cursor=cursors.load(data.resources);
    } else if (data.type === 'cursorRequest') {
        canvas.style.cursor=cursors.select(data.key,data.bytes);
    } else if (data.type === 'crestRequest') {
        crestInput=Object.assign(document.createElement('input'),{type:'file',accept:'.bmp,image/bmp'});
        crestInput.onchange=async({target})=>{
            try {
                const bytes=new Uint8Array(await target.files[0].arrayBuffer());
                worker.postMessage({type:'crestFile',kind:data.kind,bytes},[bytes.buffer]);
            } catch (error) {warn(`Crest: ${error.message || error}`);}
        };
        // The browser opens the chooser only shortly after a click.
        if (navigator.userActivation?.isActive===false) warn('The click was too long ago to choose a file. Please try once more.');
        else crestInput.click();
    } else if (data.type === 'audio') {
        for (const [command,encoded] of data.commands) audio.command(command,encoded);
    } else if (spectator && ['preferences','settings','login'].includes(data.type)) {
        // The viewer's own game keeps its settings.
    } else if (data.type === 'viewerLayout') {
        // Where a viewer put the windows. The game they play has its own places in killer.settings.
        try { localStorage.setItem(VIEWER_LAYOUT, data.text); } catch {}
    } else if (data.type === 'onAir' || data.type === 'offAir') {
        const text={offline:`${data.name} is offline. This picks up again when they return.`,full:'Every seat is taken. Trying again shortly.',lost:'Signal lost. Tuning in again…'}[data.reason];
        if (text) {hideLoading(false);showing();}
        status.hidden=!text;
        status.textContent=text || '';
        tell({type:data.type,name:data.name,reason:data.reason});
    } else if (data.type === 'preferences' || data.type === 'settings') {
        try { localStorage.setItem(data.type === 'settings' ? 'killer.settings' : 'killer.hud', data.text); }
        catch {warn('Could not save preferences in this browser.');}
    } else if (data.type === 'frameLimit') {
        // Not among the settings, whose text decides whether a prepared map can be used again.
        try { localStorage.setItem('killer.frame-limit', String(data.value)); }
        catch {warn('Could not save preferences in this browser.');}
    } else if (data.type === 'login') {
        // The account and password of the last login that reached the server list.
        try { if (data.text) localStorage.setItem('killer.login', data.text); else localStorage.removeItem('killer.login'); }
        catch {warn('Could not save the login in this browser.');}
    } else if (data.type === 'preparationStats') {
        console.info('Preparation',JSON.stringify(data));
    } else if (data.type === 'loadingStats') {
        console.info('Loading',JSON.stringify(data));
    } else if (data.type === 'stale') {
        void refreshStale(data);
    } else if (data.type === 'warning') {
        warn(data.text);
    } else if (data.type === 'stage') {
        stageEvent(data.op,data.key,data.detail);
        if (data.op==='complete' && data.key==='mount' && pendingUpgrade) {pendingUpgrade();pendingUpgrade=null;}
    } else if (data.type === 'loadingImage') {
        loadingView.image(data.width,data.height,data.rgba);
    } else if (data.type === 'engineReady') {
        engineReady=true;
        ready=true;
        status.hidden=true;
        canvas.focus();
        touchKeyboard?.show(true);
    } else if (data.type === 'ready') {
        if (!mode && !spectator) worker.postMessage({type:'openedRequest',lobby:true});
        requestOpened(2500);
        if (lobbyDemo && !mode) worker.postMessage({type:'lobbyDemo',name:lobbyDemo});
        clearInterval(statsTimer);
        statsTimer=setInterval(()=>worker.postMessage({type:'statsRequest'}),2000);
        ready=true;
        worldVisible=mode==='demo' || mode==='cache';
        worker.postMessage({type:'audioAvailable',value:audio.context?.state==='running'});
        status.hidden=true;
        if (!spectator) {hideLoading();showing();}
        canvas.focus();
    } else if (data.type === 'lobby' || data.type === 'disconnected') {
        worldVisible=false;
        status.hidden=true;
        hideLoading(data.type==='lobby');
        canvas.focus();
    } else if (data.type === 'entered') {
        requestOpened(6000);
        worldVisible=true;
        tell({type:'watching',name:data.name});
        status.hidden=true;
        hideLoading();
        showing();
        canvas.focus();
    } else if (data.type === 'exit') {
        location.reload();
    } else if (data.type === 'status' || data.type === 'error') {
        if (data.type === 'error') {broken=true;hideLoading(false);}
        if (loading && data.type==='status') {
            loadingView.noteText=data.text;
            loadingView.render();
            return;
        }
        status.hidden = engineReady && data.type!=='error';
        status.textContent = data.type==='error' && /No suitable graphics adapter/i.test(data.text)
            ? 'WebGPU could not start on this device. Try the iPhone app or a computer with WebGPU enabled.'
            : data.text;
        if (data.type === 'error') {worker.terminate();console.error(data.text);}
    }
});
worker.addEventListener('error', event => {
    broken=true;
    worker.terminate();
    hideLoading(false);
    status.hidden = false;
    status.textContent = `Engine failure: ${event.message}`;
});
folder.addEventListener('change', () => start(Array.from(folder.files, file => [file.webkitRelativePath, file])));
let remembered;
let openedHandle=null;
const reuse=document.querySelector('#reuse');
async function openHandle(handle) {
    const open=document.querySelector('#open');
    open.disabled=true;reuse.disabled=true;
    status.hidden=true;
    showLoading(FIRST_STAGES);
    stageEvent('begin','folder','0 files');
    try {
        if (!boot()) return;
        const files=await folderFiles(handle,count=>stageEvent('begin','folder',`${count} files`));
        stageEvent('complete','folder',`${files.length} files`);
        try {await rememberFolder(handle);} catch {warn('The folder was opened, but it could not be remembered.');}
        openedHandle=handle;
        start(files);
    } catch (error) {
        hideLoading(false);
        throw error;
    } finally {open.disabled=false;reuse.disabled=false;}
}
function folderError(error) {
    hideLoading(false);
    if (error.name==='AbortError') {status.hidden=true;return;}
    status.hidden=false;status.textContent=error.message || 'Could not open the folder.';
}
play.addEventListener('click', async () => {
    const open = document.querySelector('#open');
    play.disabled = true;open.disabled = true;reuse.disabled = true;
    status.hidden = true;
    showLoading(FIRST_STAGES);
    stageEvent('begin','folder','reading the file list');
    try {
        if (!boot()) return;
        // Streaming keeps every entry as a URL and byte length. Never turn
        // downloads into File snapshots or start the background upgrade.
        const streaming=streamAssets(navigator,location.search);
        const cacheReady = streaming ? Promise.resolve(null) : openCache();
        const [entries, cache, lists] = await Promise.all([loadRemoteClient(config.clientUrl), cacheReady, cacheReady.then(opened => opened ? preloadLists() : null)]);
        stageEvent('complete','folder',`${entries.length} files`);
        let files = entries;
        if (cache) {
            // Only the first screen's files hold the page back. The rest follow in the background, the character screens' first.
            const demo = mode==='demo';
            const wanted = spectator ? new Set() : demo ? wantedFiles(lists.world, localStorage) : wantedFiles([], localStorage, LOBBY_KEY);
            const inWorld = new Set(lists.world);
            const required = new Set(demo ? [] : spectator ? lists.lobby.filter(path => inWorld.has(path)) : lists.lobby);
            stageEvent('begin','download','preparing');
            const result = await prefetch(entries, wanted, {cache, required, limitBytes:(config.prefetchMB ?? 8)*1048576, progress: p => stageEvent('begin','download',`${p.files}/${p.total} files · ${megabytes(p.bytes)}/${megabytes(p.totalBytes)} MB`)});
            files = result.files;
            stageEvent('complete','download',`${megabytes(result.bytes)} MB`);
            if (result.failures.length) console.warn('Files still remote',result.failures);
            discardStale(entries, cache).catch(() => {});
        }
        if (cache && config.backgroundMB) pendingUpgrade=()=>{
            const first=[new Set(lists.characters),wantedFiles([],localStorage),new Set(lists.world)];
            // A spell without its files has no effect.
            const urgent=new Set(lists.effects);
            upgrade(files,{cache,urgent,first,gate:backgroundGate,budgetBytes:(spectator?Math.min(1000,config.backgroundMB):config.backgroundMB)*1048576,send:(name,file)=>worker.postMessage({type:'upgrade',name,file}),progress:p=>{upgraded=p;}})
                .then(result=>console.info('Background download',JSON.stringify(result)));
        };
        start(files,true,streaming);
    } catch (error) {
        hideLoading(false);
        status.hidden = false;
        status.textContent = error.message || 'Could not load the client.';
    } finally {play.disabled = false;open.disabled = false;reuse.disabled = false;}
});
document.querySelector('#open').addEventListener('click', async () => {
    if (!window.showDirectoryPicker) {folder.click();return;}
    try {await openHandle(await window.showDirectoryPicker({id:'killer-client',mode:'read'}));}
    catch (error) {folderError(error);}
});
reuse.addEventListener('click',async()=>{
    try {
        if (!await allowFolder(remembered)) throw new Error('Folder access not granted. Allow reading or choose another folder.');
        await openHandle(remembered);
    } catch (error) {folderError(error);}
});
if (window.showDirectoryPicker) savedFolder().then(handle=>{
    if (!handle || started) return;
    remembered=handle;reuse.textContent=`Continue with ${handle.name}`;reuse.hidden=false;
}).catch(()=>warn('Could not restore the previous folder. Select the folder again.'));
addEventListener('resize', () => {
    if (booted) worker.postMessage({ type: 'resize', ...viewSettings(), width: Math.max(1, Math.round(innerWidth * devicePixelRatio)), height: Math.max(1, Math.round(innerHeight * devicePixelRatio)) });
});
const keys = new Set();
const movement = () => worker.postMessage({ type: 'movement', values: [keys.has('KeyW'), keys.has('KeyS'), keys.has('KeyA'), keys.has('KeyD'), keys.has('ShiftLeft') || keys.has('ShiftRight'), keys.has('KeyQ'), keys.has('KeyE')] });
const keyboard = (event, pressed) => {
    if (!ready || document.activeElement !== canvas) return;
    // The paste shortcut is not forwarded as text. Leaving the keydown default alone lets
    // the browser fire its paste event, which carries the clipboard exactly once (see
    // paste-key.mjs for how layouts are distinguished). In the world the engine hears of
    // the key first: only it knows whether a text field has the focus or V is a game key.
    if (pressed && isPasteShortcut(event)) {
        if (worldVisible) worker.postMessage({type:'pasteKey',values:[event.key,event.keyCode,event.altKey,pressed,event.repeat]});
        return;
    }
    if (event.altKey || /^F\d+$/.test(event.key) || ['Tab','Backspace',' ','ArrowUp','ArrowDown'].includes(event.key)) event.preventDefault();
    worker.postMessage({type:'keyboard',values:[event.key,event.keyCode,event.altKey,pressed,event.repeat]});
};
addEventListener('keydown', event => { keyboard(event,true); if (ready && document.activeElement === canvas) { keys.add(event.code); movement(); } });
addEventListener('keyup', event => { keyboard(event,false); keys.delete(event.code); if (ready) movement(); });
addEventListener('blur', () => { keys.clear(); if (ready) {movement();worker.postMessage({type:'focus',focused:false});} });
for (const type of ['blur','focus']) addEventListener(type, () => { if (booted) worker.postMessage({type:'active',value:windowActive()}); });
addEventListener('focus', () => {if (ready) worker.postMessage({type:'focus',focused:true});});
canvas.addEventListener('contextmenu', event => event.preventDefault());
const touchKeyboard=touchDevice() ? attachTouchKeyboard({
    canvas,
    inLobby:()=>!worldVisible,
    send:(key,vk,pressed)=>{if (ready) worker.postMessage({type:'keyboard',values:[key,vk,false,pressed,false]});},
}) : null;
const pointerDelta=new PointerDelta();
const touchPointers=new TouchPointers(values=>worker.postMessage({type:'touch',values}));
addEventListener('blur',()=>touchPointers.cancel());
canvas.addEventListener('lostpointercapture',event=>touchPointers.update('cancel',event));
for (const kind of ['down','move','up','cancel','leave']) canvas.addEventListener(`pointer${kind}`, event => {
    const keepKeyboard=touchKeyboard?.pointer(kind,event,mobile ? textTarget(keyboardTargets,event.offsetX,event.offsetY) : undefined);
    if (kind === 'down') {
        if (!keepKeyboard) canvas.focus({preventScroll:true});
        if (event.isTrusted) canvas.setPointerCapture(event.pointerId);
    }
    if (mobile) {
        if (ready) touchPointers.update(kind,event);
        return;
    }
    // A finger that lifts leaves the picture as well. What it tapped stays named until the next tap.
    if (spectator && kind==='leave' && event.pointerType==='touch') return;
    const [dx,dy]=pointerDelta.update(kind,event.offsetX,event.offsetY);
    if (ready) worker.postMessage({type:'pointer',values:[kind,event.offsetX,event.offsetY,dx,dy,event.buttons,event.button]});
});
canvas.addEventListener('wheel', event => {
    event.preventDefault();
    if (ready) worker.postMessage({type:'wheel',values:[Math.round(event.offsetX),Math.round(event.offsetY),-Math.sign(event.deltaY)]});
},{passive:false});
if (mode === 'cache') start(null);
if (config.clientUrl && (!mode || mode==='demo') && new URLSearchParams(location.search).get('gate')!=='1') {
    if (mode==='demo') styleSelect.value='classic';
    play.click();
}

canvas.addEventListener('paste',event=>{
    if (!ready || document.activeElement !== canvas) return;
    event.preventDefault();
    worker.postMessage({type:'paste',text:event.clipboardData?.getData('text/plain') || ''});
});
