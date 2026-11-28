
from pathlib import Path
from collections import Counter, defaultdict
from contextlib import contextmanager
import argparse, gc, importlib.metadata, json, math, os, re, socket, statistics, subprocess
import sys, threading, time, urllib.request

ROOT = Path(__file__).resolve().parent
sys.path.insert(0, str(ROOT / "runtime"))
os.environ["OPENBLAS_NUM_THREADS"] = "1"
os.environ["OMP_NUM_THREADS"] = "4"
import numpy as np
import psutil

def rows(file):
    with (ROOT / file).open(encoding="utf-8") as stream:
        return [json.loads(line) for line in stream]

def percent(values, q):
    values = sorted(values)
    return values[math.ceil(q * len(values)) - 1]

def to_unit(vectors):
    values = np.asarray(vectors, dtype=np.float32)
    norm = np.linalg.norm(values, axis=1, keepdims=True)
    if not np.isfinite(values).all() or (norm == 0).any():
        raise ValueError("Nonfinite or zero embedding")
    return values / norm

def score(similarities, corpus, queries):
    gold_indices = {entry["id"]: index for index, entry in enumerate(corpus)}
    ranks = []
    for row, q in zip(similarities, queries, strict=True):
        order = np.argsort(-row, kind="stable")
        index = gold_indices[q["gold"]]
        rank = int(np.where(order == index)[0][0]) + 1
        if float(row[index]) <= 0 and np.all(row <= 0):
            rank = len(corpus) + 1
        ranks.append({"id": q["id"], "slice": q["slice"], "rank": rank})
    by_slice = defaultdict(list)
    for item in ranks:
        by_slice[item["slice"]].append(item["rank"])
        by_slice["all"].append(item["rank"])
    return {name: {"n": len(rs), "hit1": sum(r == 1 for r in rs), "hit5": sum(r <= 5 for r in rs),
                   "hit10": sum(r <= 10 for r in rs), "mrr10": statistics.mean(1/r if r <= 10 else 0 for r in rs)}
            for name, rs in by_slice.items()}, ranks

def tokenize(text):
    tokens = []
    for span in re.findall(r"[\u3400-\u9fff]+|[a-z0-9]+", text.lower()):
        if re.match(r"[a-z0-9]", span) or len(span) == 1:
            tokens.append(span)
        else:
            tokens.extend(span[i:i+2] for i in range(len(span)-1))
    return tokens

def lexical(corpus, queries):
    docs = [Counter(tokenize(entry["text"])) for entry in corpus]
    df = Counter(term for doc in docs for term in doc)
    n = len(docs)
    lengths = [sum(doc.values()) for doc in docs]
    mean_len = statistics.mean(lengths)
    all_scores = []
    for q in queries:
        terms = set(tokenize(q["query"]))
        all_scores.append([sum(math.log(1 + (n - df[t] + .5)/(df[t] + .5)) * d[t] * 2.2 /
                               (d[t] + 1.2 * (.25 + .75*length/mean_len))
                               for t in terms if d[t]) for d,length in zip(docs,lengths)])
    return score(np.array(all_scores), corpus, queries)

