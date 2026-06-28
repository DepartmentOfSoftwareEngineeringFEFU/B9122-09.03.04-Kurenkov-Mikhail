# qflow frontend (host-приложение)

Host-приложение control plane: **React 18 + Vite + TypeScript + Tailwind +
shadcn/ui + zustand**. REST + поллинг (без WebSocket). Без роутера — вся
навигация (вкладки, sidebar, drill-down) живёт в zustand-сторе с persist в
`localStorage`.

## Архитектура

- **Без роутера.** Один React-root (`src/main.tsx` → `src/App.tsx`). Гейт по
  токену: нет токена → `LoginScreen`, есть → `Shell`.
- **Вкладки.** `src/store/tabs.ts` — zustand store (persist, ключ
  `qflow.tabs.v1`): открытые вкладки, активная вкладка, состояние сайдбара.
  Формы-вкладки (`project-new`/`task-new`) после успешного создания
  "промоутятся" (`promoteTab`) в постоянную вкладку (`project`/`task`) на том
  же месте.
- **Drill-down.** Клик по запуску/образу внутри вкладки задачи заменяет её
  содержимое (`tab.view`) и добавляет хлебную крошку (`tab.breadcrumb`) через
  `pushView`/`popView` — без открытия новой вкладки.
- **Деревья.** `src/trees/buildTree.ts` группирует задачи/артефакты по `/` в
  имени для отображения в сайдбаре.
- **Окна задач.** `src/windows/TaskWindowHost.tsx` — граница изоляции отказов:
  динамически импортирует ESM-модуль окна задачи (Web Component), монтирует
  его и передаёт контекст (`apiBase`/`token`/`taskId`/`projectId`).
- **`@qflow/sdk`** (`src/sdk/index.ts`, раздаётся через import map в
  `index.html` как `/src/sdk/index.ts`) — браузерный SDK, который
  пользовательские окна импортируют bare-спецификатором. Контракт
  (`createSdk`, `WindowContext`, `QflowSdk`) фиксирован — используется внешним
  кодом (`examples/rf-ats/window-react/src/`).

## Структура `src/`

```
api/        HTTP-клиент (ApiClient) + DTO-типы, зеркалят qflow-api-types
auth/       токен, экран логина/регистрации
components/
  ui/       shadcn/ui примитивы (button, input, select, badge)
  status-badge/  StatusBadge — бейдж статуса run/image
  widgets/  Section, EmptyState, LoadingState, ErrorLine, Kv
layout/     Shell, Sidebar (деревья проектов/задач/артефактов/репо), Tabbar, TabPanel
lib/        params (валидация параметров запуска), format (даты/хэши), poll (LogPoller)
sdk/        @qflow/sdk — контракт для окон задач
store/      tabs.ts — zustand-стор вкладок и сайдбара
tabs/       содержимое вкладок: project-new, task-new, task, run, image, artifact
trees/      buildTree — группировка списков по `/` в имени
windows/    TaskWindowHost — монтирование окон задач (Web Components)
```

## Палитра и стили

`tailwind.config.js` — палитра «диспетчерская / торговый терминал»
(`bg/raised/inset/hover`, `ink/dim/faint`, `signal/dim/glow`, `line/strong`,
`state.*`, шрифты `ui/mono/display`, анимации `rise-in/pulse-dot`), плюс
маппинг на токены shadcn/ui (`background`, `foreground`, `primary`,
`destructive`, `border`, `input`, `ring`, `muted`). `src/styles.css` —
`@layer components` с утилитарными классами `.btn/.btn-signal/.btn-danger/
.field/.label/.panel/.hairline` для панелей и раскладок, которые не покрывают
shadcn-примитивы.

## Команды

- `npm install` — зависимости
- `npm run dev` — дев-сервер (Vite, http://localhost:5173)
- `npm test` — vitest (RTL + msw)
- `npm run typecheck` — `tsc --noEmit`
- `npm run build` — production-сборка

## Сквозной сценарий

`../scripts/dev.sh` поднимает сервер, узел исполнения, OCI-реестр и этот
frontend и печатает сценарий: регистрация/логин → создание проекта → создание
задачи → сборка образа → запуск → журнал до `succeeded` → артефакт/версия.
