$root = Get-Location
$enc = New-Object System.Text.UTF8Encoding($false)

$htmlFiles = Get-ChildItem -Path $root -Include *.html -Recurse | Where-Object { $_.FullName -notmatch "\\target\\|\\node_modules\\" }
foreach ($f in $htmlFiles) {
$raw = Get-Content -Path $f.FullName -Raw
if ($raw -notmatch '<meta\s+charset=["\x27]?utf-8["\x27]?\s*/?>') {
if ($raw -match "<head[^>]*>") {
  $raw = $raw -replace "(<head[^>]*>)", ('$1' + "`r`n  <meta charset=`"utf-8`">")
}
}
[System.IO.File]::WriteAllText($f.FullName, $raw, $enc)
}

$uiFiles = Get-ChildItem -Path $root -Include *.html,*.js,*.jsx,*.ts,*.tsx,*.css,*.json -Recurse | Where-Object { $_.FullName -notmatch "\\target\\|\\node_modules\\" }
foreach ($f in $uiFiles) {
$raw = Get-Content -Path $f.FullName -Raw
$fixed = $raw
$fixed = $fixed -replace "ConfiguraciÃ³n", "Configuración"
$fixed = $fixed -replace "sesiÃ³n", "sesión"
$fixed = $fixed -replace "configuraciÃ³n", "configuración"
$fixed = $fixed -replace "Guardado con exito", "Guardado con éxito"
$fixed = $fixed -replace "Ocurrio un error", "Ocurrió un error"
$fixed = $fixed -replace "accion", "acción"
$fixed = $fixed -replace "Ã¡", "á"
$fixed = $fixed -replace "Ã©", "é"
$fixed = $fixed -replace "Ã­", "í"
$fixed = $fixed -replace "Ã³", "ó"
$fixed = $fixed -replace "Ãº", "ú"
$fixed = $fixed -replace "Ã±", "ñ"
$fixed = $fixed -replace "Ã\x81", "Á"
$fixed = $fixed -replace "Ã\x89", "É"
$fixed = $fixed -replace "Ã\x8d", "Í"
$fixed = $fixed -replace "Ã\x93", "Ó"
$fixed = $fixed -replace "Ã\x9a", "Ú"
$fixed = $fixed -replace "Ã\x91", "Ñ"
$fixed = $fixed -replace "Â¿", "¿"
$fixed = $fixed -replace "Â¡", "¡"

if ($fixed -match "Tokens por Sub regalada") {
$fixed = $fixed -replace "Tokens por Sub regalada", "Cada X subs regaladas"
$fixed = $fixed -replace "(<label[^>]*>\s*Cada X subs regaladas\s*</label>\s*<input[^>]*>)", ('$1' + "`r`n<label>Tokens</label>`r`n<input id=`"gift_sub_tokens`" name=`"gift_sub_tokens`" type=`"number`" min=`"0`" value=`"1`" />")
}

if ($fixed -ne $raw) {
[System.IO.File]::WriteAllText($f.FullName, $fixed, $enc)
Write-Host "Actualizado: $($f.FullName)" -ForegroundColor Green
}
}

$libPath = Join-Path $root "src-tauri\src\lib.rs"
if (Test-Path $libPath) {
$rs = Get-Content -Path $libPath -Raw
if ($rs -notmatch "gift_sub_threshold") {
$rs = $rs -replace "(pub song_cost:\s*i64,)", ('$1' + "`r`n    #[serde(default = `"default_gift_sub_threshold`")]`r`n    pub gift_sub_threshold: i64,`r`n    #[serde(default = `"default_gift_sub_tokens`")]`r`n    pub gift_sub_tokens: i64,")
$rs = $rs -replace "(fn default_song_cost\(\) -> i64 \{[^\}]+\})", ('$1' + "`r`nfn default_gift_sub_threshold() -> i64 { 1 }`r`nfn default_gift_sub_tokens() -> i64 { 1 }")
$rs = $rs -replace "(song_cost:\s*1,)", ('$1' + "`r`n            gift_sub_threshold: 1,`r`n            gift_sub_tokens: 1,")
[System.IO.File]::WriteAllText($libPath, $rs, $enc)
Write-Host "Actualizado Rust: $libPath" -ForegroundColor Green
}
}

cargo check --manifest-path (Join-Path $root "src-tauri\Cargo.toml") --message-format=short