class OnnxModel:
    def __init__(self, model, threads):
        import onnxruntime as ort
        from tokenizers import Tokenizer
        root = ROOT / "models" / ("e5" if model == "e5int8" else model)
        config = ort.SessionOptions()
        config.intra_op_num_threads = threads
        config.inter_op_num_threads = 1
        path = root / ("model-int8.onnx" if model == "e5int8" else "model.onnx")
        self.session = ort.InferenceSession(str(path), config, providers=["CPUExecutionProvider"])
        self.tokenizer = Tokenizer.from_file(str(root / "tokenizer.json"))
        self.tokenizer.enable_truncation(max_length=512)
        self.tokenizer.enable_padding()
        self.e5 = model.startswith("e5")
        self.inputs = {c.name: c.type for c in self.session.get_inputs()}
        self.outputs = [item.name for item in self.session.get_outputs()]
        self.output = next((name for name in ("dense_vecs","sentence_embedding","last_hidden_state")
                            if name in self.outputs), self.outputs[0])

    def embed(self, texts, query):
        if self.e5:
            texts = [("query: " if query else "passage: ") + t for t in texts]
        batch = self.tokenizer.encode_batch(texts)
        values = {"input_ids": [t.ids for t in batch], "attention_mask": [t.attention_mask for t in batch],
                  "token_type_ids": [t.type_ids for t in batch]}
        inputs = {name: np.array(values[name], dtype=np.int32 if "(int32)" in typ else np.int64)
                  for name, typ in self.inputs.items()}
        vectors = self.session.run([self.output], inputs)[0]
        if vectors.ndim == 3:
            if self.e5:
                mask = np.array(values["attention_mask"], dtype=np.float32)[...,None]
                vectors = (vectors * mask).sum(axis=1) / mask.sum(axis=1)
            else:
                vectors = vectors[:,0,:]
        return to_unit(vectors)

    def close(self):
        pass

class Qwen:
    def __init__(self, model, threads):
        binary = next((ROOT/"models/llama/bin").rglob("llama-server.exe"))
        weights = next((ROOT/"models"/model).glob("*.gguf"))
        with socket.socket() as listener:
            listener.bind(("127.0.0.1",0))
            port = listener.getsockname()[1]
        self.base = f"http://127.0.0.1:{port}"
        self.http = urllib.request.build_opener(urllib.request.ProxyHandler({}))
        self.log = (ROOT/"results"/f"{model}-server.log").open("w", encoding="utf-8")
        self.proc = subprocess.Popen([str(binary), "-m", str(weights), "--host", "127.0.0.1",
                    "--port", str(port), "--embeddings", "--pooling", "last", "-ngl", "0", "-t", str(threads),
                    "-c", "4096", "-b", "2048", "-ub", "2048", "--parallel", "1"],
                    cwd=ROOT, stdout=self.log, stderr=self.log, creationflags=subprocess.CREATE_NO_WINDOW)
        try:
            deadline = time.monotonic() + 120
            while time.monotonic() < deadline:
                if self.proc.poll() is not None:
                    raise RuntimeError(f"llama-server exit {self.proc.returncode}")
                try:
                    with self.http.open(self.base + "/health", timeout=1) as reply:
                        if reply.status == 200:
                            break
                except OSError:
                    time.sleep(.08)
            else:
                raise TimeoutError("llama-server startup")
        except BaseException:
            self.close()
            raise

    def embed(self, texts, query):
        if query:
            texts = ["Instruct: Given a question about past conversations, retrieve a passage that provides evidence to answer it.\nQuery:" + t for t in texts]
        body = json.dumps({"input": texts}, ensure_ascii=False).encode("utf-8")
        request = urllib.request.Request(self.base+"/v1/embeddings", data=body, headers={"Content-Type":"application/json"})
        with self.http.open(request, timeout=120) as reply:
            values = sorted(json.load(reply)["data"], key=lambda row: row["index"])
        return to_unit([entry["embedding"] for entry in values])

    def close(self):
        if self.proc.poll() is None:
            self.proc.terminate()
            self.proc.wait(timeout=10)
        self.log.close()

class Monitor:
    def __init__(self):
        self.samples = []
        self.stop = threading.Event()
        self.root = psutil.Process()
        self.cpu = {}
        self.thread = threading.Thread(target=self.watch, daemon=True)

    def watch(self):
        while not self.stop.is_set():
            rss = 0
            for proc in [self.root, *self.root.children(recursive=True)]:
                try:
                    rss += proc.memory_info().rss
                    cpu = proc.cpu_times()
                    self.cpu[proc.pid] = cpu.user + cpu.system
                except psutil.NoSuchProcess:
                    continue
            self.samples.append((time.perf_counter(), rss))
            self.stop.wait(.05)

