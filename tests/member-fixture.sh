#!/bin/bash
set -eu
cd "$(dirname "$0")/.."
export OPSHUB_FIXTURE_SECRET="$(openssl rand -hex 20)"
export MONGO_INITDB_ROOT_USERNAME=fixture MONGO_INITDB_ROOT_PASSWORD="$OPSHUB_FIXTURE_SECRET"
cleanup() {
  if [ -n "${mongo:-}" ]; then docker stop -t 2 "$mongo" >/dev/null; fi
  if [ -n "${redis:-}" ]; then docker stop -t 2 "$redis" >/dev/null; fi
}
trap cleanup EXIT
redis=$(docker run -d --rm --pull=never --name "dev-opshub-redis-$$" -p 127.0.0.1::6379 --tmpfs /data redis:7 redis-server --requirepass "$OPSHUB_FIXTURE_SECRET" --save "")
export OPSHUB_FIXTURE_REDIS="$(docker port "$redis" 6379/tcp | cut -d: -f2)"
if [ "${OPSHUB_TEST_CATALOG_ONLY:-0}" = 1 ]; then
  sleep 2
  cargo test --locked --offline --manifest-path src-tauri/Cargo.toml redis_catalog_scoped_fixture -- --ignored
  exit
fi
mongo=$(docker run -d --rm --pull=never --name "dev-opshub-mongo-$$" -p 127.0.0.1::27017 --tmpfs /data/db --tmpfs /data/configdb -e MONGO_INITDB_ROOT_USERNAME -e MONGO_INITDB_ROOT_PASSWORD mongo:7)
export OPSHUB_FIXTURE_MONGO="$(docker port "$mongo" 27017/tcp | cut -d: -f2)"
for i in {1..30}; do
  if docker logs "$mongo" 2>&1 | grep -q 'init process complete'; then break; fi
  sleep 1
done
sleep 2
cargo test --locked --manifest-path src-tauri/Cargo.toml member_document_cycle -- --ignored
