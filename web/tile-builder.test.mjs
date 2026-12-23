import test from 'node:test';
import assert from 'node:assert/strict';
import {TileBuilder} from './tile-builder.mjs';

const order=(id,tile)=>JSON.stringify({id,tile,seam:['','22_22',''],ground:false});

function setup() {
    const orders=[],answers=[],runs=[],wanted={value:true};
    const main={files:['file'],version:'v',trusted:true,module:'module',paths:new Set()};
    const client={
        take_tile_order:()=>orders.shift(),tile_wanted:()=>wanted.value,settings:()=>'{}',
        tile_prepared:(...answer)=>{answers.push(['prepared',...answer]);},
        tile_failed:(...answer)=>{answers.push(['failed',...answer]);},
    };
    const create=(...args)=>{
        const run={args,cancelled:false};
        runs.push(run);
        return {
            run:(...work)=>{run.work=work;return new Promise((resolve,reject)=>{run.resolve=resolve;run.reject=reject;});},
            cancel() {run.cancelled=true;run.reject(new Error('cancelled'));},
        };
    };
    return {orders,answers,runs,wanted,main,builder:new TileBuilder(client,()=>main,task=>task(),create)};
}
const turn=()=>new Promise(resolve=>setImmediate(resolve));

test('an ordered tile is prepared with the files of the page and handed to the engine',async()=>{
    const {orders,answers,runs,main,builder}=setup();
    builder.poll();
    assert.equal(runs.length,0);
    orders.push(order(1,'22_21'));
    builder.poll();
    assert.deepEqual(runs[0].args,[main.files,'v',undefined,undefined,true,'module']);
    assert.deepEqual(runs[0].work,['22_21','{}',{seam:['','22_22',''],ground:false}]);
    runs[0].resolve({scene:'scene',trace:'trace',paths:['/client/maps/22_21.unr']});
    await turn();
    assert.deepEqual(answers,[['prepared',1,'scene','trace']]);
    assert.ok(main.paths.has('/client/maps/22_21.unr'));
});

test('the engine hears what went wrong, so that it can build the tile itself',async()=>{
    const {orders,answers,runs,builder}=setup();
    orders.push(order(1,'22_21'));
    builder.poll();
    runs[0].reject(new Error('out of memory'));
    await turn();
    assert.deepEqual(answers,[['failed',1,'out of memory',false]]);
});

test('the engine hears that a tile may be tried again when the server only refuses its files for now',async()=>{
    const {orders,answers,runs,builder}=setup();
    orders.push(order(1,'22_21'));
    builder.poll();
    runs[0].reject(Object.assign(new Error('refused'),{refused:true}));
    await turn();
    assert.deepEqual(answers,[['failed',1,'refused',true]]);
});

test('a new order takes the place of the one before',async()=>{
    const {orders,answers,runs,builder}=setup();
    orders.push(order(1,'22_21'),order(2,'23_21'));
    builder.poll();
    builder.poll();
    assert.equal(runs[0].cancelled,true);
    runs[1].resolve({scene:'scene',trace:'trace',paths:[]});
    await turn();
    assert.deepEqual(answers,[['prepared',2,'scene','trace']]);
});

test('a tile that nobody wants any more is not prepared to the end',async()=>{
    const {orders,answers,runs,wanted,builder}=setup();
    orders.push(order(1,'22_21'));
    builder.poll();
    builder.poll();
    assert.equal(runs[0].cancelled,false);
    wanted.value=false;
    builder.poll();
    assert.equal(runs[0].cancelled,true);
    await turn();
    assert.deepEqual(answers,[]);
});