parser = argparse.ArgumentParser()
parser.add_argument("model", choices=("lexical","e5","e5int8","bge","bgeint8","qwen06","qwen4","qwen8"))
parser.add_argument("--startup-only", type=int, default=0)
parser.add_argument("--smoke", action="store_true")
args = parser.parse_args()
corpus = rows("documents.jsonl")
qs = rows("queries.jsonl")
if args.model == "lexical":
    summary, ranks = lexical(corpus, qs)
    result = {"model": args.model, "summary": summary, "ranks": ranks}
else:
    mon = Monitor()
    start = time.perf_counter()
    mon.thread.start()
    engine = None
    try:
        engine = (Qwen if args.model.startswith("qwen") else OnnxModel)(args.model,4)
        ready = time.perf_counter() - start
        first = engine.embed([qs[0]["query"]], True)
        cold = time.perf_counter() - start
        if args.smoke:
            print(f"{args.model}: {first.shape}, ready={ready:.3f}", flush=True)
            vectors = engine.embed([q["query"] for q in qs[:5]], True)
            print(f"batch verified {vectors.shape}", flush=True)
            sys.exit()
        if args.startup_only:
            result = {"model": args.model, "startup_s": ready, "time_to_first_vector_s": cold, "dimension":first.shape[1]}
        else:
            t0 = time.perf_counter()
            docs = np.concatenate([engine.embed([x["text"] for x in corpus[i:i+16]],False) for i in range(0,len(corpus),16)])
            indexing = time.perf_counter() - t0
            t1 = time.perf_counter()
            queries = np.concatenate([engine.embed([q["query"] for q in qs[i:i+12]],True) for i in range(0,len(qs),12)])
            summary,ranks = score(queries @ docs.T,corpus,qs)
            context = [{**q,"query":q["unbound"],"slice":"context_unbound"} for q in qs if q.get("unbound")]
            unbound = engine.embed([q["query"] for q in context],True)
            context_scores,_ = score(unbound @ docs.T,corpus,context)
            latency = []
            for i in range(10):
                for index in (0, 1, 2, 3, 35, 71):
                    t = time.perf_counter()
                    _ = engine.embed([qs[index]["query"]],True) @ docs.T
                    latency.append((time.perf_counter()-t)*1000)
            long_latency = {}
            for count in (128,512):
                periods = []
                # Repeated Chinese text targets lengths, actual token counts depend on the tokenizer/template.
                inp = ("阶段计划更新，需要查证。" * (count//11+1))[:count]
                for _ in range(10):
                    t = time.perf_counter()
                    _ = engine.embed([inp],True) @ docs.T
                    periods.append((time.perf_counter()-t)*1000)
                long_latency[str(count)] = {"p50_ms":percent(periods,.5),"p95_ms":percent(periods,.95)}
            steady = [rss for tm,rss in mon.samples if tm>=t1]
            result = {"model":args.model, "threads":4, "dimension":int(docs.shape[1]),"documents":len(corpus),
                      "queries":len(qs),"summary":summary,"ranks":ranks,"context_unbound":context_scores["all"],
                      "startup_s":ready,"time_to_first_vector_s":cold,"indexing_s":indexing,
                      "hot_n":len(latency),"p50_ms":percent(latency,.5),"p95_ms":percent(latency,.95),
                      "long_chinese_char_latency":long_latency,
                      "steady_rss_mib":statistics.median(steady)/2**20 if steady else None}
    finally:
        mon.stop.set()
        mon.thread.join()
        if engine:
            engine.close()
    duration = time.perf_counter() - start
    result.update({"peak_rss_mib":max(rss for _,rss in mon.samples)/2**20,
                   "wall_s":duration,"cpu_s_sampled":sum(mon.cpu.values()),
                   "average_core_equivalent_sampled":sum(mon.cpu.values())/duration})
    result["runtime"] = {name:importlib.metadata.version(name) for name in ("numpy","onnxruntime","tokenizers","psutil")}
file = ROOT / "results" / (f"{args.model}-startup-{args.startup_only}.json" if args.startup_only else f"{args.model}.json")
file.write_text(json.dumps(result, indent=2, ensure_ascii=False)+"\n", encoding="utf-8")
print(json.dumps({k:v for k,v in result.items() if k!="ranks"},ensure_ascii=False))
