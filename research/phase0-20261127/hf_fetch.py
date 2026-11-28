
from pathlib import Path
import os, sys, shutil
ROOT = Path(__file__).resolve().parent
sys.path.insert(0,str(ROOT/"runtime"))
os.environ["HF_HOME"] = str(ROOT/"hf-cache")
os.environ["HF_HUB_DISABLE_TELEMETRY"] = "1"
os.environ["HF_HUB_DISABLE_IMPLICIT_TOKEN"] = "1"
os.environ["HF_XET_NUM_CONCURRENT_RANGE_GETS"] = "8"
os.environ["HF_HUB_DOWNLOAD_TIMEOUT"] = "60"
from huggingface_hub import hf_hub_download
jobs = {
"e5": ("intfloat/multilingual-e5-small","ccc66d3",[("onnx/model_qint8_avx512_vnni.onnx","model-int8.onnx"),("onnx/tokenizer.json","tokenizer.json")]),
"qwen06": ("Qwen/Qwen3-Embedding-0.6B-GGUF","370f27d",[("Qwen3-Embedding-0.6B-Q8_0.gguf","Qwen3-Embedding-0.6B-Q8_0.gguf")])
}
name=sys.argv[1]
repo, rev, files = jobs[name]
for path, basename in files:
    dest=ROOT/"models"/name/basename
    if dest.exists():
        continue
    saved=Path(hf_hub_download(repo, filename=path, revision=rev, token=False)).resolve()
    try:
        os.link(saved,dest)
    except FileExistsError:
        pass
    print(f"{dest.name}: {dest.stat().st_size}",flush=True)
