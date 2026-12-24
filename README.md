# DAO — Путь земледельца

Автономная браузерная игра о земледелии, культивации и экономике единого мира. Не зависит от TOR. Игровая валюта не связана с PC и реальными деньгами.

## DAO-FOUNDATION-01 (0.2.0-dev)
Rust workspace, PostgreSQL, серверные часы, каталог стартового баланса, атомарное создание одного хозяйства на идентичность, HTTP health/readiness, CI. Это фундамент, не полноценная MMORPG. Посев, сбор, рынок и NPC ещё не перенесены на сервер.

## Локальный запуск
Требуются Rust stable и PostgreSQL 16. Создайте **отдельную тестовую БД** dao_dev и пользователя, имеющего право создавать схему. Не используйте БД TOR.

```sh
export DAO_DATABASE_URL='postgresql://dao:LOCAL_PASSWORD@127.0.0.1:5432/dao_dev'
export DAO_DEV_TOKEN="$(openssl rand -hex 32)"
cargo run -p dao-web
```

Сервер слушает только 127.0.0.1:8080 (DAO_PORT изменяет порт). При старте применяются миграции. Режим development-only, один локальный персонаж. Не проксировать наружу, не использовать токен как настоящую авторизацию. Без заданного токена и URL БД сервер не запускается.

```sh
curl -fsS http://127.0.0.1:8080/healthz
curl -fsS http://127.0.0.1:8080/readyz
curl -fsS http://127.0.0.1:8080/api/v1/rules
curl -fsS -X POST -H "Authorization: Bearer $DAO_DEV_TOKEN" http://127.0.0.1:8080/api/v1/character
curl -fsS -H "Authorization: Bearer $DAO_DEV_TOKEN" http://127.0.0.1:8080/api/v1/character
```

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
