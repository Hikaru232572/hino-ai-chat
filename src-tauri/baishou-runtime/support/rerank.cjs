'use strict'

const path = require('node:path')
const { createRequire } = require('node:module')
const { isMainThread, Worker, parentPort, workerData } = require('node:worker_threads')

function createReranker(embedScript, modelDirectory) {
  const worker = new Worker(__filename, { workerData: { embedScript, modelDirectory } })
  let pending
  let unavailable = false
  const fail = () => {
    unavailable = true
    pending?.reject(Error('local reranker unavailable'))
    pending = null
  }
  worker.on('error', fail)
  worker.on('exit', fail)
  worker.on('message', ({ scores }) => {
    if (!pending) return
    const { resolve, reject } = pending
    pending = null
    if (scores) resolve(scores)
    else reject(Error('local reranker inference failed'))
  })
  worker.unref()
  return {
    score(query, documents) {
      return new Promise((resolve, reject) => {
        if (unavailable || pending) return reject(Error('local reranker unavailable'))
        pending = { resolve, reject }
        try { worker.postMessage({ query, documents }) } catch { fail() }
      })
    },
    stop() {
      fail()
      void worker.terminate().catch(() => {})
    },
  }
}

function runModel(embedScript, modelDirectory) {
  const requireRuntime = createRequire(path.resolve(embedScript))
  const directory = path.resolve(modelDirectory).replaceAll('\\', '/')
  let ready

  return async function score(query, documents) {
    // A failed optional local load stays failed for this process. The host
    // detects this during warmup and leaves its existing recall mode enabled.
    ready ??= (async () => {
      const { AutoTokenizer, AutoModelForSequenceClassification } = requireRuntime('@huggingface/transformers')
      const local = { local_files_only: true }
      const tokenizer = await AutoTokenizer.from_pretrained(directory, local)
      const model = await AutoModelForSequenceClassification.from_pretrained(directory, { ...local, dtype: 'q8' })
      return { tokenizer, model }
    })()
    const { tokenizer, model } = await ready
    const inputs = tokenizer(documents.map(() => query), {
      text_pair: documents, padding: true, truncation: true, max_length: 256,
    })
    const { logits } = await model(inputs)
    const scores = Array.from(logits.data)
    if (scores.length !== documents.length || !scores.every(Number.isFinite)) {
      throw Error('unexpected local reranker output')
    }
    return scores
  }
}

if (isMainThread) {
  module.exports = createReranker
} else {
  const score = runModel(workerData.embedScript, workerData.modelDirectory)
  parentPort.on('message', async ({ query, documents }) => {
    try { parentPort.postMessage({ scores: await score(query, documents) }) }
    catch { parentPort.postMessage({ scores: null }) }
  })
}
