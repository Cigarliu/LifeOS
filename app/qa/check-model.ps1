$ErrorActionPreference = 'Stop'
$assets = @{
  'det.bin'='1bfa79b8986150a034d1fdadbd673888f160f30ad6870a3ddaf6fe22c2cc3324'
  'rec.bin'='f2a90bb25e76c75673c79de5caff5d91c6dc252ab43309e1d4e16f16d6084ce4'
  'dict.txt'='c5cbe34ef40c29c4df07ed012bf96569cb69a2d2a01a07027e9f13cb832bd9cd'
}
foreach ($key in $assets.Keys) {
  if ((Get-FileHash "model/$key").Hash -ne $assets[$key]) {throw "Unexpected OCR asset $key"}
}
