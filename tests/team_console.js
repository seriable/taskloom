'use strict';
// Exercise the real browser scripts in a DOM without granting storage, HTML
// injection or network access. HTTP/SQL authority is tested separately.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');

class Element {
  constructor() { this.value='';this.hidden=false;this.children=[];this.listeners={};this._text=''; }
  set textContent(value) { this._text=value;this.children=[]; }
  get textContent() { return this._text; }
  set innerHTML(_) { throw Error('HTML injection is forbidden'); }
  appendChild(child) { this.children.push(child); }
  addEventListener(name, handler) { this.listeners[name]=handler; }
  click() { return this.onclick?.(); }
}
async function page(handler) {
  const elements=new Map(),calls=[];
  const $=id=>{if(!elements.has(id))elements.set(id,new Element());return elements.get(id);};
  $('tenant').value='tenant';$('project').value='project';
  const context=vm.createContext({document:{getElementById:$,createElement:()=>new Element()},
    window:{addEventListener(){}}, TextDecoder,TextEncoder,AbortController,setTimeout,clearTimeout,
    fetch:async(path,options={})=>{calls.push({path,options});return handler(path,options,calls.length);}});
  vm.runInContext(fs.readFileSync('src/runtime/app/planning-json.js','utf8'),context);
  vm.runInContext(fs.readFileSync('src/runtime/app/team.js','utf8'),context);
  await new Promise(resolve=>setImmediate(resolve));
  return {$,calls,context};
}
const response=(value,status=200)=>new Response(JSON.stringify(value),{status});

(async()=>{
  let p=await page(path=>path==='/auth/session'?response({},404):response({projects:[{tenant:'a',project:'one',role:'<img src=x>'}]}));
  p.$('token').value='private-token';await p.$('catalog-list').click();
  assert.equal(p.calls.at(-1).path,'/api/projects');
  assert.equal(p.calls.at(-1).options.headers.Authorization,'Bearer private-token');
  assert.equal(p.calls.at(-1).options.credentials,'omit');
  assert.equal(p.calls.at(-1).options.cache,'no-store');
  assert.equal(p.$('catalog-projects').children[0].textContent,'a / one · <img src=x>');

  p=await page(path=>path==='/auth/session'?response({},404):response({projects:[{tenant:'..',project:'hidden',role:'operator'}]}));
  p.$('token').value='private-token';await p.$('catalog-list').click();
  assert.equal(p.$('catalog-projects').children.length,0);
  assert.match(p.$('message').textContent,/无效/);

  p=await page(path=>path==='/auth/session'?response({},404):path==='/api/projects'?
    response({projects:[{tenant:'a',project:'one',role:'reader'}]}):response({user:'alice',semantic_memory_enabled:false}));
  p.$('token').value='private-token';await p.$('catalog-list').click();
  await p.$('catalog-projects').children[0].click();
  assert.equal(p.calls.at(-1).path,'/tenants/a/projects/one/api/identity');
  assert.equal(p.$('catalog-projects').children.length,0);
  await p.$('catalog-list').click();await p.$('catalog-projects').children[0].click();
  assert.equal(p.calls.at(-1).path,'/tenants/a/projects/one/api/identity');
  assert.equal(p.calls.at(-1).options.headers.Authorization,'Bearer private-token');

  let release;
  p=await page(path=>path==='/auth/session'?response({},404):new Promise(resolve=>release=resolve));
  p.$('token').value='old-token';const pending=p.$('catalog-list').click();
  await new Promise(resolve=>setImmediate(resolve));
  p.$('token').value='new-token';p.$('token').listeners.input();
  release(response({projects:[{tenant:'old',project:'private',role:'operator'}]}));await pending;
  assert.equal(p.$('catalog-projects').children.length,0);
  assert.equal(p.$('token').value,'new-token');
  assert.equal(p.$('tenant').value,'');assert.equal(p.$('project').value,'');

  const session='{"authenticated":false,"refresh_required":true,"refresh_enabled":true,"reauthentication_required":false,"csrf":"csrf-value","refresh_generation":9007199254740993}';
  p=await page(path=>path==='/auth/session'?new Response(session):response({refreshed:true}));
  await p.$('connect').click();assert.equal(p.$('sso-refresh').hidden,false);
  await p.$('sso-refresh').click();
  const refresh=p.calls.filter(call=>call.path==='/auth/refresh');
  assert.equal(refresh.length,1);
  assert.equal(refresh[0].options.headers['x-taskloom-refresh-generation'],'9007199254740993');
  assert.equal(refresh[0].options.headers['x-taskloom-csrf'],'csrf-value');
  assert.equal(refresh[0].options.method,'POST');assert.equal(refresh[0].options.body,undefined);
  assert.equal(refresh[0].options.headers.Authorization,undefined);
  assert.equal(p.$('identity').textContent,'');
  await p.$('catalog-list').click();
  assert.equal(p.calls.at(-1).options.credentials,'same-origin');

  p=await page(path=>path==='/auth/session'?new Response(session):response({},409));
  await p.$('sso-refresh').click();
  assert.equal(p.calls.filter(call=>call.path==='/auth/refresh').length,1);
  assert.match(p.$('message').textContent,/不要重复发送/);
  console.log('team console: 6 controls passed');
})().catch(error=>{console.error(error);process.exitCode=1;});
