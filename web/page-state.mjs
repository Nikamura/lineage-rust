// What the page keeps in the browser, and the size it gives the picture.
import {withStyle} from './hud-style.mjs';

export const VIEWER_LAYOUT='killer.viewer-layout';
// How a viewer's interface behaves. How the player set theirs has no say in it.
const VIEWER_GAME=['[Game]','ScreenShotQuality=0','IsNative=True','MyName=True','NPCName=True','PledgeMemberName=True','PartyMemberName=True','OtherPCName=True','GroupName=True','TransparencyMode=True','ArrowMode=True','EnterChatting=True','OldChatting=True','ShowZoneTitle=False','ShowGameTipMsg=False','SystemMsgWnd=False','Is1ExpandShortcutWnd=False','Is2ExpandShortcutWnd=False','IsShortcutWndVertical=True'];

/** The player's settings without the places of their windows and the options of their interface: graphics and sound remain. */
export function viewerSettings(text) {
    let files;
    try { files=JSON.parse(text); } catch { return '{}'; }
    const options=Object.entries(files || {}).find(([name,value])=>name.toLowerCase()==='option.ini' && typeof value==='string');
    if (!options) return '{}';
    let game=false;
    const lines=options[1].split(/\r?\n/).filter(line=>{
        const section=/^\s*\[([^\]]*)\]/.exec(line);
        if (section) game=section[1].trim().toLowerCase()==='game';
        return !game;
    });
    return JSON.stringify({'option.ini':[...lines,...VIEWER_GAME,''].join('\r\n')});
}

/** What the engine starts with. A viewer only reads. */
export function savedState(storage,spectator,style,warn=()=>{}) {
    const read=(key,otherwise='')=>{try { return storage().getItem(key) || otherwise; } catch { return otherwise; }};
    const frameLimit=Number(read('killer.frame-limit')) || 0;
    if (spectator) return {preferences:withStyle('',style),settings:viewerSettings(read('killer.settings','{}')),login:'',frameLimit,viewerLayout:read(VIEWER_LAYOUT)};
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
