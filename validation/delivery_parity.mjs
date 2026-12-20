// Run only with assistant_daily.py's disposable checkout and stub transports.
import assert from "node:assert/strict"
const input = {
  testResult:"passed", project:"p", device:"d", ticket:"t", execution:"e", snapshot:"s",
  target:"main",branch:"codex/feature",repo:"repo",remote:"https://github.com/example/sample.git",
  head:"1".repeat(40),pr:1,request:"r",validation:"tests",evidence:{A:"test"}
}
const context = {
  ticket_id:"t", execution_id:"e", snapshot_id:"s", device_id:"d", assigned_to_caller:true,
  state:"in_progress", context:{ticket:{type:"general",project_id:"p",completion_gate:"work_completed",
    definition:{acceptance:[{id:"A"}]}}, ready:true,leaf:true,
    repository:{canonical_url:input.remote,integration_branch:"main"}}
}
const pr = {state:"MERGED",baseRefName:"main",headRefOid:input.head,headRefName:input.branch,
  mergeCommit:{oid:"2".repeat(40)},statusCheckRollup:[],url:"https://github.com/example/sample/pull/1"}
let mode, attempts, reads
globalThis.fixture = {
  git(repo,op,...args) {
    assert.equal(repo,"repo")
    if(op==="remote") return input.remote
    if(op==="rev-parse") return input.head
    if(op==="branch") return input.branch
    if(op==="status" || op==="check-ref-format" || op==="fetch") return ""
    assert.equal(op,"merge-base")
    if(mode==="diverged" && args.at(-1)==="FETCH_HEAD") throw Error("not_in_target")
    return ""
  },
  execFileSync(bin,args) {
    assert.equal(bin,"gh.exe")
    assert.equal(args[1],"view")
    return JSON.stringify(pr)
  },
  async witch(_,op) {
    if(op==="complete") {
      attempts++
      throw Error("lost_response")
    }
    assert.equal(op,"context")
    reads++
    if(reads===1 || mode!=="confirmed") return context
    return {...context,state:"done"}
  }
}
const {gate,deliver} = await import("./delivery_fixture.ts")
for (const patch of [{testResult:"failed"},{testResult:"unknown"},{evidence:{}}])
  assert.throws(()=>gate({...input,...patch},context,pr),/missing_evidence/)
for (const patch of [{state:"OPEN"},{isCrossRepository:true},{headRefOid:"3".repeat(40)},
  {baseRefName:"other"},{statusCheckRollup:[{conclusion:"FAILURE"}]}])
  assert.throws(()=>gate(input,context,{...pr,...patch}),/unverified_pr/)
for (mode of ["diverged","unconfirmed","confirmed"]) {
  attempts=reads=0
  if(mode==="confirmed") assert.equal((await deliver(input)).state,"done")
  else await assert.rejects(deliver(input),mode==="diverged"?/not_in_target/:/completion_unconfirmed/)
  assert.equal(attempts,mode==="diverged"?0:1)
  assert.equal(reads,attempts+1)
}
console.log(process.env.FIXTURE_VARIANT,"delivery refusals 8, missing ancestry, lost reply, confirmed readback")
