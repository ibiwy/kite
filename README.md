<div align="center">
  <img src="src-tauri/icons/icon.png" alt="Kite Logo" width="96" height="96" />
  <h1>Kite</h1>
  <p><strong>Лёгкий десктопный клиент для <code>sing-box</code> на Linux с дизайном Material You</strong></p>

  <p>
    <a href="https://github.comibiwy/kite/releases/latest">
      <img src="https://shields.io/github/v/release/ibiwy/kite?style=flat-square&color=A8C7FA" alt="Release" />
    </a>
    <img src="https://shields.io/badge/Tauri-v2-24C8D8?style=flat-square&logo=tauri&logoColor=white" alt="Tauri v2" />
    <img src="https://shields.io/badge/Rust-Backend-DEA584?style=flat-square&logo=rust&logoColor=white" alt="Rust" />
    <img src="https://shields.io/badge/sing--box-1.13%2B-4CAF50?style=flat-square" alt="sing-box" />
    <img src="https://shields.io/badge/Wayland-Ready-orange?style=flat-square" alt="Wayland Ready" />
  </p>
</div>

---

**Kite** — нативная графическая оболочка поверх ядра `sing-box` для Linux (Wayland / Hyprland / X11), написанная на **Rust (Tauri v2)** и **TypeScript (React)**. Приложение следует принципам **Material Design 3** и умеет в реальном времени подстраивать свою цветовую палитру под окружение пользователя (включая нативную синхронизацию с **Noctalia Shell**).

<div align="center">
  <img src="docs/preview-main.png" alt="Kite Главный экран" width="850" />
</div>

<details>
  <summary><strong>📸 Ещё скриншоты (Настройки и системный трей)</strong></summary>
  <br />
  <div align="center">
    <img src="docs/preview-routes.png" alt="Kite Маршруты" width="420" />
    <img src="docs/preview-tray.png" alt="Kite Системный трей" width="420" />
  </div>
</details>

## ✨ Возможности

- **Два режима работы:** системный прокси (`mixed` SOCKS5/HTTP) и полноценный системный туннель (**TUN** на стеке `gvisor`).
- **Нативный Material You:** живая синхронизация цветовой схемы с **Noctalia Shell** (прямое чтение палитр и тем без костылей), поддержкой системных цветов GTK / `pywal` или генерацией палитры из любого пользовательского цвета (`@material/material-color-utilities`).
- **Гибкая маршрутизация:** готовые режимы («Весь трафик», «Обход РФ и локальных сетей», «Только список через VPN»), блокировка QUIC для стабильной работы видеосервисов и пользовательские правила (`Direct` / `Proxy` / `Block`).
- **Подписки и импорт:** загрузка подписок по URL в обход активного туннеля, фоновое автообновление каждые 3 часа и быстрый импорт ссылок (`vless://`, `vmess://`, `trojan://`, `ss://`) из буфера обмена.
- **Системный трей (Waybar / SNI):** быстрое переключение серверов, режимов работы и маршрутизации прямо из трея, сворачивание окна в фон без разрыва соединения.
- **TUN без постоянного ввода пароля:** встроенная настройка привилегий (`cap_net_admin` + правило `polkit` для `systemd-resolved`) в один клик прямо из интерфейса.
- **Живые логи и честный пинг:** просмотр вывода `sing-box` в реальном времени (с поддержкой ANSI-цветов) и замер задержки до серверов в обход виртуального интерфейса.

---

## 📦 Установка

### 1. Системные зависимости
Для работы Kite требуется установленное ядро **`sing-box` (версии 1.13 или выше)** и системная библиотека `webkit2gtk-4.1`:

* **Arch Linux / CachyOS / EndeavourOS:**
  ```bash
  sudo pacman -S --needed sing-box webkit2gtk-4.1 libayatana-appindicator
  ```
* **Ubuntu / Debian:**
  ```bash
  sudo apt install sing-box libwebkit2gtk-4.1-0 libayatana-appindicator3-1
  ```

### 2. Скачивание релиза
Перейди на страницу [Releases](https://github.comibiwy/kite/releases/latest) и скачай подходящий файл под свой дистрибутив (`.AppImage`, `.deb`, `.rpm` или готовый бинарник `kite-linux-x86_64`).

Для запуска бинарника или AppImage:
```bash
chmod +x kite-linux-x86_64
./kite-linux-x86_64
```

### 3. Настройка режима TUN без пароля (опционально)
Чтобы при каждом включении режима TUN система не запрашивала пароль администратора:
1. Открой вкладку **Настройки** (иконка шестерёнки в левом нижнем углу).
2. Нажми кнопку **«Выдать права TUN (без пароля)»** и один раз подтверди действие в окне `polkit`.

*(Приложение автоматически выдаст `cap_net_admin` бинарнику `sing-box` и создаст правило `/etc/polkit-1/rules.d/50-sing-box-resolved.rules` для работы с `systemd-resolved`).*

---

## 🛠️ Сборка из исходников

Убедись, что установлены `rustup`, `nodejs`, `npm` и зависимости Tauri v2 для Linux:

```bash
git clone https://github.comibiwy/kite.git

cd kite
npm install
npm run tauri build
```

Готовый бинарник появится в `src-tauri/target/release/kite`, а установочные пакеты — в `src-tauri/target/release/bundle/`.

---

## 🤖 Разработка

Проект создан с использованием AI-assisted workflow (**OpenCode** + **Gemini**). Архитектурные правила и гайдлайны интерфейса описаны в файле [`AGENTS.md`](AGENTS.md).
