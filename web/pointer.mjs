export function mobileControls(choice,win=globalThis) {
    if (choice==='desktop' || choice==='mobile') return choice==='mobile';
    return Boolean(win.matchMedia?.('(pointer: coarse)').matches);
}

export function textTarget(rects,x,y) {
    for (let i=0;i+3<rects.length;i+=4) {
        if (x>=rects[i] && y>=rects[i+1] && x<rects[i+2] && y<rects[i+3]) return true;
    }
    return false;
}

// Only forward moves for fingers that started on the game surface. Browser
// interruptions can release capture before a pointerup ever arrives.
export class TouchPointers {
    active=new Map();
    constructor(send) {this.send=send;}
    update(kind,{pointerId:id,offsetX:x,offsetY:y}) {
        if (kind==='leave' || (kind!=='down' && !this.active.has(id))) return;
        if (kind==='up' || kind==='cancel') this.active.delete(id);
        else this.active.set(id,[x,y]);
        this.send([kind,id,x,y]);
    }
    cancel() {
        for (const [id,[x,y]] of this.active) this.send(['cancel',id,x,y]);
        this.active.clear();
    }
}

// A finger never holds quite still. What it does before it has moved this far is a tap, and nobody needs to know.
const TAP=10;
export class TapFilter {
    from=null;
    passes(kind,{pointerType,offsetX:x,offsetY:y}) {
        if (pointerType!=='touch') return true;
        if (kind==='down') this.from=[x,y];
        else if (kind!=='move') this.from=null;
        else if (this.from && Math.hypot(x-this.from[0],y-this.from[1])<=TAP) return false;
        else this.from=null;
        return true;
    }
}

export class PointerDelta {
    last=null;
    update(kind,x,y) {
        const previous=this.last;
        this.last=kind==='leave' || kind==='cancel' ? null : [x,y];
        return kind==='move' && previous ? [x-previous[0],y-previous[1]] : [0,0];
    }
}

export function decodeCursor(bytes) {
    const view=new DataView(bytes.buffer,bytes.byteOffset,bytes.byteLength);
    const width=view.getUint16(0,true),height=view.getUint16(2,true);
    const hotspot=[view.getUint16(4,true),view.getUint16(6,true)];
    if (!width || !height || bytes.length!==8+width*height*4 || hotspot[0]>=width || hotspot[1]>=height) throw new Error('Invalid cursor');
    return {width,height,hotspot,rgba:new Uint8ClampedArray(bytes.slice(8))};
}

export class CursorBank {
    resources=[];
    current='default';
    constructor(render) { this.render=render; }
    load(resources) {
        this.resources=resources.map(bytes=>this.render(decodeCursor(bytes)));
        this.current=this.resources[0] || 'default';
        return this.current;
    }
    select(key,bytes) {
        if (key==='system') this.current='default';
        else if (key==='pointer') this.current='pointer';
        else if (key.startsWith('@')) {
            if (bytes) this.current=this.render(decodeCursor(bytes));
        } else if (this.resources[Number(key)]) this.current=this.resources[Number(key)];
        return this.current;
    }
}
