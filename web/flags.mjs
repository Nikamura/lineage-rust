import {FLAG_CODES} from './flag-codes.mjs';

const EVERY=3*60*1000;
const MOST_NAMES=10000,MOST_BYTES=512*1024;
const CELLS=new Map(FLAG_CODES.map((code,cell)=>[code,cell]));
const NAME=/^[^\s\p{C}]{1,16}$/u,DEVELOPER=/^[A-Za-z0-9]{3,12}$/;

/**
 * Names and the places of their flags from `{"countries":{"LT":["Name",...],...},"developers":{"AmberFox":["Name",...],...}}`,
 * and the bots with the public name of whoever runs them. The list comes from outside: what isn't a name of the game, a country
 * with a flag or a public name is left out. Null if it isn't such a list at all. Older servers send no developers.
 */
export function readCountries(text) {
    let lists;
    try {lists=JSON.parse(text);} catch {return null;}
    if (!isGroups(lists?.countries)) return null;
    const flags=grouped(lists.countries,code=>CELLS.get(code));
    const bots=grouped(lists.developers,developer=>DEVELOPER.test(developer)?developer:undefined);
    return {names:[...flags.keys()],cells:Uint16Array.from(flags.values()),bots:[...bots.keys()],developers:[...bots.values()]};
}

const isGroups=value=>Boolean(value) && typeof value==='object' && !Array.isArray(value);

/** What `meaning` makes of the key, for each name listed under it. */
function grouped(groups,meaning) {
    const found=new Map();
    if (!isGroups(groups)) return found;
    for (const [key,names] of Object.entries(groups)) {
        const value=meaning(key);
        if (value===undefined || !Array.isArray(names)) continue;
        for (const name of names) {
            if (found.size>=MOST_NAMES) break;
            if (typeof name==='string' && NAME.test(name)) found.set(name,value);
        }
    }
    return found;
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
 * Keeps the list of countries and developers fresh while somebody sees names. Without a list there is neither, one that fails to come
 * leaves the last one, and a server that has none (404) takes both away and isn't asked again. The picture is fetched with the first
 * name that has a country, and the developers don't wait for it.
 */
export class FlagList {
    constructor(url,sheet,show,free=async()=>true,{fetcher=fetch,decode=pixels}={}) {
        Object.assign(this,{url,sheet,show,free,fetcher:(...args)=>fetcher(...args),decode,due:0,busy:false,pictured:false,signed:false});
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
            if (!this.pictured && !this.signed || await this.free()===false) return;
            if (this.pictured) this.show.list([],new Uint16Array());
            this.sign([],[]);
            return;
        }
        if (!answer.ok) return;
        const text=await limited(answer);
        const list=text===null?null:readCountries(text);
        if (!list || await this.free()===false) return;
        this.sign(list.bots,list.developers);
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

    /** An empty list is only worth a word when there was one before. */
    sign(bots,developers) {
        if (bots.length || this.signed) this.show.developers(bots,developers);
        this.signed=bots.length>0;
    }
}
