# Regenerates crates/veil-translate/catalog.json, the translation models VEIL can download
# (D-036), from Mozilla's model registry. Run by a developer when updating the catalog; the
# browser never reads the registry itself. Keeps one released model per direction
# ("Release Desktop" before "Release"), with its file paths, the model's size and SHA-256.
#   powershell -NoProfile -File scripts/translate-catalog.ps1 [-Registry <models.json>]
param([string]$Registry)
$ErrorActionPreference = 'Stop'
$src = 'https://storage.googleapis.com/moz-fx-translations-data--303e-prod-translations-data/db/models.json'
if ($Registry) { $j = Get-Content -Raw $Registry | ConvertFrom-Json }
else { $j = Invoke-RestMethod -Uri $src -UserAgent 'VEIL-dev' }
$rank = @{ 'Release Desktop' = 0; 'Release' = 1 }
$out = foreach ($p in ($j.models.PSObject.Properties | Sort-Object Name)) {
    $pick = $p.Value | Where-Object { $rank.ContainsKey([string]$_.releaseStatus) } | Sort-Object { $rank[[string]$_.releaseStatus] } | Select-Object -First 1
    if (-not $pick) { continue }
    $f = $pick.files
    # One shared vocabulary, or a source and a target one (CJK models).
    $vocabs = if ($f.vocab.path) { @($f.vocab.path) } elseif ($f.srcVocab.path -and $f.trgVocab.path) { @($f.srcVocab.path, $f.trgVocab.path) } else { @() }
    if (-not ($f.model.path -and $f.lexicalShortlist.path -and $vocabs.Count -and $f.model.uncompressedHash)) { continue }
    [ordered]@{
        from = $pick.sourceLanguage
        to = $pick.targetLanguage
        model = $f.model.path
        lex = $f.lexicalShortlist.path
        vocabs = $vocabs
        size = [int64]$f.model.uncompressedSize
        sha256 = $f.model.uncompressedHash
    }
}
$doc = [ordered]@{ generated = $j.generated; base = $j.baseUrl; models = @($out) }
$dest = Join-Path $PSScriptRoot '..\crates\veil-translate\catalog.json'
New-Item -ItemType Directory -Force (Split-Path $dest) | Out-Null
[IO.File]::WriteAllText($dest, ($doc | ConvertTo-Json -Depth 5))
"$(@($out).Count) models -> $dest"
