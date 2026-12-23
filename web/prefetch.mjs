import {relative,stamp} from './remote.mjs';

export const CACHE_NAME='killer-client-v1';

export const versioned=({url,sha256})=>`${url}?v=${sha256}`;

export async function storedKeys(cache) {
    try {return new Set((await cache.keys()).map(request=>request.url));} catch {return new Set();}
}

// Null if the cache doesn't have it.
export async function storedBlob(entry,cache) {
    const blob=await (await cache.match(versioned(entry)))?.blob();
    return blob?.size===entry.size?blob:null;
}

export async function fetchBlob(entry,cache,fetcher) {
    const key=versioned(entry);
    let response=await cache.match(key);
    if (!response) {
        response=await fetcher(entry.url,{mode:'cors'});
        if (!response.ok) throw Object.assign(new Error(`HTTP ${response.status}`),{status:response.status});
        await cache.put(key,response.clone());
    }
    const blob=await response.blob();
    if (blob.size!==entry.size) {
        await cache.delete(key);
        throw Object.assign(new Error('unexpected size'),{wrongSize:true});
    }
    return blob;
}

// Files over the limit are only taken from the cache, except the required ones.
export async function prefetch(entries,wanted,{cache,required=new Set(),fetcher=fetch,concurrency=16,limitBytes=Infinity,progress=()=>{}}) {
    const asked=entries.map((entry,index)=>[index,entry]).filter(([,[name]])=>wanted.has(relative(name)) || required.has(relative(name)));
    const stored=await Promise.all(asked.map(([,[name,entry]])=>entry.size<=limitBytes || required.has(relative(name))?true:cache.match(versioned(entry)).then(Boolean,()=>false)));
    const picked=asked.filter((_,index)=>stored[index]);
    const total=picked.reduce((sum,[,[,entry]])=>sum+entry.size,0);
    const result=entries.slice();
    const failures=[];
    let doneFiles=0;
    let doneBytes=0;
    let next=0;
    async function worker() {
        while (next<picked.length) {
            const [index,[name,entry]]=picked[next++];
            try {
                const blob=await fetchBlob(entry,cache,fetcher);
                result[index]=[name,new File([blob],name.slice(name.lastIndexOf('/')+1),{lastModified:stamp(entry.sha256)})];
            } catch (error) {failures.push([name,String(error?.message || error)]);}
            doneFiles++;
            doneBytes+=entry.size;
            progress({files:doneFiles,total:picked.length,bytes:doneBytes,totalBytes:total});
        }
    }
    progress({files:0,total:picked.length,bytes:0,totalBytes:total});
    await Promise.all(Array.from({length:Math.min(concurrency,picked.length)},worker));
    return {files:result,failures,bytes:total};
}

export async function discardStale(entries,cache) {
    const current=new Map(entries.map(([,entry])=>[entry.url,entry.sha256]));
    const stale=(await cache.keys()).filter(request=>{
        const [url,query]=request.url.split('?v=');
        return current.get(url)!==query;
    });
    await Promise.all(stale.map(request=>cache.delete(request)));
    return stale.length;
}

export async function openCache() {
    try {
        if (!globalThis.caches) return null;
        // Firefox asks the player first, and the game must not wait for the answer.
        navigator.storage?.persist?.().catch(()=>{});
        return await caches.open(CACHE_NAME);
    } catch {return null;}
}

export const LEARNED_KEY='killer.learned';
export const LOBBY_KEY='killer.learned.lobby';

export function learnedPaths(storage,key=LEARNED_KEY) {
    try {
        const value=JSON.parse(storage.getItem(key) || '[]');
        return Array.isArray(value)?value.filter(path=>typeof path==='string'):[];
    } catch {return [];}
}

export function learnPaths(storage,paths,limit=20000,key=LEARNED_KEY) {
    const known=new Set(learnedPaths(storage,key));
    for (const path of paths) {
        if (typeof path!=='string' || !path.startsWith('/client/')) continue;
        known.add(path.slice('/client/'.length));
        if (known.size>=limit) break;
    }
    try {storage.setItem(key,JSON.stringify([...known]));} catch {}
    return known.size;
}

export function wantedFiles(preload,storage,key=LEARNED_KEY) {
    return new Set([...(preload || []),...learnedPaths(storage,key)].map(path=>path.toLowerCase()));
}
