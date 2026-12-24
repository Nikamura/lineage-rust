import test from 'node:test';
import assert from 'node:assert/strict';
import {savedState,keepState,pictureSize,followPicture,viewerSettings} from './page-state.mjs';

const OPTIONS='[Video]\r\nAntiAliasing=4\r\n\r\n[Game]\r\nIs2ExpandShortcutWnd=True\r\nNPCName=False\r\n\r\n[Audio]\r\nSoundVolume=0.300000\r\n';
function browser(entries) {
    const values=new Map(Object.entries(entries)),writes=[];
    return {values,writes,storage:()=>({getItem:key=>values.get(key) ?? null,setItem(key,value){writes.push(key);values.set(key,value);},removeItem(key){writes.push(key);values.delete(key);}})};
}
const played=()=>browser({
    'killer.settings':JSON.stringify({'windowsinfo.ini':'[12]\r\nposX=300','chatfilter.ini':'[entire_tab]\r\nsystem=True','option.ini':OPTIONS}),
    'killer.hud':'modern=true\nscale=2\n','killer.login':'secret','killer.frame-limit':'30','killer.viewer-layout':'large place 12 left 5 top 7\n',
});

test('a viewer starts with fixed windows, and the graphics and sound of the player',()=>{
    const {storage,writes}=played();
    const state=savedState(storage,true,'classic');
    const files=JSON.parse(state.settings);
    assert.deepEqual(Object.keys(files),['option.ini']);
    assert.match(files['option.ini'],/AntiAliasing=4/);
    assert.match(files['option.ini'],/SoundVolume=0\.300000/);
    assert.match(files['option.ini'],/Is2ExpandShortcutWnd=False/);
    assert.match(files['option.ini'],/NPCName=True/);
    assert.equal(files['option.ini'].match(/\[Game\]/g).length,1);
    assert.deepEqual([state.preferences,state.login,state.frameLimit,state.viewerLayout],['modern=false\n','',30,'large place 12 left 5 top 7\n']);
    assert.deepEqual(writes,[]);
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
    for (const spectator of [true,false]) assert.equal(savedState(storage,spectator,'classic',text=>warnings.push(text)).settings,'{}');
    assert.equal(warnings.length,1);
    for (const text of ['','{','null','[]','{"option.ini":5}']) assert.equal(viewerSettings(text),'{}');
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
