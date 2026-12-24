const STEP=24;      // Milliseconds of loading for each picture of the loading screen.
const HIDDEN=250;   // Without a picture for so long, nobody is looking.

// Whether a picture was drawn. A hidden page draws none, and loads without them.
const picture=()=>new Promise(resolve=>{
    const timer=setTimeout(()=>resolve(false),HIDDEN);
    requestAnimationFrame(()=>{clearTimeout(timer);resolve(true);});
});

// Brings the player into the world and returns what the engine says about it, or nothing if `current` turned false meanwhile.
// A map that nobody has prepared is built first, also a little for each picture.
export async function enterWorld(client,prepared,current,next=picture) {
    client.begin_world(prepared?.scene,prepared?.trace);
    let step=STEP;
    for (;;) {
        const entered=client.step_world(step);
        if (entered) return entered;
        step=await next()?STEP:1000;
        if (!current()) return;
    }
}
