import {cacheKey,digest,validMetadata,discardUnpublished} from './preparation-cache.mjs';
import {config} from './config.mjs';
let label='',refused=false;
const REFUSED="The server can't send a game file right now. The game goes on once it does.";
const status=text=>{label=text;if (!refused) postMessage({type:'status',text});};
const refusal=on=>{refused=on;postMessage({type:'status',text:on?REFUSED:label,refused:on});};
// `refused` says that the same work may succeed later.
const failed=async error=>postMessage({type:'error',text:String(error?.message || error),refused:loaded?(await loaded.catch(()=>null))?.files_refused() || false:false});
const read=async(directory,name)=>(await directory.getFileHandle(name)).getFile();
const version=new URL(import.meta.url).searchParams.get('v') || '';

async function wasmBytes() {
    const url=new URL('./pkg/killer_web_bg.wasm',import.meta.url);
    url.searchParams.set('v',version);
    const wasm=await fetch(url);
    if (!wasm.ok) throw new Error(`Motor: HTTP ${wasm.status}`);
    return wasm.arrayBuffer();
}

let loaded=null;
function engine(bytes) {
    loaded??=(async()=>{
        const api=await import(`./pkg/killer_web.js?v=${version}`);
        const instance=await api.default({module_or_path:bytes ?? await wasmBytes()});
        api.report_refusals(refusal);
        return {...api,memory:instance.memory};
    })();
    return loaded;
}

async function writer(directory,name) {
    const handle=await (await directory.getFileHandle(name,{create:true})).createSyncAccessHandle();
    handle.truncate(0);
    let offset=0;
    return {
        write(bytes) {
            let written=0;
            while (written<bytes.length) {
                const count=handle.write(bytes.subarray(written),{at:offset});
                if (!count) throw new Error('Incomplete cache write');
                written+=count;offset+=count;
            }
        },
        close() {try {handle.flush();} finally {handle.close();}},
    };
}

async function prepare({files,settings,tile,trusted,module,fresh},exclusive=false) {
    const started=performance.now();
    if (!navigator.storage?.getDirectory) throw new Error('Local OPFS cache unavailable');
    const storage=await navigator.storage.getDirectory();
    // Its keys changed on every visit, so it only ever grew.
    await storage.removeEntry('killer-prepared-v1',{recursive:true}).catch(()=>{});
    const root=await storage.getDirectoryHandle('killer-prepared-v2',{create:true});
    const stable=Boolean(config.build);
    // The engine compiled by the page's worker saves downloading and compiling it again.
    const bytes=stable?module:await wasmBytes();
    const build=stable?config.build:await digest(bytes);
    await discardUnpublished(root,exclusive,build).catch(()=>{});
    const key=await cacheKey(files,settings,tile,build);
    if (fresh) await root.removeEntry(key,{recursive:true}).catch(()=>{});
    const directory=await root.getDirectoryHandle(key,{create:true});
    // A damaged entry may still be there if it couldn't be removed.
    if (!fresh) try {
        status('Checking the map cache…');
        const metadata=JSON.parse(await (await read(directory,'metadata.json')).text());
        const scene=await read(directory,'scene');
        const trace=await read(directory,'trace');
        if (validMetadata(metadata,scene,trace)) {
            const quick=trusted && stable && metadata.dependencies==='manifest';
            const {fingerprint_files,fingerprint_blob}=quick?{}:await engine(bytes);
            if (quick || ((trusted ? metadata.dependencies==='manifest' : fingerprint_files(files,JSON.stringify(metadata.paths))===metadata.dependencies) &&
                fingerprint_blob(scene)===metadata.sceneHash && fingerprint_blob(trace)===metadata.traceHash)) {
                return {type:'prepared',scene,trace,hit:true,prepareMs:performance.now()-started,paths:metadata.paths};
            }
        }
    } catch {}
    await directory.removeEntry('metadata.json').catch(()=>{});
    const {prepare_world,fingerprint_files,memory}=await engine(bytes);
    status('Preparing map and collision in the background…');
    let sceneWriter,traceWriter;
    try {
        sceneWriter=await writer(directory,'scene');
        traceWriter=await writer(directory,'trace');
        const labels={read:'Reading the map…',scene:'Preparing the scenery…',encode:'Saving the scenery for next time…',trace:'Preparing map movement…',trace_write:'Saving movement data…',done:'Checking the prepared files…'};
        const progress=phase=>{
            status(labels[phase] || 'Preparando mapa…');
            postMessage({type:'profile',tile,phase,elapsedMs:performance.now()-started,wasmCapacityMiB:memory.buffer.byteLength/1048576});
        };
        const metadata=JSON.parse(prepare_world(files,settings,tile,sceneWriter.write,traceWriter.write,progress));
        sceneWriter.close();sceneWriter=null;
        traceWriter.close();traceWriter=null;
        metadata.version=1;
        metadata.build=build;
        metadata.dependencies=trusted?'manifest':fingerprint_files(files,JSON.stringify(metadata.paths));
        const scene=await read(directory,'scene');
        const trace=await read(directory,'trace');
        metadata.sceneSize=scene.size;
        metadata.traceSize=trace.size;
        const output=await writer(directory,'metadata.json');
        try {output.write(new TextEncoder().encode(JSON.stringify(metadata)));} finally {output.close();}
        return {type:'prepared',scene,trace,hit:false,prepareMs:performance.now()-started,paths:metadata.paths};
    } catch (error) {
        try {sceneWriter?.close();} catch {}
        try {traceWriter?.close();} catch {}
        await root.removeEntry(key,{recursive:true}).catch(()=>{});
        throw error;
    }
}

// A tile beside the one the player is on. It goes straight to the engine: keeping them all would fill the browser's storage.
async function prepareNeighbour({files,settings,tile,module,neighbour:{seam,ground}}) {
    const {prepare_neighbour}=await engine(module);
    const scene=[],trace=[];
    const paths=prepare_neighbour(files,settings,tile,seam,ground,bytes=>scene.push(bytes),bytes=>trace.push(bytes));
    return {type:'prepared',scene:new Blob(scene),trace:new Blob(trace),paths:JSON.parse(paths)};
}

onmessage=({data})=>{
    if (data.neighbour) {
        prepareNeighbour(data).then(result=>postMessage(result)).catch(failed);
        return;
    }
    const run=navigator.locks?navigator.locks.request('killer-world-preparation',()=>prepare(data,true)):prepare(data);
    run.then(result=>postMessage(result)).catch(failed);
};
