import test from 'node:test';
import assert from 'node:assert/strict';
import {savedState,keepState,pictureSize,followPicture,viewerOptions,keepViewerOptions} from './page-state.mjs';

const OPTIONS='[Video]\r\nAntiAliasing=4\r\n\r\n[Game]\r\nIs2ExpandShortcutWnd=True\r\nNPCName=False\r\n\r\n[Audio]\r\nSoundVolume=0.300000\r\n';
function browser(entries) {
    const values=new Map(Object.entries(entries)),writes=[];
    return {values,writes,storage:()=>({getItem:key=>values.get(key) ?? null,setItem(key,value){writes.push(key);values.set(key,value);},removeItem(key){writes.push(key);values.delete(key);}})};
}
const played=()=>browser({
    'killer.settings':JSON.stringify({'windowsinfo.ini':'[12]\r\nposX=300','chatfilter.ini':'[entire_tab]\r\nsystem=True','option.ini':OPTIONS}),
    'killer.hud':'modern=true\nscale=2\n','killer.login':'secret','killer.frame-limit':'30','killer.viewer-layout':'large place 12 left 5 top 7\n',
});

const option=(text,key)=>new RegExp(`^${key}=(.*)$`,'m').exec(text)?.[1].trim();

test('a viewer starts with fixed windows and graphics and sound of their own, whatever the player set',()=>{
    const {storage,writes}=played();
    const state=savedState(storage,true,'classic');
    const files=JSON.parse(state.settings),text=files['option.ini'];
    assert.deepEqual(Object.keys(files),['option.ini']);
    assert.deepEqual(['TextureDetail','IsKeepMinFrameRate','AntiAliasing','SoundVolume','AudioMuteOn','Terrain','NPCName','Is2ExpandShortcutWnd'].map(key=>option(text,key)),['0','False','2','0.500000','False','12.000000','True','False']);
    for (const section of ['Video','Game','Audio','L2WaterEffect','ClippingRange']) assert.equal(text.split(`[${section}]`).length,2,section);
    assert.deepEqual([state.preferences,state.login,state.frameLimit,state.viewerLayout],['modern=false\n','',0,'large place 12 left 5 top 7\n']);
    assert.deepEqual(writes,[]);
});

test('what a viewer chooses is kept, checked, and forgotten by a reset',()=>{
    const {storage,values,writes}=played();
    const chosen={detail:'low',distance:'farthest',frames:30,sound:0,music:1};
    assert.deepEqual(keepViewerOptions(storage,chosen),chosen);
    assert.deepEqual(writes,['killer.viewer-options']);
    const state=savedState(storage,true,'classic'),text=JSON.parse(state.settings)['option.ini'];
    assert.deepEqual([state.frameLimit,...['TextureDetail','Terrain','SoundVolume','MusicVolume'].map(key=>option(text,key))],[30,'2','16.000000','0.000000','1.000000']);
    const defaults={detail:'high',distance:'far',frames:0,sound:.5,music:.3};
    assert.deepEqual(keepViewerOptions(storage,{detail:'constructor',distance:7,frames:45,sound:'loud',music:-1}),defaults);
    assert.deepEqual(keepViewerOptions(storage,{}),defaults);
    assert.equal(values.has('killer.viewer-options'),false);
});

test('a phone starts with less',()=>{
    const {storage}=browser({});
    assert.deepEqual(viewerOptions(null,true),{detail:'low',distance:'near',frames:0,sound:.5,music:.3});
    assert.equal(option(JSON.parse(savedState(storage,true,'classic',undefined,true).settings)['option.ini'],'Terrain'),'4.000000');
    assert.equal(viewerOptions({distance:'normal'},true).distance,'normal');
});

test('nothing of the player is written while watching',()=>{
    const {storage,writes,values}=played();
    for (const type of ['preferences','settings','login','frameLimit','viewerLayout']) assert.equal(keepState(storage,true,{type,text:'new',value:60}),true);
    assert.deepEqual(writes,['killer.viewer-layout']);
    assert.equal(values.get('killer.login'),'secret');
    assert.equal(keepState(storage,true,{type:'onAir'}),false);
});

test('a player keeps everything as before, and no layout for watching',()=>{
    const {storage,writes,values}=played();
    const settings=values.get('killer.settings');
    assert.deepEqual(savedState(storage,false,'classic'),{preferences:'modern=false\nscale=2\n',settings,login:'secret',frameLimit:30,viewerLayout:''});
    assert.deepEqual(writes.splice(0),['killer.hud']);
    for (const type of ['preferences','settings','login','frameLimit','viewerLayout']) keepState(storage,false,{type,text:'new',value:60});
    assert.deepEqual(writes,['killer.hud','killer.settings','killer.login','killer.frame-limit']);
    assert.equal(values.get('killer.frame-limit'),'60');
    keepState(storage,false,{type:'login',text:''});
    assert.equal(values.has('killer.login'),false);
});

test('a browser without storage and damaged settings still start',()=>{
    const warnings=[],storage=()=>{throw new Error('blocked');};
    assert.equal(savedState(storage,false,'classic',text=>warnings.push(text)).settings,'{}');
    assert.match(savedState(storage,true,'classic',text=>warnings.push(text)).settings,/TextureDetail=0/);
    assert.equal(warnings.length,1);
    assert.equal(keepViewerOptions(storage,{detail:'low'}).detail,'low');
    for (const text of ['','{','null','[]','5']) assert.equal(savedState(browser({'killer.viewer-options':text}).storage,true,'classic').frameLimit,0);
});

test('the picture follows the size and the density of the page',()=>{
    let resized,look,changes=0;
    const view={innerWidth:800,innerHeight:600,devicePixelRatio:1,addEventListener:(type,call)=>{assert.equal(type,'resize');resized=call;},setInterval:call=>{look=call;}};
    followPicture(view,()=>changes++);
    assert.deepEqual(pictureSize(view),{width:800,height:600,scale:1});
    look();
    assert.equal(changes,0);
    resized();
    assert.equal(changes,1);
    // Another monitor: the same points, other pixels.
    view.devicePixelRatio=1.5;
    look();look();
    assert.equal(changes,2);
    assert.deepEqual(pictureSize(view),{width:1200,height:900,scale:1.5});
    // The zoom of the browser comes with a resize, which tells it once.
    view.devicePixelRatio=2;
    resized();look();
    assert.equal(changes,3);
});
