# NetPulse — ТЗ на перенос на Rust + Tauri + React

Версия документа: 1.0 (05.12.2026)
Текущая реализация (эталон функциональности): Electron + React + TypeScript, версия 1.0.3.
Репозиторий-источник: https://github.com/impuLseUZ/netpulse.uz

---

## 1. Цель

Переписать десктопное приложение NetPulse (пульс вашей сети — набор инструментов сетевой
диагностики) с Electron на **Tauri 2.x** с бэкендом на **Rust** и тем же UI-слоем на
**React + TypeScript**, сохранив весь текущий функционал и поведение, но получив:

- значительно меньший размер инсталлятора (цель: 10–25 МБ вместо ~75 МБ portable/setup);
- меньшее потребление RAM в простое (нет полноценного Chromium-процесса Node.js в main);
- более быстрый старт приложения;
- нативную сборку под **Windows, macOS и Linux** из одной кодовой базы.

Не цель на первом этапе: менять дизайн UI, добавлять новые модули, менять UX. Это чистый
технологический перенос 1:1 с тем же набором функций.

---

## 2. Текущий функционал (обязателен к переносу)

Ниже — модули по фактическому коду `src/main/services/*` и `src/renderer/pages/*`
исходного проекта. Каждый модуль переносится как отдельная фича Rust+Tauri с сохранением
логики и edge-case'ов, описанных в комментариях исходников.

| № | Модуль (страница) | Текущий файл | Суть |
|---|---|---|---|
| 1 | Network Scanner | `scanner.ts` | Ping-sweep по диапазону IP с ограничением concurrency; обогащение живых хостов reverse DNS, MAC из ARP-таблицы, вендор по OUI. Инкрементальная отдача результатов (host-by-host) и прогресса. |
| 2 | Tracer (PingPlotter) | `trace.ts`, `trace-route.ts` | Построение маршрута (traceroute) — приоритет raw ICMP с инкрементом TTL, fallback на системные `tracert`/`traceroute` с парсингом вывода. Затем непрерывный пинг каждого хопа с накоплением min/avg/max/loss/jitter и live-графиком. |
| 3 | Ping / Port Ping | `ping.ts`, `ping-probe.ts`, `portcheck.ts` | Одиночный и непрерывный ping (аналог `ping -t`). Движок ICMP: raw-сокеты в приоритете (нужны права admin), fallback на системный ping-процесс. Проверка TCP-портов через `connect()` с таймаутом и concurrency-пулом. |
| 4 | Port Scanner | `portscanner.ts` | Полноценный сканер TCP-портов на сотни/тысячи портов с инкрементальной отдачей и поддержкой отмены. Двухуровневое определение сервиса: статическая таблица известных портов + fallback. |
| 5 | DNS Lookup | `dns.ts` | DNS-запросы (A/AAAA/MX/TXT/NS/CNAME и т.д.) через системный резолвер и через кастомный DNS-сервер (`Resolver().setServers()`). Таймауты и обработка ошибок на каждый запрос. |
| 5b | SSL/TLS Inspector | `ssl.ts` | Подключение к host:port по TLS, извлечение данных сертификата (issuer, subject, validity, SAN и т.д.). Получение сертификата не блокируется недоверием (`rejectUnauthorized: false`), статус доверия показывается отдельно. |
| 5c | WHOIS | `whois.ts` | WHOIS-запрос по протоколу TCP/43, без API-ключей. |
| 5d | Subdomains Finder | `subdomains.ts`, `subdomain-wordlist.ts` | Два независимых источника поддоменов: (1) Certificate Transparency через публичный лог `crt.sh` (пассивно, по реально выпущенным сертификатам); (2) DNS-перебор по словарю частых префиксов (активный). Оба best-effort, результаты объединяются. |
| 6 | Speedtest | `speedtest.ts` | Тест скорости через Cloudflare speedtest engine. Внешний IP + провайдер в шапке — несколько источников с fallback-цепочкой: `speed.cloudflare.com/cdn-cgi/trace` → `api.ipify.org` → `ip-api.com/json`. |
| — | HTTP Inspector | `httpinspect.ts` | Произвольный HTTP-запрос (мини-Postman) + разбор ответа + проверка security-заголовков. Redirects следуются вручную (`redirect: manual` на каждом шаге) для полной видимости цепочки. |
| — | Local Ports Monitor | `localports.ts` | Аналог `netstat` с именами процессов. Снимок по запросу (не поток). Windows: `netstat -ano` + `tasklist`. macOS/Linux: `lsof -iTCP -sTCP:LISTEN / -iUDP`. Best-effort, при недоступности утилиты — пустой список без ошибки. |
| — | IP Calculator | `shared/ipcalc.ts`, `IpCalcPage.tsx` | Чистая функция расчёта подсети/маски/диапазона/broadcast — без сетевых вызовов, можно сразу перенести на чистый Rust или даже оставить логику в TS/WASM. |
| — | Password Generator/Checker | `shared/password.ts`, `PasswordPage.tsx` | Генерация и оценка сложности паролей — чистая логика, без сети. |
| 7 | Auto-update | `updater.ts` | Упрощённая схема: прямой запрос к GitHub Releases API, пользователь сам скачивает новую версию по ссылке. Никакой фоновой загрузки/установки, не требует подписи кода. |
| 8 | SSH Client | `ssh.ts` | SSH-соединения (пакет `ssh2`, чистый JS). Профили хранятся персистентно. Пароли и приватные ключи шифруются через Electron `safeStorage` (DPAPI на Windows / Keychain на macOS / libsecret на Linux). Интерактивный терминал на фронте — `xterm.js`. |
| 8.1 | SSH Keys Manager | `sshkeys.ts` | Генерация ключей (RSA/ed25519) и парсинг существующих через `ssh2.utils` (тот же пакет, что и для соединений — гарантия совместимости формата). Публичный ключ и fingerprint выводятся из приватного. Хранение — как у SSH-профилей (шифрование через `safeStorage`). |
| 8.2 | SFTP File Manager | `sftp.ts` | SFTP-подсистема поверх уже установленного SSH-соединения — отдельный канал на том же `Client`, чтобы терминал и файловый менеджер работали одновременно в рамках одного подключения. |
| — | Settings | `settings.ts`, `shared/types.ts` | Persist через `electron-store` (JSON в userData): тема (`light/dark/system`), язык интерфейса (`ru/en/uz`), лимит concurrency, таймаут проб по умолчанию, флаги автообновления. |

