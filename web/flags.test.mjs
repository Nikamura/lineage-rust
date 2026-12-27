import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {FlagList,readCountries} from './flags.mjs';
import {FLAG_CODES} from './flag-codes.mjs';

const place=code=>FLAG_CODES.indexOf(code);
const read=value=>{const list=readCountries(typeof value==='string'?value:JSON.stringify(value));return list && {names:list.names,cells:[...list.cells]};};

test('names get the place of the flag of their country',()=>{
    assert.deepEqual(read({time:1,countries:{LT:['Hemorojus','Žirgas'],PL:['Zbinik']}}),{names:['Hemorojus','Žirgas','Zbinik'],cells:[place('LT'),place('LT'),place('PL')]});
    assert.deepEqual(read({countries:{}}),{names:[],cells:[]});
});

test('what is no country or no name of the game is left out',()=>{
    assert.deepEqual(read({countries:{LT:['Good','two words','','A'.repeat(17),'line\nbreak','right\u202eleft',7,null,{}],lt:['Small'],ZZ:['Unknown'],__proto__:['Proto'],constructor:['Object'],PL:'Text',DE:{0:'Object'}}}),{names:['Good'],cells:[place('LT')]});
    for (const text of ['','<html>','null','7','[]','{}','{"countries":null}','{"countries":["LT"]}','{"countries":"LT"}']) assert.equal(read(text),null,text);
});

const signed=value=>{const {bots,developers}=readCountries(JSON.stringify({countries:{},...value}));return Object.fromEntries(bots.map((bot,index)=>[bot,developers[index]]));};

test('bots get the public name of whoever runs them',()=>{
    assert.deepEqual(signed({developers:{KKK:['MotherGoose','Honkules'],AmberFox:['Žirgas']}}),{MotherGoose:'KKK',Honkules:'KKK',Žirgas:'AmberFox'});
    assert.deepEqual(signed({}),{},'a server from before');
    assert.deepEqual(signed({developers:{KKK:['two words',7,'Good'],'a b c':['Spaces'],ab:['Short'],ThirteenChars:['Long'],'<b>x</b>':['Tag'],Fox:'Text'}}),{Good:'KKK'});
    for (const developers of [null,7,'KKK',['KKK']]) assert.deepEqual(signed({developers}),{});
});

test('a list of too many names is cut',()=>{
    assert.equal(read({countries:{LT:Array.from({length:12000},(_,index)=>`N${index}`)}}).names.length,10000);
});

test('the picture holds a flag for each of the codes',()=>{
    assert.equal(new Set(FLAG_CODES).size,FLAG_CODES.length);
    assert.ok(FLAG_CODES.every(code=>/^[A-Z]{2}$/.test(code)));
    const webp=readFileSync(new URL('./art/flags.webp',import.meta.url));
    assert.equal(webp.toString('latin1',12,16),'VP8L');
    const bits=webp.readUInt32LE(21);
    const [width,height]=[(bits&0x3fff)+1,(bits>>>14&0x3fff)+1];
    assert.equal(width,512);
    assert.equal(height,Math.ceil(FLAG_CODES.length/16)*24);
    assert.ok(webp.length<30000);
});

function served(answers) {
    const asked=[],shown=[];
    const fetcher=async url=>{
        asked.push(url);
        const answer=url==='sheet'?answers.sheet ?? {}:answers.list;
        if (answer instanceof Error) throw answer;
        return {ok:(answer.status ?? 200)===200,status:answer.status ?? 200,body:answer.body ?? new Blob([answer.text ?? '']).stream(),blob:async()=>'picture'};
    };
    const show={sheet:(...picture)=>{shown.push(['sheet',...picture]);return true;},list:(names,cells)=>shown.push([names,[...cells]]),developers:(bots,names)=>shown.push(['by',bots,names])};
    return {asked,shown,answers,list:new FlagList('list','sheet',show,async()=>true,{fetcher,decode:async()=>[512,24,'pixels']})};
}
const text=JSON.stringify({countries:{LT:['One']}}),minutes=60000;

test('the list is fetched every three minutes, and only while names are seen',async()=>{
    const {asked,shown,list}=served({list:{text}});
    await list.poll(0,false);
    assert.deepEqual(asked,[]);
    await list.poll(1000,true);
    assert.deepEqual(shown,[['sheet',512,24,'pixels'],[['One'],[place('LT')]]]);
    await list.poll(2*minutes,true);
    assert.deepEqual(asked,['list','sheet']);
    await list.poll(4*minutes,true);
    assert.deepEqual(asked,['list','sheet','list'],'the picture comes once');
});

