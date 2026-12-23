import {Preparation} from './preparation-cache.mjs';

// Has a worker prepare the map tiles that the engine asks for while the player walks.
export class TileBuilder {
    // `main` returns the preparation of the page's worlds, whose files this uses. `idle` runs something when the engine is free.
    constructor(client,main,idle,create=(...args)=>new Preparation(...args)) {
        this.client=client;
        this.main=main;
        this.idle=idle;
        this.create=create;
        this.current=null;
    }

    poll() {
        const order=this.client.take_tile_order();
        if (order) void this.build(JSON.parse(order));
        // After a teleport nobody needs the tile any more.
        else if (this.current && !this.client.tile_wanted()) this.cancel();
    }

    // The engine wants only what it asked for last.
    async build({id,tile,seam,ground}) {
        this.cancel();
        const main=this.main();
        const mine=this.current=this.create(main.files,main.version,undefined,undefined,main.trusted,main.module);
        try {
            const {scene,trace,paths}=await mine.run(tile,this.client.settings(),{seam,ground});
            for (const path of paths) main.paths.add(path);
            this.idle(()=>this.client.tile_prepared(id,scene,trace));
        } catch (error) {
            if (this.current===mine) this.idle(()=>this.client.tile_failed(id,String(error?.message || error),Boolean(error?.refused)));
        }
    }

    cancel() {
        const current=this.current;
        this.current=null;
        current?.cancel();
    }
}