### Сквозные принципы, которые нужно сохранить при переносе

Эти правила явно закреплены комментариями в исходном коде — переносим их как архитектурные
инварианты, а не теряем при переписывании:

1. **Единая точка запуска внешних процессов** (`proc.ts`): только `spawn` с массивом
   аргументов, `shell: false`, обязательный таймаут. **Никакой конкатенации строк и
   интерполяции пользовательского ввода в команду** (защита от command injection).
   В Rust-эквиваленте — `std::process::Command` с аргументами как отдельными `&str`,
   никогда через `sh -c "..."`.
2. **Всегда fallback для системно-зависимых операций**: raw ICMP → системный ping/traceroute;
   нет прав на raw-сокет → не падать, а тихо переключиться. Все сетевые сервисы (SSL, WHOIS,
   поддомены, speedtest) — best-effort, при недоступности интернета/хоста возвращают частичный
   результат или понятную ошибку, а не бросают необработанное исключение.
3. **Инкрементальная отдача результатов** для долгих операций (scanner, port scanner, tracer) —
   прогресс и результаты по мере готовности, с поддержкой отмены (cancel token), а не
   «одним большим ответом в конце».
4. **Секреты (пароли SSH, приватные ключи) только в зашифрованном виде на диске.** В
   Electron-версии это `safeStorage` (DPAPI/Keychain/libsecret). В Tauri — нужен прямой
   аналог (см. раздел 4.3).
5. **Единый контракт результата** (`IpcResult<T> = { ok: true, data } | { ok: false, error }`)
   между бэкендом и фронтом — сохранить такую же дисциплину в Tauri-командах
   (`Result<T, AppError>` на стороне Rust, сериализуемый в тот же вид на фронте).
