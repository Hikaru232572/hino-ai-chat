
$ErrorActionPreference='Stop'
$r=Join-Path (Get-Location).Path 'research/phase0-20261127'
$env:TEMP="$r/tmp"
$env:TMP="$r/tmp"
$env:PYTHONDONTWRITEBYTECODE='1'
$checks=[ordered]@{
 e5int8=@('e5/model-int8.onnx','e5/tokenizer.json')
 qwen06=@('qwen06/Qwen3-Embedding-0.6B-Q8_0.gguf')
 bge=@('bge/model.onnx','bge/model.onnx_data','bge/Constant_7_attr__value','bge/tokenizer.json')
 qwen4=@('qwen4/Qwen3-Embedding-4B-Q4_K_M.gguf')
 e5=@('e5/model.onnx','e5/tokenizer.json')
}
$deadline=(Get-Date).AddMinutes(100)
$done=@{}
while((Get-Date) -lt $deadline -and $done.Count -lt $checks.Count){
 foreach($name in $checks.Keys){
  if($done.ContainsKey($name)){continue}
  $missing=@($checks[$name] | Where-Object {!(Test-Path -LiteralPath "$r/models/$_")})
  if($missing.Count){continue}
  $done[$name]=$true
  python -IB "$r/bench.py" $name *> "$r/results/$name.log"
  $exit=$LASTEXITCODE
  "finish $name code=$exit"
  if($exit -eq 0){
   foreach($n in 1,2){
    python -IB "$r/bench.py" $name --startup-only $n *> "$r/results/$name-startup-$n.log"
    "startup $name $n code=$LASTEXITCODE"
   }
  }
 }
 if($done.Count -lt $checks.Count){Start-Sleep -Seconds 10}
}
"Finished: $($done.Keys -join ', ')"
