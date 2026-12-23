import test from 'node:test';
import assert from 'node:assert/strict';
import {existsSync,readFileSync} from 'node:fs';

const script=readFileSync(new URL('../scripts/web_dist.py',import.meta.url),'utf8');
const files=[...script.match(/^FILES = \[([^\]]*)\]/m)[1].matchAll(/"([^"]+)"/g)].map(([,name])=>name);

test('the released folder holds every module that its files import',()=>{
    // Written by the script and by the engine's build.
    const made=new Set(['config.mjs','pkg/killer_web.js']);
    let imports=0;
    for (const name of files) {
        assert.ok(existsSync(new URL(name,import.meta.url)),name);
        if (!/\.m?js$/.test(name)) continue;
        const source=readFileSync(new URL(name,import.meta.url),'utf8');
        for (const [,path] of source.matchAll(/^\s*(?:import|export)\b[^'"`;]*['"]\.\/([^'"?]+)[^'"]*['"]/gm)) {
            imports++;
            assert.ok(files.includes(path) || made.has(path),`${name} imports ${path}`);
        }
    }
    assert.ok(imports>10);
});
