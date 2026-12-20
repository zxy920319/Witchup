// Run only in assistant_daily.py's temporary checkout. No real model or service.
import assert from 'node:assert/strict'
import {pool, accepted, acceptedHandoff} from './schedule.ts'
import {conversation} from './analysis.ts'
const id = "11111111-1111-4111-8111-111111111111"
for(const limit of [1,2]){
  const queue=pool(limit)
  let live=0, peak=0, total=0
  for(let n=0;n<4;n+=limit){
    const barrier=Promise.withResolvers()
    for(let i=0;i<limit;i++)assert.equal(queue.poll(async()=>{
      total++
      peak=Math.max(peak,++live)
      await barrier.promise
      live--
    }),true)
    assert.equal(queue.poll(async()=>{total++}),false)
    await Promise.resolve()
    assert.equal(live,limit)
    barrier.resolve()
    await queue.drain()
  }
  assert.equal(peak,limit)
  assert.equal(total,4)
}
assert.throws(()=>pool(3),/invalid_parallelism/)
const row={ticket_id:id,completion_id:id,state:'done'}
const check=(dependencies,ready=true)=>accepted({leaf:true,ready,ticket:{definition:{depends_on_ids:[id]}},dependencies})
assert.equal(check([row])[0].result,id)
assert.throws(()=>check([row],false))
for(const bad of [[],[{ticket_id:id,state:'done'}],[{ticket_id:id,completion_id:id}],
  [{...row,state:'failed'}],[{...row,ticket_id:'other'}]])assert.throws(()=>check(bad))
const sender={session_id:"sender",ticket_id:id,execution_id:id,snapshot_id:id,row_version:7}
const receiver={session_id:id,ticket_id:id,snapshot_id:id,row_version:8,assigned_to_caller:true,state:'todo'}
assert.equal(acceptedHandoff(sender,receiver,id).recipient,id)
assert.throws(()=>acceptedHandoff({...sender,session_id:id},receiver,id))
for(const bad of [{session_id:'other'},{snapshot_id:'changed'},{execution_id:id},
  {assigned_to_caller:false},{row_version:9},{state:'done'}])
  assert.throws(()=>acceptedHandoff(sender,{...receiver,...bad},id))
const now=Math.floor(Date.now()/1000)
const data={source:'Home',project:'project',target:'cpu',captured:now,updated:now,when:now,
  count:5,latest:12,median:14,peak:50}
const answer={decision:'测'.repeat(500),evidence:'测'.repeat(500),limits:'测'.repeat(500),next:'测'.repeat(500)}
let output=answer, calls=0
const ask=conversation('home.cpu','fixture',async()=>({data}),async()=>{
  calls++
  return {choices:[{message:{content:JSON.stringify(output)}}]}
})
await assert.rejects(ask('q'.repeat(601)))
assert.equal(calls,0)
assert.deepEqual((await ask('问'.repeat(600))).answer,answer)
for(const field of Object.keys(answer)){
  output={...answer,[field]:'测'.repeat(501)}
  await assert.rejects(ask('bad'),/format/)
}
assert.equal(calls,5)
console.log("dependencies, pool 1/2/reject 3, recipient and question/answer boundaries passed")
