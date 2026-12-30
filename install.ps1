# Basalt Manager — one-line installer for Windows (PowerShell 5.1+): ONLY the `basalt` terminal.
#
#     irm -TimeoutSec 120 https://github.com/MoonHunterVIP/basalt-manager/releases/latest/download/install.ps1 | iex
#
# The desktop panel is installed SEPARATELY (this one-liner does not touch it):
# download Basalt-Manager-*-Windows-Setup.exe (or the Portable zip) from the release
# folder. This script installs only the terminal.
#
# What it does, in order (and nothing more):
#   1. checks the platform (Windows x64) and fetches install-manifest.txt from the release folder;
#   2. downloads the terminal exe named in the manifest and checks its SHA-256;
#   3. puts the terminal in <Basalt root>\manager\bin\basalt.exe (the same folder the
#      Setup.exe panel uses, so state and logs are shared; the root is
#      %LOCALAPPDATA%\Programs\Basalt by default) and adds that bin directory to the user
#      PATH (to not touch PATH: $env:BASALT_NO_PATH='1');
#   4. prints what to run.
#
# The engine and the models are NOT part of this: the panel's first-run wizard (or
# `basalt launch`) downloads them itself.
#
# Settings (all optional): $env:BASALT_FEED — release folder URL (default GitHub
# Releases MoonHunterVIP/basalt-manager); $env:BASALT_DATA_DIR — install folder
# (default <Basalt root>\manager, i.e. %LOCALAPPDATA%\Programs\Basalt\manager; an
# already installed panel is found and its folder is reused).
& {   # child scope: `irm | iex` runs in the caller's scope — script variables must not overwrite it
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

function Die([string]$msg) { [Console]::Error.WriteLine("basalt installer: $msg"); throw "basalt installer stopped" }
# older Windows 10 builds offer Windows PowerShell 5.1 with TLS 1.0/1.1 only, but GitHub accepts only 1.2;
# a corporate proxy may wait for the inbound Windows session
try { [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12 } catch { }
try { if ([Net.WebRequest]::DefaultWebProxy) { [Net.WebRequest]::DefaultWebProxy.Credentials = [Net.CredentialCache]::DefaultNetworkCredentials } } catch { }

$feed = if ($env:BASALT_FEED) { $env:BASALT_FEED } else { 'https://github.com/MoonHunterVIP/basalt-manager/releases/latest/download' }
$feed = $feed.TrimEnd('/')
$feedHost = try { ([Uri]$feed).Host } catch { '' }
if (-not $feedHost) { $feedHost = $feed }

# Network rule: drop a server that does not answer after 15 s and one more try; the
# download stops only if no bytes arrive for 60 s. HttpWebRequest works the same in
# Windows PowerShell 5.1 and PowerShell 7 and shows no login window.
function Fetch([string]$url, [string]$out) {
    for ($try = 1; ; $try++) {
        try {
            $req = [Net.WebRequest]::Create($url)
            $req.Timeout = 15000                                   # connection, TLS and server response (its headers)
            if ($req -is [Net.HttpWebRequest]) {
                $req.ReadWriteTimeout = 60000                      # 60 s without a byte — end the download
                $req.UserAgent = 'basalt-installer'
                if ([Net.WebRequest]::DefaultWebProxy) { $req.Proxy = [Net.WebRequest]::DefaultWebProxy }
            }
            $resp = $req.GetResponse()
            try {
                $in = $resp.GetResponseStream()
                $fs = [IO.File]::Create($out)
                try {
                    $buf = New-Object byte[] 1048576
                    while (($n = $in.Read($buf, 0, $buf.Length)) -gt 0) { $fs.Write($buf, 0, $n) }
                }
                finally { $fs.Dispose(); $in.Dispose() }
            }
            finally { $resp.Dispose() }
            return
        }
        catch {
            $e = $_.Exception
            $timedOut = $false
            while ($e) {
                if (($e -is [Net.WebException] -and $e.Status -eq [Net.WebExceptionStatus]::Timeout) -or ($e -is [TimeoutException]) -or
                    ($e -is [IO.IOException] -and $e.Message -match 'timed out|time out|timeout')) { $timedOut = $true }
                $e = $e.InnerException
            }
            if ($try -lt 2 -and $timedOut) { Start-Sleep -Seconds 2; continue }   # one more try — only after a timeout
            throw
        }
    }
}

# Adds $dir to the user PATH and changes nothing else in it: the value is read as
# written ("%USERPROFILE%\..." is not expanded, a trailing ";" is kept) and written
# back with the same type (REG_EXPAND_SZ stays REG_EXPAND_SZ).
function Add-ToUserPath([string]$dir) {
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $true)
    if (-not $key) { $key = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Environment') }
    try {
        $raw = $key.GetValue('Path', $null, [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
        $kind = if ($null -ne $raw) { $key.GetValueKind('Path') } else { [Microsoft.Win32.RegistryValueKind]::ExpandString }
        if ($null -eq $raw) { $raw = '' }
        $want = $dir.TrimEnd('\')
        foreach ($entry in ($raw -split ';')) {
            $e = $entry.Trim().Trim('"')
            if ($e -and [Environment]::ExpandEnvironmentVariables($e).TrimEnd('\') -ieq $want) { return $false }
        }
        $new = if ($raw.Trim() -eq '') { $dir } elseif ($raw.EndsWith(';')) { $raw + $dir } else { $raw + ';' + $dir }
        $key.SetValue('Path', $new, $kind)
    }
    finally { $key.Close() }
    # tell running programs (Explorer, new terminals) that the environment changed
    try { [Environment]::SetEnvironmentVariable('BasaltInstallNotify', '1', 'User'); [Environment]::SetEnvironmentVariable('BasaltInstallNotify', $null, 'User') } catch { }
    return $true
}

if (-not $feed) {
    Die 'установщик не знает, где папка релиза Basalt Manager. Укажите $env:BASALT_FEED и повторите, например: $env:BASALT_FEED=''https://example.org/basalt'''
}
if ([Environment]::OSVersion.Platform -ne 'Win32NT') { Die 'это установщик для Windows; на Linux используйте install.sh.' }
$arch = $env:PROCESSOR_ARCHITEW6432; if (-not $arch) { $arch = $env:PROCESSOR_ARCHITECTURE }
if ($arch -ne 'AMD64') { Die "на этом компьютере ($arch) Windows on ARM. Basalt Manager собран для x64 — установите его на ПК с процессором Intel или AMD (x64) и видеокартой NVIDIA Ampere/Ada/Blackwell." }
$platform = 'windows-x86_64'

Write-Host 'Basalt — установщик терминала'
Write-Host "  Этот компьютер: Windows $arch ($platform)"
Write-Host "  Папка релиза: $feed"

if (-not $env:BASALT_DATA_DIR -and -not $env:LOCALAPPDATA) {
    Die 'Windows не сказал, где ваша пользовательская папка. Укажите $env:BASALT_DATA_DIR, например $env:BASALT_DATA_DIR=''C:\BasaltManager'', и повторите.'
}
# Папка программы: тот же каталог, что у панели из Setup.exe, — <корень>\manager, где
# корень по умолчанию %LOCALAPPDATA%\Programs\Basalt (paths.rs::win_basalt_root).
$basaltRootDefault = Join-Path $env:LOCALAPPDATA 'Programs\Basalt'
$data = if ($env:BASALT_DATA_DIR) {
    $env:BASALT_DATA_DIR
} elseif (Test-Path (Join-Path $basaltRootDefault 'manager')) {
    Join-Path $basaltRootDefault 'manager'
} elseif (Test-Path (Join-Path $env:LOCALAPPDATA 'Basalt\manager')) {
    # панель 1.2 стоит в %LOCALAPPDATA%\Basalt\manager — терминал кладём туда же
    Join-Path $env:LOCALAPPDATA 'Basalt\manager'
} else {
    Join-Path $basaltRootDefault 'manager'
}
$work = Join-Path ([IO.Path]::GetTempPath()) ("basalt-install-" + [Guid]::NewGuid().ToString('N').Substring(0, 8))
New-Item -ItemType Directory -Path $work | Out-Null
try {
    # ---- manifest
    try { Fetch "$feed/install-manifest.txt" (Join-Path $work 'manifest.txt') }
    catch {
        [Console]::Error.WriteLine("    $($_.Exception.Message)")
        Die "$feedHost не ответил (или компьютер офлайн) — установщик не начался. Проверьте, что https://$feedHost открывается, и повторите ту же строку. Ничего не установлено."
    }
    $line = Get-Content (Join-Path $work 'manifest.txt') | Where-Object { $_ -match "^$platform\s" } | Select-Object -First 1
    if (-not $line) { Die "в этом релизе нет Basalt Manager для $platform." }
    $f = -split $line
    # line: platform version panel-archive sha size terminal-exe sha size
    $version, $termRel, $tsha, $tsize = $f[1], $f[5], $f[6].ToLower(), $f[7]
    Write-Host "  Версия $version (терминал $([math]::Round([double]$tsize / 1MB)) МБ)"

    # ---- terminal (exe)
    Write-Host 'Загружаю терминал...'
    $term = Join-Path $work 'basalt.exe'
    try { Fetch "$feed/$termRel" $term }
    catch {
        [Console]::Error.WriteLine("    $($_.Exception.Message)")
        Die 'загрузка остановилась: сервер не ответил или 60 секунд не приходили данные. Повторите ту же строку.'
    }
    $got = (Get-FileHash -Algorithm SHA256 $term).Hash.ToLower()
    if ($got -ne $tsha) { Die "терминал не совпадает с контрольной суммой релиза (получено $got, ожидалось $tsha). Ничего не установлено." }
    Write-Host '  Контрольная сумма терминала — ок.'

    # ---- in place: <Basalt root>\manager\bin (same folder as the Setup.exe panel)
    $bin = Join-Path $data 'bin'
    try {
        New-Item -ItemType Directory -Force -Path $bin | Out-Null
        # basalt.exe may be busy (terminal running) — then an honest failure
        Copy-Item -LiteralPath $term -Destination (Join-Path $bin 'basalt.exe') -Force
    }
    catch { Die "не удалось положить файлы в $bin ($($_.Exception.Message)). Закройте терминал Basalt и повторите." }
    Write-Host "  Терминал: $bin\basalt.exe"

    # ---- чужой basalt в PATH (паритет с install.sh:88-98): если basalt.exe из
    # папки, которая стоит в PATH раньше нашей, оболочка по-прежнему запустит
    # старый бинарь — честно предупреждаем (не молча кладём свой рядом).
    try {
        $minePath = Join-Path $bin 'basalt.exe'
        $other = Get-Command basalt.exe -ErrorAction SilentlyContinue |
            Where-Object { $_.Source -and ($_.Source -ine $minePath) } |
            Select-Object -First 1
        if ($other) {
            Write-Host "  Замечание: в PATH уже есть другой «basalt»: $($other.Source)"
            Write-Host "        Наш терминал — в $bin. Чтобы «basalt» запускал именно его,"
            Write-Host "        уберите старый файл или поднимите нашу папку выше в PATH."
        }
    } catch { }

    # ---- PATH: ask whether to add the terminal to the user PATH (as Strata does:
    # Windows — user PATH + notify new terminals).
    # BASALT_NO_PATH=1 — do not touch PATH; BASALT_PATH=1 — add without asking.
    $want_path = $true
    if ($env:BASALT_NO_PATH -eq '1') { $want_path = $false }
    if ($env:BASALT_PATH -eq '1') { $want_path = $true }
    if ($env:BASALT_NO_PATH -ne '1' -and $env:BASALT_PATH -ne '1') {
        if ([Console]::IsInputRedirected) {
            Write-Host '  (установка без вопросов: терминал добавлен в PATH. Не трогать PATH: $env:BASALT_NO_PATH=''1'')'
        } else {
            $ans = (Read-Host '  Добавить терминал basalt в PATH? Тогда «basalt launch» будет работать из любого терминала [Y/n]').Trim().ToLowerInvariant()
            $want_path = -not ($ans.StartsWith('n') -or $ans.StartsWith('н'))
        }
    }
    if ($want_path) {
        try { [void](Add-ToUserPath $bin) }
        catch { Write-Host "  (PATH пользователя изменить не вышло: $($_.Exception.Message). Запускайте $bin\basalt.exe напрямую или добавьте каталог в PATH сами.)" }
        $env:Path = "$env:Path;$bin"
    }
    Write-Host 'Установлено.'
    if ($want_path) {
        Write-Host '  Терминал: basalt (в новом окне терминала; например: basalt launch --plan)'
        Write-Host '  (если команда не найдётся — откройте новое окно терминала)'
    } else {
        Write-Host "  Терминал: $bin\basalt.exe launch"
        Write-Host "  (PATH не тронут. Добавить позже: `$env:BASALT_PATH='1' и повторить установку, или вручную — каталог $bin)"
    }
    Write-Host '  (рабочий стол панелью ставится отдельно: Basalt-Manager-*-Windows-Setup.exe из папки релиза)'
}
finally {
    Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
}
}