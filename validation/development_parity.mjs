// Run from the temporary copy only. No external Git protocol allowed.
import assert from 'node:assert/strict'
import {mkdirSync,readFileSync,writeFileSync,realpathSync} from 'node:fs'
import {join} from 'node:path'
import {randomUUID} from 'node:crypto'
import {plan,createTree,verifyTree,git,edit,digest} from './development_fixture.ts'

Object.assign(process.env,{
  GIT_ALLOW_PROTOCOL:'file',GIT_CONFIG_NOSYSTEM:'1',GIT_CONFIG_GLOBAL:'NUL',
  GIT_AUTHOR_NAME:'fixture',GIT_COMMITTER_NAME:'fixture',
  GIT_AUTHOR_EMAIL:'test@example.invalid',GIT_COMMITTER_EMAIL:'test@example.invalid'
})
const repo=join(realpathSync.native(process.cwd()),'repo')
const relative='desktop/core/src/store.rs'
const original='if filter.len() > 512 {\n        return Err("filter too long".into());'
const replacement="if filter.len() > 512 || filter.contains('\\0') {\n        return Err(\"invalid filter\".into());"
mkdirSync(join(repo,'desktop/core/src'),{recursive:true})
writeFileSync(join(repo,relative),original)
git(repo,'init','-b','main')
git(repo,'config','core.autocrlf','false')
git(repo,'add',relative)
git(repo,'commit','-m','fixture')
const job={
  project:randomUUID(),ticket:randomUUID(),execution:randomUUID(),snapshot:randomUUID(),
  device:randomUUID(),request:randomUUID(),repo,target:'main',base:git(repo,'rev-parse','HEAD'),
  remote:'https://github.com/zxy920319/WuMode-Deck.git',branch:'codex/assistant-056-codex-turn',
  prompt:'validate filter',expires:Date.now()+60000
}
git(repo,'remote','add','origin',job.remote)
git(repo,'update-ref','refs/remotes/origin/main',job.base)
assert.throws(()=>plan({...job,remote:'https://github.com/fixture/other.git'}),/wrong_base/)
assert.throws(()=>plan({...job,base:'0'.repeat(40)}),/wrong_base/)
const tree=createTree(job)
assert.equal(tree.branch,job.branch)
const mount=process.env.FIXTURE_VARIANT==='public'
  ? join(process.env.USERPROFILE,'.witchup-assistant') : realpathSync.native(process.cwd())
assert.equal(tree.directory,join(mount,'worktrees','wa-'+job.request,'repo'))
assert.throws(()=>createTree(job),/workspace_held/)
git(tree.directory,'commit','--allow-empty','-m','drift')
assert.throws(()=>verifyTree(job),/invalid_tree/)
git(repo,'update-ref','refs/heads/'+job.branch,job.base)
verifyTree(job)
const file=join(tree.directory,relative)
const change=live=>edit(tree.directory,relative,digest(original),replacement,job.expires,live)
assert.throws(()=>change(()=>false),/inactive/)
assert.equal(readFileSync(file,'utf8'),original)
writeFileSync(file,'other')
assert.throws(()=>change(()=>true),/changed/)
assert.equal(readFileSync(file,'utf8'),'other')
writeFileSync(file,original)
assert.equal(change(()=>true).after,digest(replacement))
assert.equal(readFileSync(file,'utf8'),replacement)
assert.throws(()=>change(()=>true),/changed/)
assert.equal(readFileSync(join(repo,relative),'utf8'),original)
assert.equal(git(repo,'rev-parse','HEAD'),job.base)
assert.equal(git(repo,'status','--porcelain'),'')
console.log('worktree drift, stop, preimage, apply, replay and source OK',process.env.FIXTURE_VARIANT)
