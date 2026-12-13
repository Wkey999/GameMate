"""Optional CPU-only models. stdin/stdout are private JSON lines, no network."""
import os
import sys
import sysconfig
import json
import hashlib
from pathlib import Path

sys.path.extend([sysconfig.get_path("purelib", scheme="nt_user"), sysconfig.get_path("purelib")])
for name in ("OMP_NUM_THREADS", "MKL_NUM_THREADS", "OPENBLAS_NUM_THREADS", "RAYON_NUM_THREADS"):
    os.environ[name] = "1"
os.environ["TOKENIZERS_PARALLELISM"] = "false"
import numpy as np
import onnxruntime as ort

root = Path(sys.argv[1])
hashes = {
    "bge.onnx": "15b717c382bcb518ba457b93ea6850ede7f4f1cd8937454aa06972366cd19bcc",
    "tokenizer.json": "48cea5d44424912a6fd1ea647bf4fe50b55ab8b1e5879c3275f80e339e8fae26",
    "rec.onnx": "5825fc7ebf84ae7a412be049820b4d86d77620f204a041697b0494669b1742c5",
}
sessions = {}
tokenizer = None

def verified(name):
    path = root / name
    if path.stat().st_size > 25_000_000:
        raise ValueError()
    data = path.read_bytes()
    if hashlib.sha256(data).hexdigest() != hashes[name]:
        raise ValueError()
    return data

def model(name):
    if name not in sessions:
        opt = ort.SessionOptions()
        opt.intra_op_num_threads = opt.inter_op_num_threads = 1
        opt.add_session_config_entry("session.intra_op.allow_spinning", "0")
        opt.enable_cpu_mem_arena = False
        sessions[name] = ort.InferenceSession(verified(name), opt, providers=["CPUExecutionProvider"])
    return sessions[name]

def rank(texts):
    global tokenizer
    from tokenizers import Tokenizer
    if tokenizer is None:
        tokenizer = Tokenizer.from_str(verified("tokenizer.json").decode("utf8"))
        tokenizer.enable_truncation(max_length=64)
        tokenizer.enable_padding()
    encoder = model("bge.onnx")
    vectors = []
    for start in range(0, len(texts), 6):
        batch = tokenizer.encode_batch(texts[start:start + 6])
        inputs = {key: np.array([getattr(row, attr) for row in batch], dtype=np.int64)
                  for key, attr in (("input_ids", "ids"), ("attention_mask", "attention_mask"),
                                    ("token_type_ids", "type_ids"))}
        vectors.extend(encoder.run(None, inputs)[0][:, 0, :].copy())
    vectors = np.stack(vectors)
    vectors /= np.maximum(np.linalg.norm(vectors, axis=1, keepdims=True), 1e-8)
    return (vectors[1:] @ vectors[0]).tolist()

def boss(path):
    from PIL import Image, ImageOps
    rec = model("rec.onnx")
    alphabet = [""] + rec.get_modelmeta().custom_metadata_map["character"].splitlines() + [" "]
    with Image.open(path) as image:
        w, h = image.size
        if not 1.70 < w / h < 1.84 or w > 1920:
            return None
        votes = []
        for left, top, right, bottom in [(.243, .761, .424, .800), (.242, .766, .486, .802)]:
            region = image.crop((round(left*w), round(top*h), round(right*w), round(bottom*h)))
            gray = ImageOps.autocontrast(region.convert("L"))
            line = gray.resize((round(48*gray.width/gray.height), 48), Image.Resampling.BICUBIC)
            data = np.asarray(line.convert("RGB"), dtype=np.float32) / 127.5 - 1
            scores = rec.run(None, {"x": data.transpose(2,0,1)[None]})[0][0]
            ids = scores.argmax(axis=1)
            keep = (ids != 0) & (ids != np.r_[-1, ids[:-1]])
            if not keep.any() or scores.max(axis=1)[keep].mean() < .85:
                return None
            votes.append("".join(alphabet[i] for i in ids[keep]).strip())
        return votes[0] if votes[0] == votes[1] else None

def pbz_roi(im):
    from PIL import Image, ImageOps
    rec = model("rec.onnx")
    alphabet = [""] + rec.get_modelmeta().custom_metadata_map["character"].splitlines() + [" "]
    # Normalize only the small strip under the boss bars.
    w=im.width
    strip=im.crop((0,0,w,round(160*w/1920))).convert("L").resize((1920,160))
    gray=np.asarray(strip,dtype=np.int16)
    def bar(cx):
        x=cx-236
        y=gray[87:93,x:x+475].mean(axis=0)
        edge=np.maximum(gray[84:86,x:x+475].mean(axis=0),gray[94:96,x:x+475].mean(axis=0))
        fill=(y>105)&(y-edge>32)
        if fill[:8].sum()<5 or np.std(y[:7])>24: return None
        gaps=np.flatnonzero(np.convolve((~fill).astype(int),np.ones(6),mode="valid")>=5)
        size=int(gaps[0]) if gaps.size else 475
        if size<8 or np.std(y[1:size])>22: return None
        return round(min(100,100*size/475))
    def read(cx):
        votes=[]
        for top,bottom in [(112,150),(110,152)]:
            region=strip.crop((cx-236,top,cx+236,bottom))
            region=ImageOps.autocontrast(region,cutoff=1)
            line=region.resize((round(48*region.width/region.height),48),Image.Resampling.BICUBIC)
            x=np.asarray(line.convert("RGB"),dtype=np.float32)/127.5-1
            scores=rec.run(None,{"x":x.transpose(2,0,1)[None]})[0][0]
            ids=scores.argmax(axis=1)
            keep=(ids!=0)&(ids!=np.r_[-1,ids[:-1]])
            if not keep.any(): return None
            name="".join(alphabet[i] for i in ids[keep]).strip().replace(" ","").replace(":","：")
            votes.append((name,round(float(scores.max(axis=1)[keep].mean()),3)))
        return votes
    left,right=bar(560),bar(1360)
    centers=[560,1360] if left and right else [960]
    output=[]
    for c in centers:
        hp=bar(c)
        if not hp: continue
        votes=read(c)
        if not votes or votes[0][0]!=votes[1][0] or min(p for _,p in votes)<.86: return None
        name=votes[0][0]
        if not 3<=len(name)<=20 or name.startswith("：") or name.endswith("："): return None
        if not all("\u4e00"<=ch<="\u9fff" or ch in "：·" for ch in name): return None
        output.append([name,hp])
    return output or None

def pbz(path):
    from PIL import Image
    with Image.open(path) as im:
        if not 1.76 < im.width/im.height < 1.80 or not 1280<=im.width<=1920: return None
        return pbz_roi(im)

for line in sys.stdin.buffer:
    try:
        job = json.loads(line)
        if "pbz" in job:
            result = pbz(job["pbz"])
        else:
            result = boss(job["frame"]) if "frame" in job else rank(job["texts"])
        print(json.dumps(result, allow_nan=False), flush=True)
    except Exception:
        print("null", flush=True)
