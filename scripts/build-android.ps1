# Build the Yomu APK for MuMu (x86_64), a real phone (arm64), or both.
# Requires: Rust, cargo-apk2, Android SDK + NDK r30.
#
#   .\scripts\build-android.ps1                      # debug x86_64
#   .\scripts\build-android.ps1 -Release             # optimized x86_64
#   .\scripts\build-android.ps1 -Release -Abi arm64  # optimized arm64
#   .\scripts\build-android.ps1 -Release -Abi both   # both ABIs
param(
    [switch]$Release,
    [ValidateSet("x86_64", "arm64", "both")]
    [string]$Abi = "x86_64"
)

$ErrorActionPreference = "Stop"

$root = Split-Path -Parent $PSScriptRoot
$sdk = if ($env:ANDROID_HOME) { $env:ANDROID_HOME } else { "$env:LOCALAPPDATA\Android\Sdk" }
if (-not (Test-Path $sdk)) { throw "Android SDK not found at $sdk" }

$ndk = Get-ChildItem "$sdk\ndk" -Directory -ErrorAction SilentlyContinue |
    Sort-Object Name -Descending |
    Select-Object -First 1
if (-not $ndk) { throw "Android NDK not found under $sdk\ndk (r30+ required)" }

$env:ANDROID_HOME = $sdk
$env:ANDROID_SDK_ROOT = $sdk
$env:ANDROID_NDK = $ndk.FullName
$env:ANDROID_NDK_ROOT = $ndk.FullName
$env:ANDROID_NDK_HOME = $ndk.FullName

# Skia's Android binary fetch uses curl; a dead local proxy makes it fail and
# fall back to a full Skia build. Let it go direct.
$env:HTTP_PROXY = ""
$env:HTTPS_PROXY = ""
$env:http_proxy = ""
$env:https_proxy = ""
$env:NO_PROXY = "*"

$targets = switch ($Abi) {
    "x86_64" { @("x86_64-linux-android") }
    "arm64" { @("aarch64-linux-android") }
    "both" { @("x86_64-linux-android", "aarch64-linux-android") }
}

$profile = "debug"
if ($Release) {
    $profile = "release"
    # Local testing only: sign with the debug key unless a release key is set.
    if (-not $env:CARGO_APK_RELEASE_KEYSTORE) {
        $env:CARGO_APK_RELEASE_KEYSTORE = "$env:USERPROFILE\.android\debug.keystore"
    }
    if (-not $env:CARGO_APK_RELEASE_KEYSTORE_PASSWORD) {
        $env:CARGO_APK_RELEASE_KEYSTORE_PASSWORD = "android"
    }
}

foreach ($target in $targets) {
    $cargoArgs = @("apk2", "build", "--target", $target, "--lib")
    if ($Release) { $cargoArgs += "--release" }

    Push-Location "$root\crates\app"
    $previous = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    try {
        cargo @cargoArgs
        if ($LASTEXITCODE -ne 0) { throw "cargo apk2 failed for $target with exit code $LASTEXITCODE" }
    } finally {
        $ErrorActionPreference = $previous
        Pop-Location
    }

    # cargo-apk2 writes one APK per run; copy it before the next target
    # overwrites the same path.
    $apk = "$root\target\$profile\apk\yomu.apk"
    if (-not (Test-Path $apk)) { throw "APK not found at $apk" }
    $dest = "$root\target\$profile\apk\yomu-$target.apk"
    Copy-Item $apk $dest -Force
    Write-Host "APK: $dest"
}
