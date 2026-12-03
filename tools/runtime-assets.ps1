function Get-RuntimeAssetSha256([string]$Path) {
    $Hasher = [Security.Cryptography.SHA256]::Create()
    try {
        $Stream = [IO.File]::OpenRead($Path)
        try {
            return [BitConverter]::ToString($Hasher.ComputeHash($Stream)).Replace("-", "").ToLowerInvariant()
        } finally {
            $Stream.Dispose()
        }
    } finally {
        $Hasher.Dispose()
    }
}
