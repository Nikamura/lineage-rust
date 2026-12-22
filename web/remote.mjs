export function encodePath(path) {
    return path.split('/').map(encodeURIComponent).join('/');
}

// 40 bits: a File posted to a worker can come out with a longer timestamp one millisecond off, and the
// prepared scenes are keyed by it.
export const stamp=sha256=>parseInt(sha256.slice(0,10),16) || 0;

export function relative(name) {
    return name.slice(name.indexOf('/')+1).toLowerCase();
}

export function remoteEntries(base,manifest,root='client') {
    const origin=base.replace(/\/+$/,'');
    if (!Array.isArray(manifest?.files)) throw new Error('Invalid client manifest.');
    return manifest.files.map(({path,size,sha256})=>{
        if (typeof path!=='string' || !Number.isInteger(size) || size<0 || typeof sha256!=='string') throw new Error('Invalid client manifest.');
        if (path.startsWith('/') || path.split('/').includes('..')) throw new Error('Invalid client manifest.');
        return [`${root}/${path}`,{url:`${origin}/${encodePath(path)}`,size,lastModified:stamp(sha256),sha256}];
    });
}

export async function loadRemoteClient(base,fetcher=fetch) {
    const response=await fetcher(`${base.replace(/\/+$/,'')}/manifest.json`,{cache:'no-cache'});
    if (!response.ok) throw new Error(`Could not read the client file list (HTTP ${response.status}).`);
    const entries=remoteEntries(base,await response.json());
    if (!entries.some(([name])=>name.toLowerCase().startsWith('client/system/')) ||
        !entries.some(([name])=>name.toLowerCase()==='client/maps/lobby.unr')) {
        throw new Error('The client file list does not contain system and maps/lobby.unr.');
    }
    return entries;
}

// iPadOS can request a desktop site and identify as a Mac. Keep the choice
// independent of the HUD so a keyboard or trackpad doesn't change storage.
export function streamAssets(nav,search) {
    return /iPhone|iPad|iPod/.test(nav.userAgent) ||
        (nav.platform==='MacIntel' && nav.maxTouchPoints>1) ||
        new URLSearchParams(search).get('stream')==='1';
}
