export const LOBBY_STAGES=[
    {key:'folder',label:'Reading the client folder'},
    {key:'download',label:'Downloading the game files'},
    {key:'engine',label:'Starting the engine'},
    {key:'mount',label:'Registering the files'},
    {key:'prepare',label:'Preparing the lobby'},
    {key:'open',label:'Opening the client'},
    {key:'level',label:'Reading the lobby map'},
    {key:'config',label:'Reading the settings'},
    {key:'tables',label:'Reading the game tables'},
    {key:'scene',label:'Building the scene'},
    {key:'ground',label:'Building the ground'},
    {key:'upload',label:'Uploading to the graphics card'},
];

export const WORLD_STAGES=[
    {key:'world-prepare',label:'Preparing the map'},
    {key:'world-read',label:'Reading the map'},
    {key:'world-scene',label:'Building the scene'},
    {key:'world-upload',label:'Uploading to the graphics card'},
    {key:'world-runtime',label:'Building the world and interface'},
];

// A spectator goes straight into somebody else's world.
export const WATCH_STAGES=[...LOBBY_STAGES.slice(0,4),{key:'tune',label:'Tuning in'},...WORLD_STAGES];

export class LoadingModel {
    constructor(stages,now=()=>performance.now()) {
        this.stages=stages.map(stage=>({...stage,state:'waiting',startedAt:null,ms:null,detail:''}));
        this.now=now;
        this.startedAt=now();
        this.cursor=this.startedAt;
        this.finishedAt=null;
    }

    index(key) {return this.stages.findIndex(stage=>stage.key===key);}

    begin(key,detail='') {
        const at=this.index(key);
        if (at<0) return false;
        const stage=this.stages[at];
        if (stage.state==='running') {stage.detail=detail||stage.detail;return true;}
        for (const earlier of this.stages.slice(0,at)) if (earlier.state!=='done') this.settle(earlier);
        stage.state='running';
        stage.startedAt=this.now();
        stage.detail=detail;
        this.cursor=stage.startedAt;
        return true;
    }

    settle(stage) {
        const at=this.now();
        if (stage.state==='waiting') stage.ms=0;
        else {
            stage.ms=at-(stage.startedAt??this.cursor);
            this.cursor=at;
        }
        stage.state='done';
    }

    complete(key,detail='') {
        const at=this.index(key);
        if (at<0) return false;
        for (const earlier of this.stages.slice(0,at)) if (earlier.state!=='done') this.settle(earlier);
        const stage=this.stages[at];
        if (stage.state==='waiting') {stage.state='running';stage.startedAt=this.cursor;}
        if (stage.state!=='done') this.settle(stage);
        if (detail) stage.detail=detail;
        const next=this.stages[at+1];
        if (next && next.state==='waiting') {next.state='running';next.startedAt=this.now();}
        return true;
    }

    finish() {
        for (const stage of this.stages) if (stage.state!=='done') this.settle(stage);
        this.finishedAt=this.now();
    }

    get active() {return this.stages.find(stage=>stage.state==='running')||null;}
    get completed() {return this.stages.filter(stage=>stage.state==='done').length;}
    get fraction() {return this.finishedAt===null?this.completed/this.stages.length:1;}
    get elapsed() {return (this.finishedAt??this.now())-this.startedAt;}

    summary() {
        const seconds=value=>`${(value/1000).toFixed(2)} s`;
        const parts=this.stages.filter(stage=>stage.ms!==null).map(stage=>`${stage.label.toLowerCase()} ${seconds(stage.ms)}${stage.detail?` (${stage.detail})`:''}`);
        return `Loaded in ${seconds(this.elapsed)}: ${parts.join(' · ')}`;
    }
}

const PREPARATION_DETAIL=stats=>{
    if (!stats) return '';
    return stats.hit?'warm cache':'cold cache';
};
export {PREPARATION_DETAIL as preparationDetail};

export class LoadingView {
    constructor(root) {
        this.root=root;
        this.art=root.querySelector('.art');
        this.stage=root.querySelector('.stage');
        this.detail=root.querySelector('.detail');
        this.bar=root.querySelector('.bar i');
        this.steps=root.querySelector('.steps');
        this.model=null;
        this.noteText='';
    }

    show(model) {
        this.model=model;
        this.root.hidden=false;
        this.render();
    }

    hide() {
        this.root.hidden=true;
        this.model=null;
    }

    image(width,height,rgba) {
        this.art.width=width;
        this.art.height=height;
        this.art.getContext('2d').putImageData(new ImageData(new Uint8ClampedArray(rgba.buffer,rgba.byteOffset,rgba.byteLength),width,height),0,0);
        this.root.classList.add('with-art');
    }

    render() {
        const model=this.model;
        if (!model || this.root.hidden) return;
        const active=model.active;
        this.stage.textContent=active?`${active.label}…`:'Finishing…';
        this.detail.textContent=this.noteText||active?.detail||'';
        this.bar.style.width=`${Math.round(model.fraction*100)}%`;
        this.steps.replaceChildren(...model.stages.map(stage=>{
            const item=document.createElement('li');
            item.dataset.state=stage.state;
            const ms=stage.ms===null?'':` ${(stage.ms/1000).toFixed(2)} s`;
            item.textContent=`${stage.label}${stage.detail&&stage.state==='done'?` · ${stage.detail}`:''}${ms}`;
            return item;
        }));
    }
}
