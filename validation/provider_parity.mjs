// Temporary home provided by assistant_daily.py. No host model or secret access.
import assert from 'node:assert/strict'
import {configure} from './providers.ts'
import {home} from './runtime.ts'
import {realpathSync} from 'node:fs'

assert.equal(realpathSync.native(home),realpathSync.native(process.env.USERPROFILE))
const protect=()=>{throw Error('unexpected key access')}
let requests=0
for(const provider of ['ollama','openai']){
  const ollama=provider==='ollama'
  const base=ollama?'http://127.0.0.1:11434':'http://127.0.0.1:1234/v1'
  const input={provider,base,model:'demo'}
  await configure('configure',protect,input)
  const settings=await configure('settings',protect)
  assert.equal(settings.base,base)
  assert.equal(settings.model,'demo')
  assert.equal(settings.hasKey,false)
  await assert.rejects(configure('configure',protect,{...input,base:'http://example.invalid'}))
  assert.deepEqual(await configure('settings',protect),settings)
  for(const mode of ['empty','valid','offline','401','removed','retry']){
    globalThis.fetch=async (url,options)=>{
      requests++
      assert.equal(url,base+(ollama?'/api/tags':'/models'))
      assert.equal(options.redirect,'error')
      assert.equal(options.method,'GET')
      assert.equal(options.headers.Authorization,undefined)
      assert.equal(options.body,undefined)
      if(mode==='offline')throw Error('offline')
      if(mode==='401')return new Response('',{status:401})
      const names=mode==='empty'?[]:mode==='removed'?['other']:['demo']
      return Response.json(ollama?{models:names.map(name=>({name,digest:'abc'}))}:{data:names.map(id=>({id,created:42}))})
    }
    const result=configure('models',protect,input)
    if(mode==='offline'||mode==='401') await assert.rejects(result,mode==='401'?/401/:/offline/)
    else assert.deepEqual((await result).models,mode==='empty'?[]:mode==='removed'?['other']:['demo'])
  }
}
assert.equal(requests,12)
console.log(process.env.FIXTURE_VARIANT,'provider 2 protocols x 6 discovery cases, invalid endpoints retain settings')