6. **i18n на три языка** (`ru/en/uz`) через `i18next`/`react-i18next` — переносится как есть,
   меняется только транспорт данных, не UI-библиотека.

---

## 3. Технологический стек новой версии

| Слой | Текущий стек | Новый стек |
|---|---|---|
| Приложение-обёртка | Electron 31 | **Tauri 2.x** |
| Бэкенд (main process) | Node.js + TypeScript | **Rust** (edition 2021+) |
| Фронтенд | React 18 + TypeScript + Vite + Tailwind | React 18 + TypeScript + Vite + Tailwind (**без изменений**) |
| IPC | Electron `ipcMain`/`ipcRenderer` + preload-bridge | Tauri `#[tauri::command]` + `invoke()`, события через `Channel`/`emit` |
| State (фронт) | zustand | zustand (без изменений) |
| i18n | i18next / react-i18next | без изменений |
| Терминал (SSH UI) | xterm.js + @xterm/addon-fit, addon-web-links | без изменений (это чисто фронтовая либа) |
| Графики (Tracer) | recharts | без изменений |
| Сборка/дистрибуция | electron-builder → GitHub Releases | **tauri-bundler** (встроен в Tauri CLI) → GitHub Releases |
| Автообновление | кастомный (прямой GitHub Releases API) | тот же подход, либо `tauri-plugin-updater` (опционально) |

### 3.1 Замена нативных/npm-зависимостей на Rust-крейты

| Было (npm) | Станет (crates.io) | Комментарий |
|---|---|---|
| `ssh2` (SSH/SFTP) | **`russh`** + **`russh-sftp`** (или `ssh2` crate — биндинг к libssh2, но тянет нативную C-либу и сложнее кросс-компилировать под macOS из Windows) | `russh` — чистый Rust async (tokio), проще собирать для всех трёх платформ без системных зависимостей. Рекомендуемый выбор. |
| `node:net`, `node:dns`, `node:tls` | **`tokio`** (`tokio::net`), **`trust-dns-resolver`** / **`hickory-resolver`**, **`rustls`** / `tokio-native-tls` | Асинхронный рантайм на базе tokio как основа всего бэкенда. |
| `node-ping` / raw-сокеты (`net-ping`) | **`surge-ping`** (чистый Rust, raw ICMP через `socket2`) | Требует тех же прав (CAP_NET_RAW на Linux, admin/root или ICMP-сокет-привилегия на остальных ОС) — сохранить ту же fallback-логику на системный `ping`-процесс через `Command`. |
| системный `ping`/`tracert`/`traceroute` (fallback) | `std::process::Command` + парсер вывода (порт текущих `ping-parse.ts`/`trace-parse.ts` на Rust) | Платформенные адаптеры (`adapters/platform.ts` → Rust-модуль с `#[cfg(target_os = "...")]`). |
| `whois` (npm) | свой TCP/43-клиент на **`tokio::net::TcpStream`** (протокол тривиален — запрос строки, чтение до EOF) | Не требует отдельного крейта, можно написать за ~50 строк. |
| `@cloudflare/speedtest` | HTTP-клиент **`reqwest`** к тем же эндпоинтам (`speed.cloudflare.com`, download/upload测 blobs) + собственный расчёт throughput | Логика теста скорости переносится вручную, протокол Cloudflare speedtest публично документирован. |
| `electron-store` | **`tauri-plugin-store`** или просто сериализация в JSON через `serde_json` + путь из `tauri::api::path::app_data_dir` | Простой персист настроек и профилей. |
| Electron `safeStorage` | **`keyring`** crate (обёртка над DPAPI/Keychain/libsecret — тот же набор бэкендов, что был неявно у Electron) | Прямой эквивалент текущего шифрования секретов. |
| `node:child_process.spawn` (`proc.ts`) | **`tokio::process::Command`** | Сохранить правило: аргументы только массивом, без shell. |
| `node:tls` (SSL-инспектор) | **`rustls`** + **`x509-parser`** (или `tokio-native-tls`, если нужнее системное доверие) | Нужно не бросать на insecure-сертификатах — читать цепочку, статус доверия отдельно, как сейчас. |
| `xterm.js` PTY-мост | бэкенд отдаёт байтовый поток SSH-сессии через Tauri `Channel`, фронт пишет его в существующий `xterm.js` без изменений | Протокол моста — наш собственный, переносим 1:1 по смыслу (shell-канал ssh2 → shell-канал russh). |
| `electron-builder` (сборка) | **Tauri CLI** (`cargo tauri build`) | Конфиг — `tauri.conf.json` вместо `electron-builder.yml`; тот же GitHub Releases publish через `gh release` или CI. |

