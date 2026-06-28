#!/usr/bin/env bash
# Поднимает qflow целиком для сквозного теста на одной машине:
#   локальный OCI-реестр (registry:2) + сервер + узел исполнения + frontend,
#   плюс демо-репозиторий примера rl-ats и учётка demo/demo.
#
# Демо (examples/rl-ats) — полный жизненный цикл адаптивной АТС с МО:
#   generator/         — Rust: шлёт свечи OHLCV в топик ohlcv/{symbol};
#   train/backtest/execution — общий RL-агент (обучение / бэктест / live);
#   retrain_pipeline/  — оркестрация train→promote prod→backtest (вложенные запуски);
#   compare_backtests/ — таблица сравнения бэктестов; depgraph/ — граф зависимостей.
# Окна задач — один Vite-проект (window-react/): vite собирает самодостаточный
# ESM-бандл dist/<entry>/index.js на окно, он публикуется как артефакт проекта
# (см. шаг [5/7]); чарты (lightweight-charts) вшиты в бандл.
#
# Требования: Rust, podman, Node.js. Linux (узел запускает контейнеры с
# --network=host, чтобы код задачи достучался до SDK на хосте).
#
# Запуск:   ./scripts/dev.sh      Останов: Ctrl-C (всё за собой подчищает).
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
WORK="$ROOT/.dev"
SERVER="http://127.0.0.1:8080"
REGISTRY="localhost:5000"
RL_EXAMPLE="$ROOT/examples/rl-ats"
export XDG_CONFIG_HOME="$WORK/config"   # CLI берёт токен отсюда

# Чистый старт. Реестр (контейнер registry:2) пересоздаётся пустым на каждом
# запуске, поэтому БД и blob'ы тоже должны быть свежими — иначе образ, помеченный
# в БД как ready с прошлого запуска, переиспользуется без пересборки, а в пустом
# реестре его манифеста нет («manifest unknown» при pull). Демо — состояние с нуля.
rm -rf "$WORK"
mkdir -p "$WORK" "$XDG_CONFIG_HOME/qflow"
PIDS=()

cleanup() {
  echo
  echo "Останавливаю…"
  # Сервисы стартуют через setsid (pgid = pid), поэтому kill по группе
  # достаёт и их потомков (vite под npm и т.п.).
  for pid in "${PIDS[@]:-}"; do kill -- "-$pid" 2>/dev/null || kill "$pid" 2>/dev/null || true; done
  podman rm -f qflow-registry >/dev/null 2>&1 || true
}
trap cleanup EXIT INT TERM

# 1. Сборка единого бинаря `qflow`.
echo "[1/7] cargo build…"
( cd "$ROOT" && cargo build -q --bin qflow )
qflow="$ROOT/target/debug/qflow"

# 2. Локальный OCI-реестр (HTTP, prototype).
echo "[2/7] OCI-реестр на :5000…"
podman rm -f qflow-registry >/dev/null 2>&1 || true
podman run -d --name qflow-registry -p 5000:5000 docker.io/library/registry:2 >/dev/null

# 3. Управляющий сервер.
echo "[3/7] сервер $SERVER…"
setsid "$qflow" serve \
    --listen 127.0.0.1:8080 \
    --database-url "sqlite:$WORK/qflow.db" \
    --blob-dir "$WORK/blobs" \
    --registry "$REGISTRY" >"$WORK/server.log" 2>&1 &
PIDS+=($!)

# Ждём, пока сервер начнёт отвечать осмысленным HTTP-кодом
# (холодная миграция бывает дольше секунды).
code=000
for _ in $(seq 1 150); do
  code=$(curl -s -o /dev/null -w '%{http_code}' "$SERVER/auth/login" -X POST \
       -H 'content-type: application/json' -d '{}' 2>/dev/null || echo 000)
  case "$code" in 2*|4*) break ;; esac
  sleep 0.2
done
case "$code" in
  2*|4*) ;;
  *) echo "Сервер не поднялся (последний код: $code). Хвост $WORK/server.log:"
     tail -n 20 "$WORK/server.log" || true
     exit 1 ;;
esac

# 4. Учётка demo/demo + токен для CLI (репо-сессия, узел, push артефактов).
echo "[4/7] пользователь demo/demo…"
rcode=000
for _ in $(seq 1 25); do
  rcode=$(curl -s -o /dev/null -w '%{http_code}' "$SERVER/auth/register" -X POST \
    -H 'content-type: application/json' \
    -d '{"username":"demo","password":"demo"}' 2>/dev/null || echo 000)
  case "$rcode" in 2*|409) break ;; esac
  sleep 0.2
