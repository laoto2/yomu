# Build the Yomu APK for an x86_64 emulator (MuMu, Android Studio AVD).
# Requires: Rust, cargo-apk2, Android SDK + NDK r30.
#
#   .\scripts\build-android.ps1            # debug
#   .\scripts\build-android.ps1 -Release   # optimized (much faster reader)
param([switch]$Release)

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

$cargoArgs = @("apk2", "build", "--target", "x86_64-linux-android", "--lib")
$profile = "debug"
if ($Release) {
    $profile = "release"
    $cargoArgs += "--release"
    # Local testing only: sign with the debug key unless a release key is set.
    if (-not $env:CARGO_APK_RELEASE_KEYSTORE) {
        $env:CARGO_APK_RELEASE_KEYSTORE = "$env:USERPROFILE\.android\debug.keystore"
    }
    if (-not $env:CARGO_APK_RELEASE_KEYSTORE_PASSWORD) {
        $env:CARGO_APK_RELEASE_KEYSTORE_PASSWORD = "android"
    }
}

Push-Location "$root\crates\app"
$previous = $ErrorActionPreference
$ErrorActionPreference = "Continue"
try {
    cargo @cargoArgs
    if ($LASTEXITCODE -ne 0) { throw "cargo apk2 failed with exit code $LASTEXITCODE" }
} finally {
    $ErrorActionPreference = $previous
    Pop-Location
}

$apk = Get-ChildItem "$root\target\$profile\apk" -Filter "*.apk" -ErrorAction SilentlyContinue |
    Sort-Object LastWriteTime -Descending |
    Select-Object -First 1
if ($apk) { Write-Host "APK: $($apk.FullName)" }
