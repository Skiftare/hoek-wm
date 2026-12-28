# Hoek: локальный TEST CANDIDATE для Windows VM

Это отдельный **ручной лабораторный путь**, не выпуск, не установщик и не
portable-дистрибутив. Цель: получить конкретные EXE из проверенного коммита,
передать точные хеши на независимую проверку и после отдельного допуска
проверить нативный тайлинг. Не требуется ждать стабильного релиза.

Ничего не меняется в [source-only запретах](INTEGRATION_GATES_0_3.md):
Setup, ZIP, NSIS, установочный smoke, updater install и публикация остаются
заблокированы. Обычный CI не выгружает бинарники. Эта инструкция не объявляет
безопасным старый образ с Wacatac и не заменяет проверку точных байтов.
Не скачивайте старые релизы и не используйте рабочий ПК/ноутбук для теста.

## 1. Собрать локально, но НЕ запускать

Используйте одноразовую Windows 10/11 x64 VM с чистой отдельной локальной
учётной записью, обычным рабочим столом и snapshot до установки инструментов.
Никаких настоящих документов, аккаунтов или токенов. Установите доверенным
обычным способом Git, Python 3, Rust (MSVC), MSVC Build Tools и Windows SDK.
Defender должен быть активен, обновлён и работать при штатной политике без
относящихся к тесту исключений. Не изменяйте политику исполнения.

До выполнения Cargo, который исполняет build scripts и proc macros,
проверьте выбранный источник, Cargo.lock, происхождение зависимостей
(включая закреплённый winvd) и инструментов. См. [DEPENDENCIES.md](DEPENDENCIES.md).
Если происхождение или среда неоднозначны, сборку не начинайте. Пример
закрепляет известный checkpoint 0.5.4; для другого кандидата заранее
выберите его точный полный SHA и проверенный toolchain.

```powershell
$ErrorActionPreference = 'Stop'
$commit = 'daa9a7e876f24fb6a0779855203d632fc7c814cf'
$toolchain = '1.100.1-x86_64-pc-windows-msvc'
$target = 'x86_64-pc-windows-msvc'
$repo = Join-Path (Get-Location) "hoek-source-$($commit.Substring(0,12))"
$evidence = "$repo-evidence"
if ((Test-Path -LiteralPath $repo) -or (Test-Path -LiteralPath $evidence)) {
    throw 'Use an empty local lab location'
}
git clone --no-checkout https://github.com/Skiftare/hoek-wm.git $repo
if ($LASTEXITCODE -ne 0) { throw 'git clone failed' }
Set-Location $repo
git checkout --detach $commit
if ($LASTEXITCODE -ne 0) { throw 'checkout failed' }
if ((git rev-parse HEAD).Trim() -ne $commit -or @(git status --porcelain).Count -ne 0) {
    throw 'Source identity mismatch or modified worktree'
}

# Separate trusted toolchain setup before compiling; no release secrets.
# If missing, install via official rustup: rustup toolchain install $toolchain --profile minimal
rustc "+$toolchain" -vV
if ($LASTEXITCODE -ne 0) { throw 'Required Rust toolchain is unavailable' }
python scripts/check-source-only.py
if ($LASTEXITCODE -ne 0) { throw 'Source-only gate verification failed' }

New-Item -ItemType Directory -Path $evidence | Out-Null
"UNREVIEWED - NOT FOR EXECUTION; $commit" | Set-Content "$evidence/status.txt"
git rev-parse HEAD | Set-Content "$evidence/source-commit.txt"
(Get-FileHash -LiteralPath 'Cargo.lock' -Algorithm SHA256).Hash |
    Set-Content "$evidence/Cargo.lock.sha256.txt"
rustc "+$toolchain" -vV | Out-File "$evidence/rustc.txt"
cargo "+$toolchain" --version | Out-File "$evidence/cargo.txt"

# Local raw build only. No package scripts, no activation, no CI upload.
$build = Join-Path $repo 'target'
cargo "+$toolchain" build --workspace --locked --release --bins --target $target --target-dir $build
if ($LASTEXITCODE -ne 0) { throw 'Build failed; no candidate' }
if (@(git status --porcelain).Count -ne 0) { throw 'Worktree changed during build' }

$out = Join-Path $build "$target/release"
$expected = @('hoek-launcher.exe','hoek-panel.exe','hoek-session.exe',
    'hoek-update.exe','hoek-wm.exe')
$exes = @(Get-ChildItem -LiteralPath $out -File -Filter '*.exe' | Sort-Object Name)
if ($exes.Count -ne $expected.Count -or
    @(Compare-Object $expected @($exes | ForEach-Object Name)).Count -ne 0) {
    throw 'Unexpected executable inventory'
}
$exes | ForEach-Object {
    [PSCustomObject]@{
        Name = $_.Name
        Bytes = $_.Length
        SHA256 = (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash
    }
} | Export-Csv "$evidence/payload.csv" -NoTypeInformation
Get-Content "$evidence/payload.csv"
```

Команда компиляции не запускает Hoek. Пять EXE находятся рядом в Cargo
`target/x86_64-pc-windows-msvc/release` (не переносите их в Program Files).
Не копируйте состав `dist` старых релизов. Сохраните журнал компиляции вместе с
CSV, зафиксируйте MSVC/SDK и точный Windows build/UBR. Если в выходе
обнаружены неожиданные исполняемые файлы, DLL или другие runtime-компоненты,
не запускать до полного выяснения и проверки всего используемого состава.
Первый тест использует `wallpaper = "keep"`, поэтому не требует копирования
пакетных обоев или ресурсов. Публиковать файлы или архив запрещено.