done
case "$rcode" in
  2*) ;;
  409) echo "    (уже существует — продолжаю)" ;;
  *) echo "Регистрация demo не удалась (последний код: $rcode). Хвост $WORK/server.log:"
     tail -n 20 "$WORK/server.log" || true
     exit 1 ;;
esac
TOKEN=$(curl -fsS "$SERVER/auth/login" -X POST \
  -H 'content-type: application/json' \
  -d '{"username":"demo","password":"demo"}' | sed -E 's/.*"token":"([^"]+)".*/\1/')
if [ -z "$TOKEN" ]; then
  echo "Не получил токен от $SERVER/auth/login"; exit 1
fi
printf '%s' "$TOKEN" > "$XDG_CONFIG_HOME/qflow/token"

# 5. Сборка React-окон + демо-репозиторий + проект + публикация окон.
echo "[5/7] сборка окон, демо-репозиторий, проект 'rl-ats'…"

# RL-ATS windows: one Vite project, build each entry separately.
build_rf_window() {
  ( cd "$RL_EXAMPLE/window-react" \
    && { [ -d node_modules ] || npm install --silent; } \
    && ENTRY="$1" npm run build --silent )
}
for entry in generator train backtest execution pipeline compare depgraph; do
  build_rf_window "$entry" >>"$WORK/window-build.log" 2>&1
done

DEMO="$WORK/demo-repo"
rm -rf "$DEMO" && mkdir -p "$DEMO/examples"
cp -r "$RL_EXAMPLE/." "$DEMO/examples/rl-ats/"
mkdir -p "$DEMO/sdk"
cp -r "$ROOT/sdk/python" "$DEMO/sdk/python"

# Артефакты сборки/кэши из примера в демо-репо не нужны.
find "$DEMO/examples/rl-ats" -type d -name '__pycache__' -exec rm -rf {} + 2>/dev/null || true
find "$DEMO/examples/rl-ats" -type d -name 'node_modules' -exec rm -rf {} + 2>/dev/null || true
rm -rf "$DEMO/examples/rl-ats/generator/target"
find "$DEMO/sdk" -type d -name '__pycache__' -exec rm -rf {} + 2>/dev/null || true
git -C "$DEMO" init -q
git -C "$DEMO" add -A
git -C "$DEMO" -c user.email=demo@qflow -c user.name=demo commit -qm "demo"
COMMIT=$(git -C "$DEMO" rev-parse HEAD)

# Окна задач — версии артефактов проекта (имена из window.url в qflow.yaml).
# Браузер грузит модуль окна динамическим import() по
# /project/rl-ats/artifact/<имя>/latest/files/index.js. React-бандл
# самодостаточен (lightweight-charts вшит) — публикуем один dist/<entry>/index.js.

# rl-ats: создаём проект до публикации его артефактов. Идемпотентно: 2xx —
# создан, иначе считаем, что уже есть (повторный запуск); push ниже свалится,
# если это не так.
curl -s -o /dev/null "$SERVER/projects" -X POST \
  -H "authorization: Bearer $TOKEN" -H 'content-type: application/json' \
  -d '{"name":"rl-ats"}' || true

# rl-ats windows: push each built entry as a project artifact.
( cd "$RL_EXAMPLE" \
  && "$qflow" artifact push rl-ats task_windows/generator_window window-react/dist/generator/index.js \
  && "$qflow" artifact push rl-ats task_windows/train_window     window-react/dist/train/index.js \
  && "$qflow" artifact push rl-ats task_windows/backtest_window  window-react/dist/backtest/index.js \
  && "$qflow" artifact push rl-ats task_windows/execution_window window-react/dist/execution/index.js \
  && "$qflow" artifact push rl-ats task_windows/pipeline_window  window-react/dist/pipeline/index.js \
  && "$qflow" artifact push rl-ats task_windows/compare_window   window-react/dist/compare/index.js \
  && "$qflow" artifact push rl-ats task_windows/depgraph_window  window-react/dist/depgraph/index.js \
) >>"$WORK/artifact.log" 2>&1

# 6. Сессия репозитория (сервер читает файлы по запросу) и узел исполнения.
echo "[6/7] репо-сессия + узел…"
setsid "$qflow" repo connect "$DEMO" --name demo --server "$SERVER" \
  >"$WORK/repo.log" 2>&1 & PIDS+=($!)

# rl-ats: датасет, задачи (после старта репо-сессии).
python3 "$RL_EXAMPLE/dataset/generate_dataset.py" > "$WORK/dataset.json"

