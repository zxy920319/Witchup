// Synthetic Assistant identity. No connection to an installed profile or service.
import assert from 'node:assert/strict'
import {join} from 'node:path'
import {existsSync,realpathSync} from 'node:fs'
import {home} from './runtime.ts'
import {pair,connect,disconnect} from './connect_fixture.ts'
assert.equal(realpathSync.native(home),realpathSync.native(process.env.USERPROFILE))
assert.equal(existsSync(join(home,'assistant.dpapi')),false)
const origin='https://example.invalid'
const project='11111111-1111-4111-8111-111111111111'
const first=pair(origin,project)
assert.equal(Object.hasOwn(first,'token'),false)
const second=pair(origin,project)
assert.equal(first.deviceId===second.deviceId && first.fingerprint===second.fingerprint,true)
assert.throws(()=>pair('https://other.invalid',project),/different_binding/)
const calls=[]
let revoked=false
globalThis.fetch=async (url,options)=>{
  if(!url.startsWith(origin+'/assistant/v1/')) throw Error('unexpected service')
  const op=url.split('/').pop()
  calls.push(op)
  if(revoked)return new Response(null,{status:403})
  if(op==='reconcile')return Response.json({generation:3,pending:[]})
  if(op==='register'){
    assert.equal(JSON.parse(options.body).deviceId,first.deviceId)
    assert.equal(disconnect().state,'stopping')
    return Response.json({generation:4,leaseId:'fixture',ttlSeconds:30})
  }
  if(op==='unregister')return new Response(null,{status:204})
  throw Error('unexpected request')
}
assert.equal((await connect()).state,'stopped')
assert.deepEqual(calls,['reconcile','register','unregister'])
revoked=true
assert.equal((await connect()).state,'denied')
assert.deepEqual(calls,['reconcile','register','unregister','reconcile'])
console.log(process.env.FIXTURE_VARIANT,'temporary DPAPI reuse, mismatch refused, stop unregisters, revoked reconnect denied')
