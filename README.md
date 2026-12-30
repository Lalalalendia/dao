# DAO — Путь земледельца

Автономная браузерная игра о земледелии, культивации и экономике единого мира. Не зависит от TOR. Игровая валюта не связана с PC и реальными деньгами.

## DAO-FOUNDATION-01 (0.2.0-dev)
Rust workspace, PostgreSQL, серверные часы, каталог стартового баланса, атомарное создание одного хозяйства на идентичность, HTTP health/readiness, CI. Основные игровые механики реализованы на сервере. Баланс и многопользовательский режим требуют человеческого плейтеста; это ещё не публичный релиз.

## Локальный запуск
Требуются Rust stable и PostgreSQL 16. Создайте **отдельную тестовую БД** dao_dev и пользователя, имеющего право создавать схему. Не используйте БД TOR.

```sh
export DAO_DATABASE_URL='postgresql://dao:LOCAL_PASSWORD@127.0.0.1:5432/dao_dev'
export DAO_DEV_TOKEN="$(openssl rand -hex 32)"
cargo run -p dao-web
```

Сервер слушает только 127.0.0.1:8080 (DAO_PORT изменяет порт). При старте применяются миграции. Режим development-only; один локальный персонаж по умолчанию или явный локальный список участников. Не проксировать наружу, не использовать токен как настоящую авторизацию. Без одного из двух явно заданных режимов авторизации и URL БД сервер не запускается.

```sh
curl -fsS http://127.0.0.1:8080/healthz
curl -fsS http://127.0.0.1:8080/readyz
curl -fsS http://127.0.0.1:8080/api/v1/rules
curl -fsS -X POST -H "Authorization: Bearer $DAO_DEV_TOKEN" http://127.0.0.1:8080/api/v1/character
curl -fsS -H "Authorization: Bearer $DAO_DEV_TOKEN" http://127.0.0.1:8080/api/v1/character
```

## Локальный многопользовательский плейтест

### Готовая Windows x64 сборка (без компиляции)

