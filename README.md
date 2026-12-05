# NetPulse — Tauri + Rust

Пульс вашей сети: набор инструментов сетевой диагностики (сканер сети, трассировка,
ping/порты, сканер портов, DNS/SSL/WHOIS, поддомены, speedtest, HTTP-инспектор,
локальные порты, IP-калькулятор, генератор паролей, SSH/SFTP-клиент, менеджер ключей).

Это перенос Electron-версии 1.0.3 на **Tauri 2 + Rust** с тем же React-интерфейсом.
ТЗ переноса — [docs/RUST_TAURI_SPEC.md](docs/RUST_TAURI_SPEC.md).

## Устройство

```
src/                React + TypeScript + Vite + Tailwind (интерфейс 1:1 с Electron-версией)
  bridge/netpulse.ts  window.netpulse.* поверх Tauri invoke/listen (замена preload)
  shared/             типы контракта фронт ↔ бэкенд, чистая логика (ipcalc, password)
src-tauri/src/
  commands/           #[tauri::command] — по модулю на домен (dns, ssh, scanner, …)
  adapters/           платформенные различия, парсеры вывода ping/tracert/arp
  proc.rs             единственное место запуска внешних процессов (аргументы массивом, без shell)
  icmp.rs             ICMP: собственные сокеты (surge-ping) → fallback на системный ping
  secrets.rs          шифрование SSH-секретов (мастер-ключ в системном хранилище ОС)
```

Контракт: команды `<домен>_<метод>` принимают `{ query }`, ошибки — `{ code, message }`,
мост превращает всё в прежний `IpcResult<T>`. Долгие операции шлют события
(`scanner:host`, `tracer:route`, `ssh:data`, …) с теми же именами, что были у IPC-каналов.

## Разработка

Нужны: Rust (stable, ≥ 1.88), Node.js 22+, и системные зависимости Tauri:

- **Windows:** WebView2 (есть в Windows 10/11) и «Build Tools for Visual Studio» (C++).
- **macOS:** Xcode Command Line Tools (`xcode-select --install`).
- **Linux (Debian/Ubuntu):**
  `sudo apt install libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev patchelf`

```bash
npm install
npm run tauri:dev      # приложение с горячей перезагрузкой фронта
```

## Тесты

```bash
npm run typecheck                         # TypeScript
cd src-tauri
cargo clippy --all-targets -- -D warnings
cargo test                                # офлайн: юнит-тесты, IPC через mock-runtime, SSH/SFTP против встроенного сервера
cargo test -- --ignored --nocapture       # живые сетевые проверки (нужен интернет: google.com, badssl.com, test.rebex.net, GitHub API)
```

Тесты пишут файлы только в `src-tauri/target/test-tmp` и не трогают системное
хранилище секретов.

## Релиз

Сборку и публикацию делает GitHub Actions ([.github/workflows/release.yml](.github/workflows/release.yml)):

1. Поднять версию **одинаково** в `package.json` и `src-tauri/Cargo.toml`
   (версию приложения Tauri берёт из `package.json`), закоммитить.
2. Создать и отправить тег: `git tag v2.0.0 && git push origin v2.0.0`.
3. CI проверит совпадение тега с версией, соберёт Windows (NSIS), macOS (dmg для
   Apple Silicon и Intel), Linux (AppImage, deb) и создаст **черновик** релиза.
4. Проверить файлы и нажать «Publish release» — только после этого релиз увидит
   проверка обновлений в приложении.

Сборки не подписаны (как и у Electron-версии): Windows SmartScreen и macOS Gatekeeper
покажут предупреждение. На macOS: правый клик по приложению → «Открыть», либо
«Системные настройки → Конфиденциальность и безопасность → Всё равно открыть».

Локально без публикации: `npm run tauri:build` (на Windows при первой сборке Tauri
скачивает NSIS в `%LOCALAPPDATA%\tauri`) или `npx tauri build --no-bundle` — только `.exe`.

## Платформенные особенности

- **ICMP (сканер, трассировка):** собственные ICMP-сокеты, если ОС их даёт
  (Windows — сырые сокеты, macOS — непривилегированный ICMP, Linux — при разрешённом
  `net.ipv4.ping_group_range`); иначе — системные `ping`/`traceroute` (на Linux
  должен быть установлен пакет `traceroute`). Метод виден в прогрессе сканера.
- **SSH-секреты** хранятся зашифрованными; мастер-ключ — в Credential Manager / Keychain /
  Secret Service. На Linux без Secret Service (gnome-keyring, KWallet) сохранить пароль
  нельзя — его спросят при подключении. Открытым текстом секреты на диск не пишутся.
- **Ключи SSH-серверов** проверяются по схеме «доверие при первом подключении»;
  смена ключа сервера блокирует вход с предупреждением о возможной подмене.
- **Данные приложения** (`settings.json`, `ssh-profiles.json`, `ssh-keys.json`,
  `ssh-known-hosts.json`) — в каталоге данных `com.netpulse.desktop`
  (Windows: `%APPDATA%\com.netpulse.desktop`). Настройки Electron-версии не переносятся.
