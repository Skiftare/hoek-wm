# Релизы и обновления

Скачай **Hoek-Setup.exe** из Releases этого репозитория, либо распакуй **hoek-windows-x64.zip**. Установщик работает от пользователя, по умолчанию в %LOCALAPPDATA%\Programs\Hoek; создаёт ярлыки в своём меню «Пуск». Автостарт выключен, пока пользователь сам не поставит галочку. Удаление сохраняет пользовательский config.toml и update.conf. Обновление просит штатно закрыть только ранее установленный экземпляр и не убивает процессы по имени.

**Проверка обновлений:** «Пуск → Hoek → Update Hoek». Без доверенного ключа или подписанного стабильного релиза используй ручную загрузку. Из терминала `hoek-update.exe check` только проверяет, `hoek-update.exe install` спрашивает разрешение и запускает проверенный Setup. Фоновой службы нет. При первой подписанной установке создаётся %LOCALAPPDATA%\Hoek\update.conf; существующий файл не заменяется. В portable-сборках с ключом можно скопировать доверенный update.example.conf в этот путь вручную. Не бери ключ подтверждения из самого загружаемого манифеста.

Пока repo private, клиент использует read-only токен с Contents: read, ограниченный этим repo. Windows Credential Manager → Generic Credential → `Hoek/github/Skiftare/hoek-wm` (токен в поле пароля); альтернатива — переменная процесса HOEK_GITHUB_TOKEN. Не посылай токен в чат, не вписывай в config.toml. После перевода проекта в public токен не нужен. Updater ищет **latest stable release**, не draft/alpha. Подпись манифеста не равна подписи Authenticode; у Test Setup SmartScreen может показать неизвестного издателя.

## Выпуск

Повысь версию всех пакетов и workspace, защити main и release/* правилами ревью. Триггер: тег vX.Y.Z, ветка release/vX.Y.Z или ручной запуск на этой ветке/теге. Для раннего приватного выпуска — release/vX.Y.Z-alpha.1. GitHub Actions отдельно тестирует и собирает без секрета публикации, а затем создаёт draft с файлами и меняет его статус. Уже опубликованные релизы не перезаписываются. Видимость repo не меняется. При недоступном Actions можно собрать тем же scripts/package-windows.ps1 и загрузить артефакты вручную.

Настрой защищённый GitHub Environment `hoek-release`, ограничь его доверенными release-ветками/тегами и при необходимости требуй ручного одобрения. Только publish job получает секрет этого окружения. Перед первым подписанным стабильным выпуском сопровождающий создаёт Ed25519-ключ **локально, вне проекта**. Пример для Bash, OpenSSL 3, Python 3, GitHub CLI:
```bash
umask 077
mkdir -p "$HOME/.local/share/hoek-release-keys"
KEY="$HOME/.local/share/hoek-release-keys/ed25519-v1.pem"
test ! -e "$KEY" || { echo "Refusing to overwrite an existing signing key"; exit 1; }
openssl genpkey -algorithm ED25519 -out "$KEY"
PUB=$(openssl pkey -in "$KEY" -pubout -outform DER | python3 -c 'import sys; d=sys.stdin.buffer.read(); assert len(d)==44 and d[:12].hex()=="302a300506032b6570032100"; print(d[-32:].hex())')
gh variable set HOEK_UPDATE_PUBLIC_KEY_HEX --repo Skiftare/hoek-wm --body "$PUB"
openssl base64 -A -in "$KEY" | gh secret set HOEK_UPDATE_SIGNING_KEY_B64 --env hoek-release --repo Skiftare/hoek-wm
```
Храни резервную зашифрованную копию. Не публикуй PEM, base64 и gh-токены. В installer попадает только открытый ключ. При ротации/отзыве доверенный ключ меняется отдельным доверенным способом. Если обе настройки отсутствуют — ручной релиз без feed; частичная настройка для стабильной версии блокирует публикацию. Pre-release не является каналом автоматических обновлений.
