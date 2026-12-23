import {fetchBlob,storedBlob,storedKeys,versioned} from './prefetch.mjs';
import {relative,stamp} from './remote.mjs';

export const PRIORITY=['sounds','animations','voice','music','system','systextures','textures','staticmeshes','maps'];

const rank=name=>{
    const folder=relative(name).split('/')[0];
    const index=PRIORITY.indexOf(folder);
    return index<0?PRIORITY.length:index;
};

// Earlier sets go first; what is in none of them follows the folder priority.
export function upgradeOrder(files,first=[]) {
    const tier=name=>{
        const index=first.findIndex(paths=>paths.has(relative(name)));
        return index<0?first.length:index;
    };
    return files.filter(([,value])=>typeof value.url==='string')
        .map(entry=>[tier(entry[0]),entry])
        .sort(([x,a],[y,b])=>x-y || (x<first.length?0:rank(a[0])-rank(b[0])) || a[1].size-b[1].size)
        .map(([,entry])=>entry);
}

// While it is closed nothing is downloaded: the game needs the line for itself.
export class Gate {
    constructor(open=true) {
        this.shut=new AbortController();
        this.waiting=[];
        this.open=true;
        if (!open) this.close();
    }
    // Aborted when the gate closes.
    get signal() {return this.shut.signal;}
    close() {
        if (!this.open) return;
        this.open=false;
        this.shut.abort();
    }
    reopen() {
        if (this.open) return;
        this.open=true;
        this.shut=new AbortController();
        for (const go of this.waiting.splice(0)) go();
    }
    async passed() {while (!this.open) await new Promise(resolve=>this.waiting.push(resolve));}
}

// Low priority: the game reads what it needs right now over the same connection.
const background=(url,options)=>fetch(url,{...options,priority:'low'});
const PART=4*1048576;
// All downloads get the same share of the line, so a big file on its own is slow while the game reads many pieces.
const inParts=(size,fetcher)=>async(url,options)=>{
    // When one part fails the others stop too. The file is asked for again as a whole.
    const stop=new AbortController();
    const signal=options.signal?AbortSignal.any([options.signal,stop.signal]):stop.signal;
    const parts=await Promise.all(Array.from({length:Math.ceil(size/PART)},async(_,index)=>{
        const range=`bytes=${index*PART}-${Math.min(size,(index+1)*PART)-1}`;
        const response=await fetcher(url,{...options,signal,headers:{Range:range}});
        if (response.status!==206) throw Object.assign(new Error(`HTTP ${response.status}`),{status:response.status});
        return response.blob();
    })).catch(error=>{stop.abort();throw error;});
    return new Response(new Blob(parts));
};
const wait=ms=>new Promise(resolve=>setTimeout(resolve,ms));
const LONGEST_PAUSE=30000;
const ATTEMPTS=8;
// The browser can hand over a cut answer as if it were complete. After so many the file must have another size on the server.
const WRONG_SIZES=3;

// Without a connection fetch throws a TypeError. One lost halfway makes the cache throw a NetworkError. A missing file or a
// full disk would fail again.
const mayPass=error=>error instanceof TypeError || error?.name==='NetworkError' || [408,425,429].includes(error?.status) || error?.status>=500;

// Files that are in the cache already go to the game at once. The others are downloaded while the gate is open: the urgent
// ones all together, and the rest only after them.
export async function upgrade(files,{cache,urgent=new Set(),first=[],fetcher=background,concurrency=3,budgetBytes=Infinity,gate=new Gate(),pause=1000,send,progress=()=>{}}) {
    const all=upgradeOrder(files,[urgent,...first]);
    // The order decides what fits, no matter what is in the cache already.
    let room=budgetBytes;
    const end=all.findIndex(([,entry])=>(room-=entry.size)<0);
    const queue=end<0?all:all.slice(0,end);
    let bytes=0;
    let done=0;
    const deliver=([name,entry],blob)=>{
        send(name.slice(name.indexOf('/')+1),new File([blob],name.slice(name.lastIndexOf('/')+1),{lastModified:stamp(entry.sha256)}));
        bytes+=entry.size;
        done++;
        progress({files:done,total:all.length,bytes});
    };
    async function each(list,atOnce,task) {
        let next=0;
        await Promise.all(Array.from({length:atOnce},async()=>{while (next<list.length) await task(list[next++]);}));
    }

    const stored=await storedKeys(cache);
    const missing=new Set(queue);
    await each(queue.filter(([,entry])=>stored.has(versioned(entry))),concurrency,async file=>{
        // What can't be read from the cache is downloaded below.
        const blob=await storedBlob(file[1],cache).catch(()=>null);
        if (blob && missing.delete(file)) deliver(file,blob);
    });

    async function download([name,entry]) {
        const ask=urgent.has(relative(name)) && entry.size>PART?inParts(entry.size,fetcher):fetcher;
        for (let failures=0,wrongSizes=0;failures<ATTEMPTS;) {
            await gate.passed();
            const {signal}=gate;
            try {return await fetchBlob(entry,cache,(url,options)=>ask(url,{...options,signal}));}
            catch (error) {
                if (signal.aborted) continue;
                if (error?.wrongSize?++wrongSizes>=WRONG_SIZES:!mayPass(error)) return null;
                await wait(Math.min(LONGEST_PAUSE,pause*2**failures++));
            }
        }
        return null;
    }
    const fetchFile=async file=>{
        const blob=await download(file);
        if (blob) deliver(file,blob);
    };
    const [now,later]=[true,false].map(wanted=>[...missing].filter(([name])=>urgent.has(relative(name))===wanted));
    await each(now,now.length,fetchFile);
    await each(later,concurrency,fetchFile);
    return {files:done,bytes,total:all.length};
}
