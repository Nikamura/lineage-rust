#!/usr/bin/env node
// Drives a built client in headless Chromium through the input of a real page: nothing a viewer does makes a command for the
// server, and picture and mouse still match after the density of the screen changed, for a viewer and for a player.
//
//   node scripts/viewer_check.mjs <address of the client> <channel> <another channel> [folder for pictures]
//
// The address needs game files (`config.clientUrl`) and the stream of both channels, recorded or live.
import {spawn} from 'node:child_process';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const [,,address,first,second,pictures]=process.argv;
if (!second) throw new Error('usage: viewer_check.mjs <address> <channel> <another channel> [folder]');
const sleep=ms=>new Promise(resolve=>setTimeout(resolve,ms));
const profile=fs.mkdtempSync(path.join(os.tmpdir(),'viewer-check-'));
const chrome=spawn(process.env.CHROMIUM || 'chromium',['--headless=new','--no-first-run','--mute-audio','--enable-unsafe-webgpu','--enable-features=Vulkan',
    '--disable-vulkan-surface','--ignore-gpu-blocklist','--use-angle=vulkan','--remote-debugging-port=0',`--user-data-dir=${profile}`,'about:blank'],{stdio:'ignore'});

// Runs before the page: keeps its worker, and counts what goes out from the page.
const HOOK=`{
    const Original=Worker;window.workers=[];window.sent=[];window.answers=[];
    window.Worker=class extends Original {constructor(...args) {super(...args);window.workers.push(this);
        this.addEventListener('message',({data})=>{if (data?.type==='remoteStats') window.answers.shift()?.(data.stats);if (data?.type==='entered') window.entered=data.name;if (data?.type==='viewerLayout') window.arranged=(window.arranged || 0)+1;});}};
    const send=WebSocket.prototype.send;WebSocket.prototype.send=function(data) {window.sent.push(String(data));return send.call(this,data);};
}`;

async function tab(query,width,height) {
    const port=fs.readFileSync(path.join(profile,'DevToolsActivePort'),'utf8').split('\n')[0];
    const target=await (await fetch(`http://127.0.0.1:${port}/json/new?about:blank`,{method:'PUT'})).json();
    const socket=new WebSocket(target.webSocketDebuggerUrl);
    await new Promise(resolve=>{socket.onopen=resolve;});
    let id=0;const waiting=new Map(),log=[],requests=[],sockets=[];
    const send=(method,params={},sessionId)=>new Promise(resolve=>{const n=++id;waiting.set(n,resolve);socket.send(JSON.stringify({id:n,method,params,sessionId}));});
    socket.onmessage=({data})=>{
        const {id:answer,method,params,result}=JSON.parse(data);
        if (answer) {waiting.get(answer)?.(result);waiting.delete(answer);}
        else if (method==='Runtime.consoleAPICalled') log.push(params.args.map(arg=>arg.value ?? arg.description).join(' '));
        else if (method==='Network.requestWillBeSent') requests.push(`${params.request.method} ${params.request.url}`);
        else if (method==='Network.webSocketCreated') sockets.push(params.url);
        // The engine runs in a worker, whose traffic the page doesn't see.
        else if (method==='Target.attachedToTarget') void send('Network.enable',{},params.sessionId).then(()=>send('Runtime.runIfWaitingForDebugger',{},params.sessionId));
    };
    const evaluate=async expression=>{
        const {result,exceptionDetails}=await send('Runtime.evaluate',{expression,awaitPromise:true,returnByValue:true});
        if (exceptionDetails) throw new Error(exceptionDetails.exception?.description || exceptionDetails.text);
        return result.value;
    };
    const metrics=(w,h,deviceScaleFactor)=>send('Emulation.setDeviceMetricsOverride',{width:w,height:h,deviceScaleFactor,mobile:false});
    for (const domain of ['Runtime','Page','Network']) await send(`${domain}.enable`);
    await send('Target.setAutoAttach',{autoAttach:true,waitForDebuggerOnStart:true,flatten:true});
    await metrics(width,height,1);
    await send('Page.addScriptToEvaluateOnNewDocument',{source:HOOK});
    await send('Page.navigate',{url:`${address}?${query}`});
    const mouse=(type,x,y,more={})=>send('Input.dispatchMouseEvent',{type,x,y,button:'none',...more});
    return {log,requests,sockets,evaluate,metrics,mouse,send,
        async until(done,what,seconds=90) {for (let i=0;i<seconds*4;i++) {if (await done()) return;await sleep(250);}throw new Error(`${what} did not happen. Last lines:\n${log.slice(-6).join('\n')}`);},
        post:message=>evaluate(`workers[0].postMessage(${JSON.stringify(message)})`),
        stats:()=>evaluate(`new Promise(resolve=>{answers.push(resolve);workers[0].postMessage({type:'statsRequest'});})`),
        async picture(name) {
            if (!pictures) return;
            const url=await evaluate(`(async()=>{const image=await createImageBitmap(document.querySelector('#game'));const copy=document.createElement('canvas');copy.width=image.width;copy.height=image.height;copy.getContext('2d').drawImage(image,0,0);return copy.toDataURL();})()`);
            fs.writeFileSync(path.join(pictures,`${name}.png`),Buffer.from(url.split(',')[1],'base64'));
        }};
}

