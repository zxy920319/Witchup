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
import {ticketOnly} from './providers.ts'
import {validReport} from './local.ts'
const ticket={Ticket:{Title:"Export preview",internal:"private",Definition:{
  Description:"预览导出",Scope:["local"],out_of_scope:["remote"],
  Acceptance:[{ID:"AC1",Text:"导出应该很快",Required:true,secret:"private"}]}}}
const payload=ticketOnly(ticket)
assert.deepEqual(JSON.parse(payload),{title:"Export preview",description:"预览导出",scope:["local"],
  outOfScope:["remote"],acceptance:[{id:"AC1",text:"导出应该很快",required:true}]})
assert.throws(()=>ticketOnly({...ticket,Specs:[]}))
ticket.Ticket.Title+="a".repeat(24000-Buffer.byteLength(payload))
assert.equal(Buffer.byteLength(ticketOnly(ticket)),24000)
ticket.Ticket.Title+="a"
assert.throws(()=>ticketOnly(ticket),/snapshot_size/)
const valid={issues:[],impact:[],suggestions:[],unverified:[],evidence:["导出应该很快"]}
assert.ok(validReport(valid))
for(const key of Object.keys(valid)){
  const copy={...valid}
  delete copy[key]
  assert.equal(validReport(copy),false)
  for(const value of [42,{},[42],[" "],["a".repeat(1501)],Array(21).fill("Export")]){
    assert.equal(validReport({...valid,[key]:value}),false)
  }
}
assert.equal(validReport({...valid,evidence:[]}),false)
assert.equal(validReport({...valid,extra:[]}),false)
console.log("review scope 24000/24001 and five-field validation passed")

import {requestFor} from './observe.ts'
const configured = {observerDevice:id}
for (const action of ["vault.project","home.sensor","home.device"]) {
  const valid = "a".repeat(64)
  assert.deepEqual(requestFor(action, configured, valid), {action, device:id, target:valid})
  for (const bad of ["","a".repeat(63),"a".repeat(65),"G".repeat(64),123,false,{path:"x"}])
    assert.throws(()=>requestFor(action, configured, bad))
}
assert.throws(()=>requestFor("shell", configured, "a".repeat(64)))
console.log(process.env.FIXTURE_VARIANT, "3 valid targets, 21 invalid targets, 1 unknown action")

import {Ledger as ReplayLedger} from './ledger.ts'
{
  const path = "fixture-ledger.db"
  const first = new ReplayLedger(path), second = new ReplayLedger(path)
  const key = "02".repeat(16)
  const input = ["C:/fixture","chat","proposal"]
  let launches = 0
  function start() {
    launches++
    assert.equal(second.launch(key,...input,start).phase, "unknown")
    return {operationId:"fixture",session:"fixture",runtime:"fixture"}
  }
  const receipt = first.launch(key,...input,start)
  assert.deepEqual(second.launch(key,...input,start),receipt)
  first.close()
  second.close()
  const reopened = new ReplayLedger(path)
  assert.deepEqual(reopened.launch(key,...input,start),receipt)
  for(const changed of [["C:/fixture","terminal","proposal"],["C:/fixture","chat","different"],["C:/other","chat","proposal"]])
    assert.throws(()=>reopened.launch(key,...changed,start), /request_conflict/)
  assert.equal(launches,1)
  reopened.close()
  console.log(process.env.FIXTURE_VARIANT, "two connections and reopen, one launch, 3 conflicts")
}
