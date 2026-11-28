"""Local BGE CPU inference over inherited pipes. The worker stores no inputs."""
import hashlib
import json
import os
from pathlib import Path
import sys

root = Path(sys.argv[1]).resolve()
sys.path.insert(0, str(root / "runtime"))
os.environ["OPENBLAS_NUM_THREADS"] = "1"
os.environ["OMP_NUM_THREADS"] = "4"
os.environ["TOKENIZERS_PARALLELISM"] = "false"

# These are the exact phase-zero artifacts defining this vector space.
ARTIFACTS = {
    'model.onnx': '2ae45f0921f0270c5e3e73b0f192f81734c9a2daee183b50f29d8b08e6d6bcf8',
    'tokenizer.json': '6710678b12670bc442b99edc952c4d996ae309a7020c1fa0096dd245c2faf790',
    'Constant_7_attr__value': 'cdf16f72c5d07b36484056e601ed9687f78477e5d85cee85a34f2406b7fb5906',
}

def main():
    import numpy as np
    import onnxruntime as ort
    from tokenizers import Tokenizer

    model = root / "models" / "bgeint8"
    for name, expected in ARTIFACTS.items():
        with (model / name).open("rb") as stream:
            if hashlib.file_digest(stream, "sha256").hexdigest() != expected:
                raise ValueError("Embedding artifact failed verification")
    config = ort.SessionOptions()
    config.intra_op_num_threads = 4
    config.inter_op_num_threads = 1
    session = ort.InferenceSession(str(model / "model.onnx"), config, providers=["CPUExecutionProvider"])
    tokenizer = Tokenizer.from_file(str(model / "tokenizer.json"))
    tokenizer.enable_truncation(max_length=512)
    tokenizer.enable_padding()
    dtypes = {"tensor(int32)": np.int32, "tensor(int64)": np.int64}
    inputs = {tensor.name: dtypes[tensor.type] for tensor in session.get_inputs()}
    outputs = [tensor.name for tensor in session.get_outputs()]
    output = next((name for name in ("dense_vecs", "sentence_embedding", "last_hidden_state")
                   if name in outputs), outputs[0])
    print("ready", flush=True)
    for line in sys.stdin.buffer:
        texts = json.loads(line)
        if not isinstance(texts, list) or not 1 <= len(texts) <= 8 or any(
            not isinstance(text, str) or not 1 <= len(text) <= 512 for text in texts
        ):
            raise ValueError("Invalid bounded batch")
        encoded = tokenizer.encode_batch(texts)
        batch = {"input_ids": [t.ids for t in encoded], "attention_mask": [t.attention_mask for t in encoded],
                 "token_type_ids": [t.type_ids for t in encoded]}
        values = session.run([output], {name: np.asarray(batch[name], dtype=typ)
                                       for name, typ in inputs.items()})[0]
        if values.ndim == 3:
            values = values[:, 0, :]
        values = np.asarray(values, dtype=np.float32)
        norm = np.linalg.norm(values, axis=1, keepdims=True)
        if values.shape != (len(texts), 1024) or not np.isfinite(values).all() or (norm == 0).any():
            raise ValueError("Invalid BGE embedding")
        print(json.dumps((values / norm).tolist(), separators=(",", ":"), allow_nan=False), flush=True)


if __name__ == "__main__":
    main()