/** The mouse with every button and the keyboard, all over the picture. */
async function play(page,width,height) {
    for (let y=6;y<height;y+=height/9) for (let x=6;x<width;x+=width/14) {
        const button=['left','left','left','right','middle'][Math.round(x+y)%5],buttons={left:1,right:2,middle:4}[button];
        await page.mouse('mouseMoved',x,y);
        for (const clickCount of [1,2]) {
            await page.mouse('mousePressed',x,y,{button,buttons,clickCount});
            await page.mouse('mouseReleased',x,y,{button,clickCount});
        }
        await page.mouse('mousePressed',x,y,{button,buttons,clickCount:1});
        await page.mouse('mouseMoved',(x+width/3)%width,(y+height/3)%height,{button,buttons});
        await page.mouse('mouseReleased',(x+width/3)%width,(y+height/3)%height,{button,clickCount:1});
        await page.mouse('mouseWheel',x,y,{deltaX:0,deltaY:x%2<1?-120:120});
    }
    await page.evaluate(`document.querySelector('#game').focus()`);
    for (let code=8;code<=222;code++) for (const modifiers of [0,1]) {
        const key=code>=48&&code<=90?String.fromCharCode(code).toLowerCase():code===13?'Enter':'Unidentified';
        for (const type of ['keyDown','keyUp']) await page.send('Input.dispatchKeyEvent',{type,key,modifiers,windowsVirtualKeyCode:code,...(type==='keyDown'&&key.length===1?{text:key}:{})});
    }
    await page.post({type:'paste',text:'hello'});
    await sleep(500);
}

try {
    for (let i=0;i<80 && !fs.existsSync(path.join(profile,'DevToolsActivePort'));i++) await sleep(250);
    await sleep(2500);
    const page=await tab(`watch=${encodeURIComponent(first)}`,1300,731);
    /** Plays with everything on a channel once its world is there, and counts what that made. */
    let before='{}';
    const check=async name=>{
        await page.until(async()=>await page.evaluate('window.entered')===name,`entering the world of ${name}`);
        await page.post({type:'interface',value:true});
        // By itself the game asks for the cooldowns when the skills and the shortcuts of a world arrive, after it was entered.
        // From then on it has to stay quiet.
        let own,last='',quiet=0;
        await page.until(async()=>{
            const now=JSON.stringify(own=(await page.stats()).withheld);
            quiet=now===last && now!==before?quiet+1:0;
            last=now;
            await sleep(1500);
            return quiet===3;
        },'the requests of a new world and a quiet game after them',30);
        before=last;
        await page.picture(name);
        const arranged=await page.evaluate('window.arranged || 0');
        await play(page,1300,731);
        assert.ok(await page.evaluate('window.arranged || 0')>arranged,`the input reached the windows of ${name}`);
        assert.deepEqual((await page.stats()).withheld,own,`commands made on ${name}`);
        console.log(`ok: a viewer of ${name} makes no command. By itself the game made ${last}`);
    };
    await check(first);
    // As the website does, but straight to the worker: the page listens to its parent only.
    await page.post({type:'watch',name:second,feed:new URL('/live-api/tv/stream',address).href});
    await check(second);
    assert.deepEqual([page.sockets,await page.evaluate('sent')],[[],[]],'no connection to a game server');
    assert.deepEqual(page.requests.filter(request=>!request.startsWith('GET ')),[],'nothing but reading');
    console.log('ok: nothing was sent');

    for (const scale of [2,1.25]) {
        await page.metrics(1300,731,scale);
        await page.until(async()=>(await page.stats()).scale===scale,`density ${scale} for a viewer`,10);
        await sleep(500);
        assert.deepEqual((await page.stats()).interface,[1300,731],`points of the interface at ${scale}`);
    }
    await page.picture('density-viewer');
    console.log('ok: another density for a viewer');

    const player=await tab('mode=demo&ui=desktop',1000,600);
    await player.until(async()=>player.log.some(line=>line.startsWith('Loaded in')) && (await player.stats()).interface,'the demo world');
    assert.deepEqual((await player.stats()).interface,[1000,600]);
    for (const scale of [2,1.25]) {
        await player.metrics(1000,600,scale);
        await player.until(async()=>(await player.stats()).scale===scale,`density ${scale} for a player`,10);
        await sleep(500);
        assert.deepEqual((await player.stats()).interface,[1000,600],`points of the interface at ${scale}`);
    }
    await player.picture('density-player');
    console.log('ok: another density for a player');
} finally {
    const gone=new Promise(resolve=>chrome.once('exit',resolve));
    chrome.kill();
    await gone;
    fs.rmSync(profile,{recursive:true,force:true,maxRetries:5,retryDelay:200});
}