test('an empty list fetches no picture',async()=>{
    const {asked,list}=served({list:{text:'{"countries":{}}'}});
    await list.poll(0,true);
    assert.deepEqual(asked,['list']);
});

test('a server without a list is asked once',async()=>{
    const {asked,shown,list}=served({list:{status:404}});
    for (let at=0;at<10;at++) await list.poll(at*4*minutes,true);
    assert.deepEqual([asked,shown],[['list'],[]]);
});

test('a list that is gone takes its flags away',async()=>{
    const {answers,asked,shown,list}=served({list:{text}});
    await list.poll(0,true);
    answers.list={status:404};
    await list.poll(4*minutes,true);
    assert.deepEqual(shown.at(-1),[[],[]]);
    await list.poll(8*minutes,true);
    assert.deepEqual(asked,['list','sheet','list']);
});

test('developers are shown without a flag or its picture, and go with the last bot',async()=>{
    const by=developers=>({text:JSON.stringify({countries:{},developers})});
    const {answers,asked,shown:all,list}=served({list:by({KKK:['MotherGoose']})});
    const shown=()=>all.filter(([what])=>what==='by');
    await list.poll(0,true);
    assert.deepEqual([asked,shown()],[['list'],[['by',['MotherGoose'],['KKK']]]]);
    answers.list=by({});
    await list.poll(4*minutes,true);
    await list.poll(8*minutes,true);
    assert.deepEqual(shown().slice(1),[['by',[],[]]],'told once');
    answers.list=by({KKK:['MotherGoose']});
    await list.poll(12*minutes,true);
    answers.list={status:404};
    await list.poll(16*minutes,true);
    assert.deepEqual(shown().slice(2),[['by',['MotherGoose'],['KKK']],['by',[],[]]]);
    answers.list={text:JSON.stringify({countries:{LT:['One']},developers:{KKK:['One']}})};
    list.due=0;
    answers.sheet={status:503};
    await list.poll(20*minutes,true);
    assert.deepEqual(shown().at(-1),['by',['One'],['KKK']],'a picture that fails does not hold them back');
});

test('reading stops once a list is too long',async()=>{
    const {answers,shown,list}=served({list:{text}});
    await list.poll(0,true);
    const before=shown.length;
    let sent=0,cancelled=false;
    const body=new ReadableStream({pull(stream) {if (++sent>100) stream.close();else stream.enqueue(new Uint8Array(64*1024).fill(32));},cancel() {cancelled=true;}},{highWaterMark:0});
    answers.list={body};
    await list.poll(4*minutes,true);
    assert.deepEqual([sent,cancelled,shown.length],[9,true,before]);
});

test('a letter cut in two on the way is put together',async()=>{
    const bytes=new TextEncoder().encode(JSON.stringify({countries:{LT:['Žirgas']}})),cut=bytes.indexOf(0xc5)+1;
    const body=new ReadableStream({start(stream) {stream.enqueue(bytes.subarray(0,cut));stream.enqueue(bytes.subarray(cut));stream.close();}});
    const {shown,list}=served({list:{body}});
    await list.poll(0,true);
    assert.deepEqual(shown.at(-1),[['Žirgas'],[place('LT')]]);
});

test('a list that fails or makes no sense leaves the last one, and is asked for again',async()=>{
    const {answers,shown,list}=served({list:{text}});
    await list.poll(0,true);
    const before=shown.length;
    let at=0;
    for (const answer of [{status:502},new TypeError('Failed to fetch'),{text:'<html>'}]) {answers.list=answer;await list.poll(at+=4*minutes,true);}
    assert.equal(shown.length,before);
    answers.list={text:'{"countries":{}}'};
    await list.poll(at+=4*minutes,true);
    assert.deepEqual(shown.at(-1),[[],[]]);
});

test('a picture that fails is fetched again with the next list',async()=>{
    const {answers,shown,list}=served({list:{text},sheet:{status:503}});
    await list.poll(0,true);
    assert.deepEqual(shown,[]);
    answers.sheet={};
    await list.poll(4*minutes,true);
    assert.equal(shown.length,2);
});
