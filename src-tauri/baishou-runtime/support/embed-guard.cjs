'use strict'
// Guard the fixed server's handler before it sees request bytes.
const http = require('node:http')
const { Readable } = require('node:stream')
const { timingSafeEqual } = require('node:crypto')
const [script, requestedPort] = process.argv.slice(2)
const token = process.env.HINO_EMBED_TOKEN
const modelDirectory = process.env.HINO_RERANK_MODEL_DIR
if (!script || !token || !/^\d+$/.test(requestedPort)) throw Error('embedding guard configuration missing')
delete process.env.HINO_EMBED_TOKEN
delete process.env.HINO_RERANK_MODEL_DIR
let createReranker
try {
  if (modelDirectory) createReranker = require('./rerank.cjs')
} catch { /* The host will detect optional rerank unavailability in warmup. */ }
let reranker
const createServer = http.createServer
let installed = false
http.createServer = function (handler) {
  if (installed) return createServer.apply(this, arguments)
  installed = true
  let active = 0
  let ranking = false
  const server = createServer.call(this, { connectionsCheckingInterval: 1000 }, (req, res) => {
    const deny = code => {
      if (!res.destroyed) res.writeHead(code, {'connection':'close'})
      res.end()
      req.resume()
    }
    const supplied = Buffer.from(req.headers.authorization || '')
    const expected = Buffer.from(`Bearer ${token}`)
    if (supplied.length !== expected.length || !timingSafeEqual(supplied, expected)) return deny(401)
    let pathname
    try { pathname = new URL(req.url || '/', 'http://localhost').pathname } catch { return deny(400) }
    const embedding = req.method === 'POST' && pathname === '/v1/embeddings'
    const reranking = req.method === 'POST' && pathname === '/v1/rerank'
    if (reranking && !createReranker) return deny(404)
    if ((embedding && active >= 2) || (reranking && ranking)) return deny(429)
    let dispatched = false
    if (embedding || reranking) {
      if (reranking) ranking = true
      else active++
      let held = true
      const release = () => {
        if (held) {
          held = false
          if (reranking) ranking = false
          else active--
        }
      }
      res.once('close', () => { if (!dispatched) release() })
      // The fixed server keeps running inference after clients disconnect.
      // Once dispatched, count it until the handler attempts a response.
      const end = res.end
      res.end = function (...args) {
        try { return end.apply(this, args) }
        finally { release() }
      }
    }
    const chunks = []
    let bytes = 0, rejected = false
    req.on('data', chunk => {
      bytes += chunk.length
      if (bytes > 256 * 1024) { if (!rejected) { rejected = true; deny(413) } }
      else chunks.push(chunk)
    })
    req.on('end', () => {
      if (rejected) return
      const body = Buffer.concat(chunks)
      if (reranking) {
        let request
        try { request = JSON.parse(body) } catch { return deny(400) }
        const { query, documents } = request || {}
        const valid = text => typeof text === 'string' && text.trim() && [...text].length <= 480
        if (!valid(query) || !Array.isArray(documents) || !documents.length || documents.length > 8
            || !documents.every(valid)) return deny(400)
        const warming = !reranker
        try { reranker ??= createReranker(script, modelDirectory) } catch { return deny(503) }
        if (warming) res.once('close', () => {
          if (!res.writableEnded) {
            reranker.stop()
            createReranker = null
          }
        })
        dispatched = true
        reranker.score(query, documents).then(scores => {
          if (res.destroyed) return res.end()
          res.writeHead(200, { 'content-type': 'application/json' })
          res.end(JSON.stringify({ scores }))
        }, () => deny(503))
        return
      }
      if (embedding) {
        try {
          const input = JSON.parse(body).input
          if (!(typeof input === 'string' || (Array.isArray(input) && input.length > 0 && input.length <= 16 && input.every(x => typeof x === 'string')))) return deny(400)
        } catch { return deny(400) }
      }
      const replay = Readable.from([body])
      replay.method = req.method
      replay.url = req.url
      replay.headers = req.headers
      dispatched = true
      handler(replay, res)
    })
  })
  server.headersTimeout = 10000
  server.requestTimeout = 30000
  server.keepAliveTimeout = 5000
  return server
}
process.argv = [process.argv[0], script, requestedPort]
require(script)
