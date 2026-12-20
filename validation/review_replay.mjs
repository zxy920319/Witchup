// Disposable legacy homes supplied by assistant_daily.py. No external transport.
import assert from 'node:assert/strict'
import {DatabaseSync} from 'node:sqlite'
import {reviewWorker} from './worker.ts'
import {configure} from './providers.ts'
import {home} from './runtime.ts'
import {join} from 'node:path'
import {readFileSync, realpathSync} from 'node:fs'

assert.equal(realpathSync.native(home),realpathSync.native(process.env.USERPROFILE))
const path=join(home,'review-replay.db')
const job={reviewId:'r',version:'v',snapshot:{Ticket:{title:'sample'}}}
const report={issues:[],impact:[],suggestions:[],unverified:[],evidence:['sample']}
let count=0,sends=0
const open=()=>reviewWorker(path,async()=>{ count++;return report })
let worker=open()
for(const bad of [{...job,version:''},{...job,action:'edit'}]){
  await assert.rejects(worker.run({online:()=>true,review:async()=>bad}),/invalid_review/)
}
assert.equal(count,0)
const channel={online:()=>true,review:async(op,body)=>{
  if(op==='take') return sends?{...job,version:'other'}:job
  assert.deepEqual(body,{reviewId:job.reviewId,report})
  return ++sends===1?{}:{ok:true}
}}
await assert.rejects(worker.run(channel),/result_unconfirmed/)
worker.close()
function check(delivered){
  const db=new DatabaseSync(path,{readOnly:true})
  const row=db.prepare('select version,delivered,report from reviews where id=?').get('r')
  assert.equal(row.version,'v')
  assert.equal(row.delivered,delivered)
  assert.equal(row.report===null,Boolean(delivered))
  db.close()
}
check(0)
worker=open()
await worker.reconcile(['r'])
await worker.run(channel)
worker.close()
check(1)
assert.equal(count,1)
assert.equal(sends,2)

// Synthetic secret, injected in-memory provider protection and transport.
const vault=new Map()
function protect(raw,decode=false){
  if(decode) return vault.get(raw)
  const ref='local-reference-'+vault.size
  vault.set(ref,raw)
  return ref
}
const base='http://127.0.0.1:1234/v1'
const input={provider:'openai',base,model:'demo'}
const secret='synthetic-provider-only'
await configure('configure',protect,{...input,secret})
assert.equal(readFileSync(join(home,'providers.json'),'utf8').includes(secret),false)
assert.deepEqual(await configure('settings',protect),{...input,hasKey:true})
let expected='Bearer '+secret
globalThis.fetch=async (url,options)=>{
  assert.equal(options.headers.Authorization,expected)
  assert.equal(options.redirect,'error')
  return Response.json({data:[{id:'demo'}]})
}
await configure('models',protect,input)
expected=undefined
await configure('models',protect,{...input,base:'http://127.0.0.1:8080/v1'})
await configure('configure',protect,{...input,clear:true})
assert.deepEqual(await configure('settings',protect),{...input,hasKey:false})
await configure('models',protect,input)
console.log(process.env.FIXTURE_VARIANT,'no ACK retained, restart 1 inference/2 sends, synthetic provider reference scoped and cleared')