Workflow [DAO Windows Pilot](https://github.com/Lalalalendia/dao/actions/workflows/windows-pilot.yml) собирает тестовый пакет из точного SHA. После успешного прогона скачайте артефакт `dao-windows-x64-<SHA>`, распакуйте целиком и выполните `dao-pilot.cmd init --players 3`, затем `dao-pilot.cmd run`. Нужны Docker Desktop и Python 3, но не Rust. Постоянное состояние хранится в `%LOCALAPPDATA%\\DAO\\pilot` вне архива, отдельно от ручного запуска из исходников. См. [инструкцию](docs/windows-pilot.md). Артефакты временные (14 дней), не публичные релизы. Windows CI проверяет нативный запуск без конфигурации, хеши и команды справки; полный Docker-пилот проверяется отдельно на Linux.

### Автоматический локальный запуск (Docker + Rust + Python 3)

На компьютере с локальным Docker (в Windows — Docker Desktop с Linux containers), Rust stable и Python 3, из корня репозитория:

```sh
python scripts/local_pilot.py init --players 3
python scripts/local_pilot.py run
```

Команда `init` выполняется только один раз. Она создаёт отдельный контейнер PostgreSQL 16, именованный постоянный том и закрытые файлы в `.dao-pilot/` (исключены из Git). По умолчанию порты 55432 для БД и 8080 для игры; при занятых портах выберите другие через `init --db-port 55433 --web-port 8085` до создания мира. Оба порта доступны только на 127.0.0.1. Укажите индивидуальные токены из `.dao-pilot/roster.txt` участникам лично; не публикуйте весь файл. На Windows храните каталог в закрытом профиле пользователя (скрипт не настраивает NTFS ACL). Не дублируйте авторизованные вкладки.

`run` собирает release-бинарник, запускает существующую БД и сервер, включает NPC и катастрофы. После строки PILOT_READY откройте указанный URL. Ctrl+C останавливает сервер, но сохраняет БД и состояние. Повторный запуск — только `run`. Когда сервер остановлен:

```sh
python scripts/local_pilot.py status
python scripts/local_pilot.py stop-db
```

Launcher не удаляет контейнеры, тома, токены или мир, не принимает внешнюю строку подключения и не использует настройки DAO из окружения. При ошибке init не удаляйте автоматически частично созданный каталог или ресурсы. Если остался running.lock после аварийного завершения, сначала проверьте, что предыдущий launcher и его web-процесс действительно завершены. Не используйте удалённый Docker daemon и не публикуйте порты. Тест CI проверяет Linux; запуск на конкретной Windows-машине ещё не проверен. Именованный том — постоянное хранилище, не резервная копия.

### Ручной вариант

Отдельная БД `dao_local_playtest`, только loopback. Вместо `DAO_DEV_TOKEN` задайте путь к закрытому файлу участников: одна строка — стабильный ID и независимый случайный токен. Например, на Linux:

```sh
umask 077
python3 -c 'import secrets; print("alice", secrets.token_hex(32)); print("bob", secrets.token_hex(32))' > roster.txt
chmod 600 roster.txt
unset DAO_DEV_TOKEN
export DAO_DEV_ROSTER_FILE="$PWD/roster.txt"
export DAO_DATABASE_URL='postgresql://dao:LOCAL_PASSWORD@127.0.0.1:5432/dao_local_playtest'
export DAO_NPC_ENABLED=1
export DAO_DISASTER_ENABLED=1
cargo run -p dao-web
```

Создайте тестовую БД заранее. Откройте http://127.0.0.1:8080/ и войдите по своему токену или явно создайте хозяйство. После успешной проверки токен хранится в sessionStorage этой вкладки, а игровые разделы открываются без повторного ввода. «Выйти из вкладки» удаляет локальный сеанс; серверный токен при этом не отзывается. Для разных участников используйте независимые профили браузера, не дублируйте авторизованные вкладки. Прямой ручной ввод в отдельных разделах сохранён. План первого реального пилота: [человеческий плейтест](docs/human-playtest.md). Два режима авторизации взаимоисключающие. Не передавайте файл токенов в Git, логи или общий чат. До 986 записей; это предел списка, не гарантия допуска при исчерпанном резерве. Изменение токена при сохранении ID и перезапуске сохраняет персонажа; удаление записи отзывает доступ, но не удаляет игровое состояние. Не публикуйте этот сервер в интернете и не используйте БД TOR. Реальная внешняя авторизация и доступ удалённых участников — отдельный этап.

## Проверки
```sh
cargo test --workspace
cargo run -p dao-simulation
# Только выделенная тестовая БД (не рабочая!)
DAO_TEST_DATABASE_URL=postgresql://dao:LOCAL_PASSWORD@127.0.0.1:5432/dao_test cargo test -p dao-storage --test postgres -- --ignored
```

См. [архитектуру](docs/architecture.md), [план](docs/roadmap.md), [контракт HTTP](docs/api.md), [наследие симуляций](research/README.md).

## Farm (FARM-01 candidate)
Open http://127.0.0.1:8080/farm and enter the local development token. The server persists four plots, planting/harvest/clear commands, daily labor and usable stock. Harvest waits for real elapsed time; the browser countdown is informational. Use only a disposable database for integration tests.

## Warehouse (STORAGE-01 candidate)
Open http://127.0.0.1:8080/storage. Inspect individual batches, create seeds from fresh produce, dispose of expired items and inspect the movement journal. Use a disposable dao_test database for the ignored PostgreSQL integration tests. Old stock is migrated as opening balances, not fabricated historical movements.

## Autonomous NPC world (NPC-01 candidate)
On a disposable local DAO world, set `DAO_NPC_ENABLED=1` before starting dao-web. Bootstrap creates 14 characters once, using 1,400 stones from the existing starter reserve and normal starter inventory grants. Two per region; seven farmers, two miners, one woodcutter, two alchemists, two tool makers. Browse /npc and /market. The worker attempts up to fourteen due NPC turns every 30 seconds, interleaved with market and land maintenance and subject to a soft 12-second sweep budget; each agent is scheduled six hours after its last committed turn. No offline fast-forward. Stop the worker by removing the flag and restarting; existing NPCs, stock and orders remain. No public NPC command endpoint. Leave disabled for the isolated pre-NPC CI fixtures.

## Cultivation and professions
Open /cultivation with the local token. Choose a primary profession, train with food (optionally a pill), break through at XP thresholds, and use specialist recipes. Secondary batches unlock at stage 1. Cultivation is voluntary; normal farm access is unchanged. Current regional extraction pools are finite, with no reset.

## Disasters
Set DAO_DISASTER_ENABLED=1 on the local server to enable the deterministic candidate calendar; open /disasters to see announced events and install a protective ward. The first event starts one day after warning. Existing events remain active until their persisted end time even if scheduling is switched off. No manual public trigger or accelerated time.

## Titles and ranking
Open /titles. Real completed actions unlock hidden title lines; up to three active titles may grant bounded bonuses. Slot changes have a six-hour cooldown. Ranking excludes NPCs, cash and trading volume. Prior legitimate actions are backfilled during migration.

## Sects
Open /sects. Found or join a local group, make optional non-refundable contributions, and claim limited food rations. Treasury spending and other material use require later collective projects; there is no unrestricted cash/material withdrawal. Leaving has a 24-hour rejoin cooldown.

### Collective work
The /sects page offers fixed useful projects during eligible disasters: group wards and local route repair. Members spend real labor and donated materials; wages are debited from the group treasury. No mandatory work. Lease/parcel expansion is a separate LAND-01 package.

## Land
Open /land for individual expansion and emergency leases. All starter plots are permanent; rental plots disappear from active views at exact expiry and are reclaimed by the bounded worker. No automatic renewal, rent refund or additional labor. Harvest in time.

## Economy playtest
The DAO Playtest workflow runs real PostgreSQL transactions in a separate disposable database with accelerated game time, and publishes daily CSV reports. The normal server has no time override. The fixed 1,000-character starter reserve includes 14 NPCs, so at most 986 humans can be admitted without a separately approved funding change. The workflow reports economic outcomes without asserting uncalibrated success thresholds. Do not run the ignored playtest against any existing or production database.

Extended annual and matched-scale scenarios use the separate DAO Extended Economy workflow. See [measured baseline](docs/playtest-baseline.md). Reports separate human and NPC activity and include per-item and profession/region data. The optional demand-aware policy is test-only; production economic parameters are unchanged.

## Freight work
The /carrier page lets humans accept eligible existing regional shipments to reduce remaining travel time. Labor is spent once, wages reserved from actual freight, payment occurs only with successful delivery. Unclaimed shipments retain normal automatic transport. Balance terms provisional.

The market overview summarizes all twelve products using live orders and route conditions. It is an indicative guide, not a guaranteed sale price or automatic trading strategy.

## Performance baseline
DAO Performance CI runs release-mode measurements against real populated disposable PostgreSQL worlds and a separate one-identity localhost HTTP server. CSVs and logs include sample count, concurrency, wall time, throughput, median and tail latency. No extrapolation to production capacity or real human behavior until measured on representative hardware and identity integration.

### Multi-identity HTTP benchmark (PERF-11)

The DAO Multi HTTP workflow creates a fresh disposable `dao_multi_perf_test` database, starts the release server on loopback with a temporary private roster, provisions 986 humans via HTTP and bootstraps 14 NPCs. It places two noncrossing rice orders per human, then runs mixed reads and nonmatching create/cancel pairs with 32/64/128 closed-loop clients (75% readers). The server's actual background worker is enabled. After the measured windows, all human orders are cancelled and every account is checked through HTTP, followed by an independent SQL audit. Reports separate request and pair counts, tail latency, response bytes, distinct participating accounts, and accounting results. This fresh-world scenario is not directly comparable to the populated seven-day storage benchmark and does not measure internet latency or human behavior. The two-account smoke covers a real matched trade; the stress workload deliberately avoids human fills. Requires a new empty local database, `psql`, Python 3 and the release binary. No external service, production database or TOR is used.
