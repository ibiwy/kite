# Проект: Kite (Десктопный клиент sing-box для CachyOS / Hyprland)

## Стек технологий
- Desktop Core: Tauri v2 (Rust)
- Frontend: React 19, TypeScript, Tailwind CSS, Lucide Icons
- Proxy Engine: системный бинарник `/usr/bin/sing-box`

## Правила дизайна (строго Material Design 3)
- Тёмная тема по умолчанию (MD3 Dark Color Scheme: surface `#121316`, surface-container `#1E1F23`, surface-container-high `#282A2F`, primary `#A8C7FA`, on-primary `#062E6F`, primary-container `#0842A0`).
- Скругления: карточки `rounded-3xl` (24px), кнопки и чипы `rounded-full` или `rounded-2xl` (16px).
- Никакого олдскульного табличного интерфейса в стиле Qt. Используй выразительные карточки серверов, крупную кнопку подключения (FAB / Pill Button) и нижнюю/боковую навигацию в стиле MD3 Navigation Rail.

## Правила работы для ИИ-агента
1. Разделяй ответственность: весь UI и работа с формами — на TypeScript/React, управление процессами ОС, файлами конфигов и сетевыми тестами — через команды Tauri (`#[tauri::command]`) в `src-tauri/src/`.
2. Не используй заглушки (TODO) вместо рабочей логики.
3. Перед изменением файлов проверяй текущую структуру проекта.
