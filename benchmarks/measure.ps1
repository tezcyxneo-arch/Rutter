$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$suffix = if ($env:OS -eq 'Windows_NT') { '.exe' } else { '' }
$dir = Join-Path ([IO.Path]::GetTempPath()) ("rutter-bench-" + [guid]::NewGuid())
[IO.Directory]::CreateDirectory($dir) | Out-Null
try {
    Push-Location $root
    try {
        cargo build --release
        if ($LASTEXITCODE -ne 0) { throw 'cargo build failed' }
        $rutter = Join-Path $root "target/release/rutter$suffix"
        $native = Join-Path $dir "native$suffix"
        $rust = Join-Path $dir "rust$suffix"
        & $rutter build benchmarks/sum.rt $native
        if ($LASTEXITCODE -ne 0) { throw 'Rutter build failed' }
        rustc -C opt-level=3 -C overflow-checks=yes benchmarks/sum.rs -o $rust
        if ($LASTEXITCODE -ne 0) { throw 'rustc failed' }
        $cases = @(
            @{ Name = 'Rutter native'; Exe = $native; Args = @() },
            @{ Name = 'Rust'; Exe = $rust; Args = @() },
            @{ Name = 'Rutter VM'; Exe = $rutter; Args = @('run', 'benchmarks/sum.rt') }
        )
        $cc = Get-Command gcc,clang -ErrorAction SilentlyContinue | Select-Object -First 1
        $cpp = Get-Command g++,clang++ -ErrorAction SilentlyContinue | Select-Object -First 1
        $vcvars = Get-ChildItem 'C:\Program Files\Microsoft Visual Studio' -Filter vcvars64.bat -Recurse -ErrorAction SilentlyContinue | Select-Object -First 1
        if ($cc) {
            $c = Join-Path $dir "c$suffix"
            & $cc.Source -O3 benchmarks/sum.c -o $c
            if ($LASTEXITCODE -ne 0) { throw 'C build failed' }
            $cases += @{ Name = 'C'; Exe = $c; Args = @() }
        } elseif ($vcvars) {
            $c = Join-Path $dir "c$suffix"
            $cmd = 'call "' + $vcvars.FullName + '" && cl /O2 /Fe:' + $c + ' ' + (Join-Path $root 'benchmarks/sum.c')
            & cmd /c $cmd
            if ($LASTEXITCODE -ne 0) { throw 'C build failed' }
            $cases += @{ Name = 'C'; Exe = $c; Args = @() }
        } else {
            Write-Host 'C compiler not found; skipping C benchmark.'
        }
        if ($cpp) {
            $cppBinary = Join-Path $dir "cpp$suffix"
            & $cpp.Source -O3 benchmarks/sum.cpp -o $cppBinary
            if ($LASTEXITCODE -ne 0) { throw 'C++ build failed' }
            $cases += @{ Name = 'C++'; Exe = $cppBinary; Args = @() }
        } elseif ($vcvars) {
            $cppBinary = Join-Path $dir "cpp$suffix"
            $cmd = 'call "' + $vcvars.FullName + '" && cl /O2 /EHsc /Fe:' + $cppBinary + ' ' + (Join-Path $root 'benchmarks/sum.cpp')
            & cmd /c $cmd
            if ($LASTEXITCODE -ne 0) { throw 'C++ build failed' }
            $cases += @{ Name = 'C++'; Exe = $cppBinary; Args = @() }
        } else {
            Write-Host 'C++ compiler not found; skipping C++ benchmark.'
        }
        $expected = $null
        foreach ($case in $cases) {
            $times = @()
            $exe = $case.Exe
            $arguments = $case.Args
            for ($i = 0; $i -lt 3; $i++) {
                $watch = [Diagnostics.Stopwatch]::StartNew()
                $result = & $exe @arguments
                $watch.Stop()
                if ($LASTEXITCODE -ne 0) { throw 'Program failed' }
                if ($null -eq $expected) { $expected = "$result" }
                if ("$result" -ne $expected) { throw 'Output mismatch' }
                $times += $watch.Elapsed.TotalMilliseconds
            }
            $mean = [Math]::Round(($times | Measure-Object -Average).Average, 2)
            Write-Host "$($case.Name): $mean ms; output=$expected"
        }
    } finally { Pop-Location }
} finally {
    if (Test-Path $dir) { Remove-Item -Recurse -Force $dir -ErrorAction SilentlyContinue }
}