RF_PROJECT_ID=$(curl -fsS "$SERVER/projects" -H "authorization: Bearer $TOKEN" \
  | python3 -c "import json,sys; ps=json.load(sys.stdin); print(next(p['id'] for p in ps if p['name']=='rl-ats'))")

"$qflow" artifact push rl-ats datasets/test_dataset "$WORK/dataset.json" >>"$WORK/artifact.log" 2>&1

DATASET_ART_ID=$(curl -fsS "$SERVER/projects/$RF_PROJECT_ID/artifacts" \
  -H "authorization: Bearer $TOKEN" \
  | python3 -c "import json,sys; arts=json.load(sys.stdin); print(next(a['id'] for a in arts if a['name']=='datasets/test_dataset'))")
DATASET_V=$(curl -fsS "$SERVER/artifacts/$DATASET_ART_ID/versions" \
  -H "authorization: Bearer $TOKEN" \
  | python3 -c "import json,sys; vs=json.load(sys.stdin); print(vs[-1]['number'])")
curl -s -o /dev/null "$SERVER/artifacts/$DATASET_ART_ID/aliases" -X POST \
  -H "authorization: Bearer $TOKEN" -H 'content-type: application/json' \
  -d "{\"name\":\"prod\",\"number\":$DATASET_V}"

# Ждём WS-сессии репозитория (status=connected, не просто регистрации).
REPO_ID=""
for _ in $(seq 1 60); do
  REPO_ID=$(curl -fsS "$SERVER/repos" -H "authorization: Bearer $TOKEN" 2>/dev/null \
    | python3 -c "import json,sys; rs=json.load(sys.stdin); r=next((r for r in rs if r.get('name')=='demo' and r.get('status')=='connected'),None); print(r['id'] if r else '')" 2>/dev/null || echo "")
  [ -n "$REPO_ID" ] && break
  sleep 0.5
done

if [ -n "$REPO_ID" ]; then
  register_rf_task() {
    curl -s -o /dev/null "$SERVER/projects/$RF_PROJECT_ID/tasks" -X POST \
      -H "authorization: Bearer $TOKEN" -H 'content-type: application/json' \
      -d "{\"repo_id\":$REPO_ID,\"config_path\":\"examples/rl-ats/$1/qflow.yaml\"}"
  }
  for task_dir in generator train backtest execution retrain_pipeline compare_backtests depgraph dataset; do
    register_rf_task "$task_dir"
  done
else
  echo "  предупреждение: репо-сессия не появилась — задачи rl-ats не зарегистрированы"
fi

setsid "$qflow" node --server "$SERVER" --name node-1 --labels cpu \
  >"$WORK/node.log" 2>&1 & PIDS+=($!)

# 7. Frontend (Vite dev-server).
echo "[7/7] frontend…"
( cd "$ROOT/frontend" && [ -d node_modules ] || npm install --silent )
setsid bash -c "cd '$ROOT/frontend' && exec npm run dev" \
  >"$WORK/frontend.log" 2>&1 & PIDS+=($!)

cat <<EOF

────────────────────────────────────────────────────────────────────
  qflow поднят. Открой UI:   http://localhost:5173
  Учётка:                  demo / demo

  Проект 'rl-ats' создан (коммит репозитория = $COMMIT), окна опубликованы,
  датасет datasets/test_dataset:prod загружен, задачи
  ml/{generator,train,backtest,execution,retrain_pipeline,compare_backtests,depgraph}
  зарегистрированы. Все задачи — профиль release.

  Сквозной сценарий rl-ats (войди как demo, проект 'rl-ats'):
    1. ml/train → «Обеспечить образ» → запуск.
       Создаётся ml/model; окно train рисует кривую награды по эпохам.
    2. ml/retrain_pipeline → запуск: вложенный train → promote ml/model:prod →
       вложенный backtest. Окно pipeline показывает шаги; окно backtest —
       метрики и кривую капитала.
    3. ml/compare_backtests, параметр run_ids=<id1>,<id2> (id вложенных backtest
       из шага 2 или отдельных запусков ml/backtest) → таблица сравнения.
    4. ml/generator + ml/execution с ОДНИМ symbol — в реальном времени:
       генератор шлёт свечи, execution торгует по ml/model:prod и рисует сделки
       с тегом версии модели. Смени ml/model:prod в середине запуска execution
       → бейдж версии на новых сделках обновится (горячая замена).
    5. ml/depgraph → граф запусков ↔ версий артефактов проекта.

  Логи:   $WORK/{server,node,repo,artifact,window-build,frontend}.log
  Ctrl-C — остановить всё и удалить реестр.
────────────────────────────────────────────────────────────────────
EOF

wait
