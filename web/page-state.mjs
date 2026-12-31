// What the page keeps in the browser, and the size it gives the picture.
import {withStyle} from './hud-style.mjs';

export const VIEWER_LAYOUT='killer.viewer-layout';
// How a viewer's interface behaves.
const VIEWER_GAME=['[Game]','ScreenShotQuality=0','IsNative=True','MyName=True','NPCName=True','PledgeMemberName=True','PartyMemberName=True','OtherPCName=True','GroupName=True','TransparencyMode=True','ArrowMode=True','EnterChatting=True','OldChatting=True','ShowZoneTitle=False','ShowGameTipMsg=False','SystemMsgWnd=False','Is1ExpandShortcutWnd=False','Is2ExpandShortcutWnd=False','IsShortcutWndVertical=True'];

/** Where a viewer's own choices are, apart from the settings of the game they may play themselves. */
export const VIEWER_OPTIONS='killer.viewer-options';
const DETAILS={
    high:{TextureDetail:0,UseTrilinear:'True',AntiAliasing:2,RenderDeco:'True',PawnShadow:'True',RenderActorLimited:6,water:1},
    medium:{TextureDetail:1,UseTrilinear:'True',AntiAliasing:0,RenderDeco:'False',PawnShadow:'True',RenderActorLimited:6,water:1},
    low:{TextureDetail:2,UseTrilinear:'False',AntiAliasing:0,RenderDeco:'False',PawnShadow:'False',RenderActorLimited:5,water:0},
};
// Terrain, Actor, StaticMesh, StaticMeshLod and Pawn of [ClippingRange]. The game's own options end at `normal`.
const DISTANCES={near:[4,4,2,4,1.5],normal:[8,6,4,6,3],far:[12,10,8,10,3],farthest:[16,16,16,16,3]};
const FRAMES=[0,60,30];

/** The choices of a viewer with the missing and impossible ones replaced. `light`: a phone starts with less. */
export function viewerOptions(chosen,light=false) {
    const {detail,distance,frames,sound,music}=chosen && typeof chosen==='object'?chosen:{};
    const volume=(value,otherwise)=>typeof value==='number' && value>=0 && value<=1?value:otherwise;
    return {
        detail:Object.hasOwn(DETAILS,detail)?detail:light?'low':'high',
        distance:Object.hasOwn(DISTANCES,distance)?distance:light?'near':'far',
        frames:FRAMES.includes(frames)?frames:0,
        sound:volume(sound,.5),
        music:volume(music,.3),
    };
}

/** The game's option file for the choices of a viewer. */
export function viewerSettings({detail,distance,sound,music}) {
    const {water,...video}=DETAILS[detail],[terrain,actor,mesh,lod,pawn]=DISTANCES[distance];
    const section=(name,values)=>[`[${name}]`,...Object.entries(values).map(([key,value])=>`${key}=${value}`)];
    // The marks say that nothing of this is left for the engine to correct.
    return [
        ...section('Video',{...video,ModelDetail:0,SkipAnim:0,Gamma:'0.800000',PostProc:0,IsKeepMinFrameRate:'False',SharpOnComputers:'True',ShadowsOnComputers:'True',FarOnComputers:'True'}),
        ...VIEWER_GAME,
        ...section('Audio',{SoundVolume:sound.toFixed(6),MusicVolume:music.toFixed(6),WavVoiceVolume:'0.000000',OggVoiceVolume:'0.000000',AudioMuteOn:'False',StartsWithSound:'True',MuteIsHeeded:'True'}),
        ...section('L2WaterEffect',{EffectType:water,IsUseEffect:water?'True':'False'}),
        ...section('ClippingRange',{Terrain:terrain.toFixed(6),Actor:actor.toFixed(6),StaticMesh:mesh.toFixed(6),StaticMeshLod:lod.toFixed(6),Pawn:pawn.toFixed(6)}),
        '[FirstRun]','FirstRun=2','',
    ].join('\r\n');
}

export function savedViewerOptions(storage,light=false) {
    try { return viewerOptions(JSON.parse(storage().getItem(VIEWER_OPTIONS)),light); } catch { return viewerOptions(null,light); }
}

/** Keeps the choices of a viewer. None at all forgets them, so that the defaults of a later version count again. */
export function keepViewerOptions(storage,chosen,light=false) {
    const options=viewerOptions(chosen,light),any=Object.keys(chosen || {}).length>0;
    try { if (any) storage().setItem(VIEWER_OPTIONS,JSON.stringify(options)); else storage().removeItem(VIEWER_OPTIONS); } catch {}
    return options;
}

/** What the engine starts with. A viewer only reads, and nothing of how the player set their own game. */
export function savedState(storage,spectator,style,warn=()=>{},light=false) {
    const read=(key,otherwise='')=>{try { return storage().getItem(key) || otherwise; } catch { return otherwise; }};
    if (spectator) {
        const options=savedViewerOptions(storage,light);
        return {preferences:withStyle('',style),settings:JSON.stringify({'option.ini':viewerSettings(options)}),login:'',frameLimit:options.frames,viewerLayout:read(VIEWER_LAYOUT)};
    }
    const frameLimit=Number(read('killer.frame-limit')) || 0;
    let preferences='',settings='{}';
    try { preferences=storage().getItem('killer.hud') || ''; settings=storage().getItem('killer.settings') || '{}'; }
    catch {warn('Could not read the preferences saved in this browser.');}
    preferences=withStyle(preferences,style);
    try { storage().setItem('killer.hud',preferences); } catch {}
    return {preferences,settings,login:read('killer.login'),frameLimit,viewerLayout:''};
}

const KEPT={preferences:'killer.hud',settings:'killer.settings',frameLimit:'killer.frame-limit',login:'killer.login',viewerLayout:VIEWER_LAYOUT};

/** Keeps what the engine reports. Whether the message was one of those. */
export function keepState(storage,spectator,data,warn=()=>{}) {
    const key=Object.hasOwn(KEPT,data.type) && KEPT[data.type];
    if (!key) return false;
    // The game a viewer plays themselves keeps its settings, and a player has no layout for watching.
    if (spectator!==(data.type==='viewerLayout')) return true;
    const text=data.type==='frameLimit'?String(data.value):data.text;
    try { if (data.type==='login' && !text) storage().removeItem(key); else storage().setItem(key,text); }
    catch {if (!spectator) warn(data.type==='login'?'Could not save the login in this browser.':'Could not save preferences in this browser.');}
    return true;
}

/** The size of the picture in pixels, and how many of them make a point of the page. */
export function pictureSize(view) {
    const scale=view.devicePixelRatio;
    return {width:Math.max(1,Math.round(view.innerWidth*scale)),height:Math.max(1,Math.round(view.innerHeight*scale)),scale};
}

/** Calls back when the page gets another size or density. Another monitor may change the density without a resize, and no event is sure to tell. */
export function followPicture(view,changed) {
    let density=view.devicePixelRatio;
    const tell=()=>{density=view.devicePixelRatio;changed();};
    view.addEventListener('resize',tell);
    view.setInterval(()=>{if (view.devicePixelRatio!==density) tell();},500);
}