### 3.2 Структура нового проекта (ориентир)

```
netpulse-tauri/
├─ src/                     # React-фронт (переносится почти без изменений)
│  ├─ pages/                # 1:1 с текущими *Page.tsx
│  ├─ i18n/
│  ├─ store/                # zustand
│  └─ shared/               # типы + чистая логика (ipcalc, password) — можно оставить в TS
├─ src-tauri/
│  ├─ src/
│  │  ├─ main.rs
│  │  ├─ commands/          # #[tauri::command] по одному модулю на файл — зеркало services/*
│  │  │  ├─ scanner.rs
│  │  │  ├─ tracer.rs
│  │  │  ├─ ping.rs
│  │  │  ├─ portscanner.rs
│  │  │  ├─ dns.rs
│  │  │  ├─ ssl.rs
│  │  │  ├─ whois.rs
│  │  │  ├─ subdomains.rs
│  │  │  ├─ speedtest.rs
│  │  │  ├─ httpinspect.rs
│  │  │  ├─ localports.rs
│  │  │  ├─ ssh.rs
│  │  │  ├─ sshkeys.rs
│  │  │  ├─ sftp.rs
│  │  │  ├─ settings.rs
│  │  │  └─ updater.rs
│  │  ├─ adapters/          # платформенные различия (cfg target_os), парсеры вывода
│  │  ├─ proc.rs            # единая обёртка над Command (принцип №1 из раздела 2)
│  │  └─ error.rs           # AppError + сериализация в IpcResult-совместимый вид
│  ├─ Cargo.toml
│  └─ tauri.conf.json
└─ package.json
```

---

## 4. Требования к macOS

**Да, Rust/Tauri полноценно поддерживает macOS** — это один из трёх официальных таргетов
Tauri наравне с Windows и Linux. Важные нюансы:

### 4.1 Сборка под macOS — нужен реальный Mac или CI с macOS-раннером

Кросс-компиляция `.app`/`.dmg` для macOS **с Windows-машины напрямую не работает**
(Apple не даёт официальный кросс-тулчейн под Windows, а подпись кода и notarization требуют
инструментов Apple, которые есть только на macOS). Практические варианты:

- **GitHub Actions с `macos-latest` раннером** — самый простой путь: CI собирает все три
  платформы параллельно (`windows-latest`, `macos-latest`, `ubuntu-latest`) и публикует всё
  в один GitHub Release. Это стандартный паттерн для Tauri-проектов (`tauri-apps/tauri-action`).
- Физический/виртуальный Mac (или облачный, например MacStadium/Orka) — если нужна локальная
  отладка платформенно-специфичного кода (например, `keyring` на Keychain, `lsof` для
  localports).
- Без подписи кода (Apple Developer ID, $99/год) собранный `.app` на чужих Mac будет помечен
  Gatekeeper как «от неизвестного разработчика» — пользователю придётся явно разрешить запуск
  (System Settings → Privacy & Security). Для публичного распространения рекомендуется
  оформить подпись + notarization, но на первом этапе можно жить без неё, как сейчас без
  подписи живёт Windows-версия.

### 4.2 Платформенные различия, которые реально написать по-разному под macOS

- `localports.ts` → `lsof -iTCP -sTCP:LISTEN / -iUDP` уже используется для macOS/Linux в
  текущем коде — переносится как есть в Rust (`Command::new("lsof")...`).
  Windows-ветка остаётся на `netstat -ano` + `tasklist`.
- `ping`/`traceroute` fallback — аргументы `ping`/`traceroute` отличаются по флагам между
  Windows (`ping -n`, `tracert`) и macOS/Linux (`ping -c`, `traceroute`) — в текущем
  `adapters/platform.ts` это уже разделено, переносится как `#[cfg(target_os = "macos")]`
  и т.д.