## 2. Независимый допуск именно этих байтов к VM-тесту

В отдельной доверенной тестовой VM (не на машине пользователя и не у hosted
runner со сниженной защитой) независимый проверяющий должен установить
происхождение всех пяти EXE и дополнительных runtime-файлов, сверить точные
SHA-256 из CSV с фактическими байтами и выполнить проверку Defender каждого
файла. Не восстанавливайте заблокированные файлы и не добавляйте исключения.
Проверенные файлы не пересобирайте и не изменяйте; любая смена байтов требует
нового допуска. Перед запуском заново сверяйте всю ведомость.

Состояние защиты можно прочитать, не меняя настройки:

```powershell
Get-MpComputerStatus | Select-Object AMServiceEnabled, AntivirusEnabled,
    RealTimeProtectionEnabled, AntivirusSignatureVersion, AntivirusSignatureLastUpdated
```

Эта команда не проверяет исключения и не заменяет фактическое сканирование.
В отдельном лабораторном отчёте запишите:

- полный commit, SHA-256 Cargo.lock, версии Rust/Cargo/MSVC/SDK, результат
  проверки зависимостей, ссылку на source CI/локальный build log;
- inventory всех загружаемых EXE/DLL и их SHA-256, статус подписи каждого
  (неподписанный файл сам по себе не имеет доверия);
- VM/snapshot, Windows edition/build/UBR, обычный unelevated account,
  активные защиты, дату и версию баз Defender, отсутствие относящихся
  к кандидату исключений, результат сканирования каждого файла;
- независимый reviewer и датированное заключение **с прямым допуском ровно
  этого source-built кандидата к одноразовому VM-тесту**, учитывающее
  предыдущий инцидент. Неразрешённая детекция, неопределённое происхождение,
  неподтверждённая защита или отсутствие такого допуска = BLOCKED.

Один лишь CSV не доказывает безопасность. Не выдавайте этот лист за
`qa-preflight.ps1`: существующий preflight требует независимо проверенную
пару Setup/ZIP и относится к будущей проверке пакета. Не создавайте фальшивую
пару, не записывайте эти SHA в `HOEK_REVIEWED_SHA256` и не ослабляйте preflight.
Этот отдельный локальный отчёт — evidence только для ручной проверки
исходной сборки; упаковка, обслуживание и выпуск остаются NOT RUN/BLOCKED.

## 3. После допуска: первый ручной запуск на чистой VM

Только после пункта 2 и явного разрешения оператора для этой VM.
Используйте обычный неадминистративный сеанс на поддерживаемом native
desktop build согласно [NATIVE_DESKTOPS.md](NATIVE_DESKTOPS.md).
Начните со Stock-профиля, штатной панели и обоев. Откройте только тестовые
окна A/B из [DAILY_DRIVER_ACCEPTANCE.md](DAILY_DRIVER_ACCEPTANCE.md).
Никакого автозапуска. Создайте новый локальный файл конфигурации в
лабораторном каталоге (не настоящий пользовательский config):

```powershell
$cfg = Join-Path $evidence 'vm-smoke.toml'
if (Test-Path -LiteralPath $cfg) { throw 'Config already exists' }
@'
[hotkeys]
profile = "stock"
[layout]
prevent_minimize = false
[panel]
enabled = false
[desktop]
workspace_backend = "native"
replace_taskbar = false
wallpaper = "keep"
[terminal]
suggest_install = false
'@ | Set-Content -LiteralPath $cfg -Encoding Ascii
```

В PowerShell на этой VM, где `$out` — проверенный каталог Cargo выше,
а `$cfg` — абсолютный путь к этому новому TOML, отдельно выполните:

```powershell
& (Join-Path $out 'hoek-session.exe') --config $cfg
# После ручного теста:
& (Join-Path $out 'hoek-session.exe') --deactivate
```

Сначала проверьте реальную смену рабочих столов, фокус, видимость и возврат
положений окон по DD1/DD4. Если preflight приложения сообщает о занятом,
неизвестном или инициализированном maintenance state, либо неподдерживаемом
native desktop, это BLOCKED: не удаляйте записи, не обходите проверку, не
перезапускайте с другими флагами. При pending recovery используйте
`--recover` из того же проверенного каталога только после обычной
деактивации и по документированной процедуре; при сомнениях оставьте
журнал и остановите эксперимент. Проверяйте реальные постусловия, а не
только exit code. Зафиксируйте PASS/FAIL/BLOCKED/NOT RUN по каждому сценарию.

После первого безопасного результата отдельно проверьте хаб
`hoek-launcher.exe --hub` в той же изолированной VM; само открытие хаба
не активирует Hoek. Для панели, дополнительных мониторов, альтернативного
профиля и замены taskbar нужны отдельные контрольные сценарии и
допуск согласно [DAILY_DRIVER_ACCEPTANCE.md](DAILY_DRIVER_ACCEPTANCE.md),
а не автоматическое включение. Даже успешный тест не сертифицирует
установку, обновление, uninstall или использование на рабочем компьютере.
