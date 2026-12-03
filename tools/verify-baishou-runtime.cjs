const { spawn } = require('node:child_process')
const http = require('node:http')
const net = require('node:net')
const assert = require('node:assert/strict')
const path = require('node:path')
const fs = require('node:fs')
const os = require('node:os')

async function main() {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'hino-embed-test-'))
  const fixture = path.join(tmp, 'server.cjs')
  fs.writeFileSync(fixture, `const http=require('http');let held=[];const s=http.createServer((q,r)=>{q.resume();q.on('end',()=>{if(q.url==='/count')return r.end(String(held.length));if(q.url==='/release'){for(const x of held)x.end('ok');held=[];return r.end('released')}if(q.url.startsWith('/v1/embeddings'))return held.push(r);r.end('ok')})});s.listen(Number(process.argv[2]),'127.0.0.1',()=>console.log('[embed-server] listening on http://127.0.0.1:'+process.argv[2]+' (model=test)'))`)
  const port = await new Promise((resolve, reject) => { const s=net.createServer(); s.on('error',reject); s.listen(0,'127.0.0.1',()=>{const p=s.address().port;s.close(()=>resolve(p))}) })
  const child = spawn(process.execPath, [path.resolve('src-tauri/baishou-runtime/support/embed-guard.cjs'), fixture, String(port)], { env: {...process.env, HINO_EMBED_TOKEN:'test-secret'}, stdio:['pipe','pipe','inherit'] })
  const request = (method, url, token, body, signal) => new Promise((resolve,reject)=>{const q=http.request({host:'127.0.0.1',port,path:url,method,signal,headers:token?{authorization:`Bearer ${token}`}:{ }}, r=>{let body='';r.on('data',b=>body+=b);r.on('end',()=>resolve({status:r.statusCode,body}))});q.setTimeout(3000,()=>q.destroy(Error('request timeout')));q.on('error',reject);q.end(body)})
  try {
    await new Promise((resolve,reject)=>{child.stdout.on('data',b=>{if(b.toString().includes(`127.0.0.1:${port} `))resolve()});child.on('exit',c=>reject(Error(`guard exited ${c}`)));setTimeout(()=>reject(Error('ready timeout')),5000).unref()})
    assert.equal((await request('GET','/health',null)).status,401)
    assert.equal((await request('GET','/health','wrong')).status,401)
    assert.equal((await request('GET','/health','test-secret')).status,200)
    for (const url of ['/v1/embeddings','/v1/embeddings?alias=1']) assert.equal((await request('POST',url,'test-secret',JSON.stringify({input:Array(17).fill('x')}))).status,400)
    assert.equal((await request('POST','/v1/embeddings','test-secret',JSON.stringify({input:'x'.repeat(262145)}))).status,413)
    const body=JSON.stringify({input:'x'})
    const disconnected = new AbortController()
    const one=assert.rejects(request('POST','/v1/embeddings','test-secret',body,disconnected.signal), {code:'ABORT_ERR'})
    const two=request('POST','/v1/embeddings','test-secret',body)
    for (let i=0;;i++) {const result=await request('GET','/count','test-secret');if(result.body==='2')break;if(i===100)throw Error('two requests never reached the handler')}
    assert.equal((await request('POST','/v1/embeddings','test-secret',body)).status,429)
    disconnected.abort()
    await one
    await new Promise(resolve=>setTimeout(resolve, 50))
    assert.equal((await request('POST','/v1/embeddings','test-secret',body)).status,429)
    await request('GET','/release','test-secret')
    assert.equal((await two).status,200)
    console.log('guard authentication, size, batch, and concurrency checks passed')
  } finally { child.kill(); fs.rmSync(tmp,{recursive:true,force:true}) }
}
main().catch(e=>{console.error(e);process.exitCode=1})