- Raw ICMP (`surge-ping`) на macOS требует либо root, либо приложение должно быть собрано с
  соответствующим entitlement (как и на Windows требуется admin) — в обоих случаях уже
  заложен fallback на системный ping, этот принцип просто переносится.
- Хранение секретов: `keyring` crate на macOS работает через Keychain Services — прямой
  аналог того, что Electron `safeStorage` уже делал.

### 4.3 Итог по macOS

Технологически перенос на Rust/Tauri не просто совместим с macOS, а даже выигрывает по
сравнению с текущим Electron-приложением: сейчас отдельная macOS-сборка в
`electron-builder.yml` уже объявлена (`target: dmg`), но судя по `dist/` в репозитории ни
разу не собиралась и не тестировалась. Для реального релиза под macOS нужен CI-пайплайн
(GitHub Actions) — он де-факто обязателен независимо от выбора Electron или Tauri, просто
с Tauri результат будет компактнее и быстрее.

---

## 5. Этапы миграции (рекомендуемый порядок)

1. **Каркас.** `cargo create-tauri-app` + перенос React-фронта как есть (компоненты, роуты,
   stores, i18n, Tailwind-конфиг) — на этом шаге фронт работает на mock-данных/заглушках
   команд, чтобы сразу видеть UI.
2. **Низкорисковые модули без сети и без секретов:** IP Calculator, Password Generator —
   чистая логика, подходящая и для быстрой проверки, что мост `invoke()` ↔ Rust работает.
3. **Сетевые read-only модули:** DNS Lookup, SSL Inspector, WHOIS, HTTP Inspector, Subdomains
   Finder, Speedtest — каждый независим, нет shared-состояния, можно параллелить между
   разработчиками/чатами.
4. **Процесс-зависимые модули:** Ping/Port Ping, Port Scanner, Network Scanner, Tracer,
   Local Ports Monitor — требуют Rust-обёртки над `Command` (принцип №1) и инкрементальной
   отдачи через Tauri `Channel`/события.
5. **Стейтфул/секьюрити-критичные модули:** SSH Client, SSH Keys Manager, SFTP — самые
   трудоёмкие (async-соединение, шифрование секретов через `keyring`, PTY-мост к xterm.js).
   Делать последними и тщательнее всего тестировать (включая кросс-платформенность хранения
   секретов).
6. **Settings + Auto-update** — простые, но завязаны на путь `app_data_dir` конкретной ОС,
   проверить миграцию данных из старой Electron-версии не требуется (новое приложение — новый
   `userData`/`appDataDir`, пользователи начинают с чистых настроек, если явно не указано
   иное).
7. **CI/CD.** GitHub Actions matrix (windows-latest / macos-latest / ubuntu-latest) →
   `tauri-action` → сборка + публикация в GitHub Releases под тем же тегом `vX.Y.Z`.

---

## 6. Критерии приёмки

- Все модули из таблицы в разделе 2 присутствуют и ведут себя эквивалентно (тот же happy path
  и те же edge cases — таймауты, отсутствие прав на raw-сокеты, недоступность хоста).
- Секреты (пароли/ключи SSH) не хранятся и не логируются в открытом виде ни на одном этапе.
- Все вызовы внешних процессов — только через `Command` с аргументами-массивом, без
  конкатенации строк (проверяется code review / `security-review`).
- Сборка проходит на Windows, macOS и Linux через единый CI-пайплайн, бинарники публикуются
  в GitHub Releases того же репозитория.
- Размер инсталлятора Windows заметно меньше текущего (ориентир: < 30 МБ против ~75 МБ).

---

## 7. Явно вне рамок этого переноса

- Любой новый функционал, которого не было в Electron-версии 1.0.3.
- Изменение визуального дизайна/UX сверх того, что неизбежно вытекает из смены транспортного
  слоя (например, замена `ipcMain.handle` на `#[tauri::command]` не видна пользователю).
- Миграция пользовательских данных/настроек со старой Electron-версии — если это понадобится
  отдельно, должно обсуждаться как самостоятельная задача.
