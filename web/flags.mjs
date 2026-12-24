import {FLAG_CODES} from './flag-codes.mjs';

const EVERY=3*60*1000;
const MOST_NAMES=10000,MOST_BYTES=512*1024;
const CELLS=new Map(FLAG_CODES.map((code,cell)=>[code,cell]));
const NAME=/^[^\s\p{C}]{1,16}$/u;

/**
 * Names and the places of their flags from `{"countries":{"LT":["Name",...],...}}`. The list comes from outside: what isn't
 * a name of the game or a country with a flag is left out. Null if it isn't such a list at all.
 */
export function readCountries(text) {
    let countries;
    try {countries=JSON.parse(text)?.countries;} catch {return null;}
    if (!countries || typeof countries!=='object' || Array.isArray(countries)) return null;
    const found=new Map();
    for (const [code,names] of Object.entries(countries)) {
        const cell=CELLS.get(code);
        if (cell===undefined || !Array.isArray(names)) continue;
        for (const name of names) {
            if (found.size>=MOST_NAMES) break;
            if (typeof name==='string' && NAME.test(name)) found.set(name,cell);
        }
    }
    return {names:[...found.keys()],cells:Uint16Array.from(found.values())};
}

/** The text of an answer, or null as soon as it proves too long: the rest is not fetched then. */
async function limited(answer) {
    const reader=answer.body.getReader(),decoder=new TextDecoder();
    let text='',size=0;
    for (;;) {
        const {done,value}=await reader.read();
        if (done) return text+decoder.decode();
        size+=value.byteLength;
        if (size>MOST_BYTES) {await reader.cancel();return null;}
        text+=decoder.decode(value,{stream:true});
    }
}

async function pixels(blob) {
    const image=await createImageBitmap(blob,{premultiplyAlpha:'none',colorSpaceConversion:'none'});
    const {width,height}=image;
    const context=new OffscreenCanvas(width,height).getContext('2d');
    context.drawImage(image,0,0);
    image.close();
    return [width,height,new Uint8Array(context.getImageData(0,0,width,height).data.buffer)];
}

/**
 * Keeps the list of countries fresh while somebody sees names. Without a list there are no flags, one that fails to come
 * leaves the last one, and a server that has none (404) takes the flags away and isn't asked again. The picture is fetched with the first name on a list.
 */
export class FlagList {
    constructor(url,sheet,show,free=async()=>true,{fetcher=fetch,decode=pixels}={}) {
        Object.assign(this,{url,sheet,show,free,fetcher:(...args)=>fetcher(...args),decode,due:0,busy:false,pictured:false});
    }

    async poll(now,wanted) {
        if (!wanted || this.busy || now<this.due) return;
        this.busy=true;
        this.due=now+EVERY;
        try {await this.refresh();}
        catch (error) {console.debug('Countries:',error?.message || error);}
        this.busy=false;
    }

    async refresh() {
        const answer=await this.fetcher(this.url,{credentials:'omit',signal:AbortSignal.timeout(20000)});
        if (answer.status===404) {
            this.due=Infinity;
            if (this.pictured && await this.free()!==false) this.show.list([],new Uint16Array());
            return;
        }
        if (!answer.ok) return;
        const text=await limited(answer);
        const list=text===null?null:readCountries(text);
        if (!list) return;
        if (!this.pictured && list.names.length) {
            const picture=await this.fetcher(this.sheet,{signal:AbortSignal.timeout(60000)});
            if (!picture.ok) return;
            const data=await this.decode(await picture.blob());
            if (await this.free()===false) return;
            this.pictured=this.show.sheet(...data);
            if (!this.pictured) return;
        }
        if (await this.free()===false) return;
        this.show.list(list.names,list.cells);
    }
}
