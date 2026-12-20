// Run from the driver's disposable legacy checkout only. No observation or network.
import assert from 'node:assert/strict'
import { conversation } from './analysis.ts'
import { readdirSync } from 'node:fs'

const before = readdirSync('.')
const now = Math.floor(Date.now()/1000)
const initial = {source:'Home', project:'project', target:'cpu', repository:'a',
  captured:now, updated:now, when:now, peak:50, median:14, latest:12, count:5, extra:'excluded-marker'}
let current = initial
let expected = []
let calls = 0
const answer = {decision:'review', evidence:'12', limits:'unknown', next:'check'}
function create() {
  return conversation('home.cpu', 'fixture', async () => ({data:current}), async (_, body) => {
    calls++
    const messages = body.messages
    assert.equal(JSON.parse(messages[1].content).latest,12)
    assert(!JSON.stringify(messages).includes('excluded-marker'))
    assert.deepEqual(messages.slice(2,-1).map(m => m.content), expected)
    return {choices:[{message:{content:JSON.stringify(answer)}}]}
  })
}
const ask = create()
for (let i=0; i<5; i++) {
  await ask('q'+i)
  expected.push('q'+i, JSON.stringify(answer))
  expected = expected.slice(-6)
  current = {...initial,latest:15}
}
for (const key of ['project','target','repository','source']) {
  current = {...initial,[key]:'other'}
  await assert.rejects(ask('discard'))
}
assert.equal(calls,5)
current = initial
expected = []
await create()('fresh')
assert.equal(calls,6)
assert.deepEqual(readdirSync('.'),before)
console.log('PASS legacy explanation',process.env.FIXTURE_VARIANT,
  'history=0/2/4/6/6 changed=denied fresh=0')
for (const [action, fields, missing] of [
  ['vault.summary', {files:4, bytes:20, tools:{}}, {files:0}],
  ['vault.project', {conflicts:1, staged:2, ahead:1, behind:0, committed:now}, {ahead:null, behind:null}],
  ['home.cpu', {}, {count:2}],
  ['home.sensor', {unit:'°C', metric:'温度', minimum:10}, {count:0}],
  ['home.device', {readings:[{metric:'温度', sample:{...initial, unit:'°C'}}]}, {readings:[]}],
]) {
  const data = {...initial,source:action.startsWith('home.')?'Home':'Vault',...fields}
  let row = data, sent = 0
  const start = () => conversation(action, 'fixture', async () => ({data:row}), async (_, body) => {
    sent++
    assert(!JSON.stringify(body.messages).includes('excluded-marker'))
    return {choices:[{message:{content:JSON.stringify(answer)}}]}
  })
  const check = start()
  await check('current')
  row = {...data,target:'other'}
  await assert.rejects(check('changed'),/denied/)
  row = {...data,captured:now-601}
  await assert.rejects(start()('expired'),/expired/)
  assert.equal(sent,1)
  row = {...data,...missing}
  if (action.startsWith('vault.')) {
    const reply = await start()('sparse')
    if(action==='vault.project') assert.match(reply.answer.decision,/未知/)
    assert.equal(sent,2)
  } else {
    if(action==='home.device') assert.match((await start()('empty')).answer.decision,/没有足够/)
    else await assert.rejects(start()('empty'),/stale/)
    assert.equal(sent,1)
  }
  console.log('PASS legacy evidence', action, 'stale changed sparse', sent)
}
assert.deepEqual(readdirSync('.'),before)
