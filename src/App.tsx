import { useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { readText as readClipboardText } from "@tauri-apps/plugin-clipboard-manager";
import {
  applyTheme,
  DEFAULT_THEME_SETTINGS,
  THEME_PRESETS,
  normalizeHex,
  type PalettePayload,
  type ThemeMode,
} from "./theme";
import {
  Activity,
  ArrowDownUp,
  CheckCircle2,
  Clock,
  Copy,
  Download,
  Globe,
  Link2,
  Loader2,
  Plus,
  Power,
  Radio,
  RefreshCw,
  Route,
  ScrollText,
  Settings2,
  Trash2,
  Wifi,
  X,
} from "lucide-react";

type TabId = "proxy" | "subscriptions" | "routes" | "logs" | "settings";
type ProxyMode = "tun" | "system";
type TunStack = "gvisor" | "mixed" | "system";

type AppSettings = {
  themeSource: "auto" | "manual";
  seedColor: string;
  themeMode: ThemeMode;
  mixedPort: number;
  tunStack: TunStack;
  autoConnect: boolean;
  autoUpdateSubscriptions: boolean;
  lastServerId?: string | null;
  lastMode?: ProxyMode | null;
};

const DEFAULT_APP_SETTINGS: AppSettings = {
  themeSource: DEFAULT_THEME_SETTINGS.source,
  seedColor: DEFAULT_THEME_SETTINGS.seedColor,
  themeMode: DEFAULT_THEME_SETTINGS.mode,
  mixedPort: 2080,
  tunStack: "gvisor",
  autoConnect: false,
  autoUpdateSubscriptions: true,
  lastServerId: null,
  lastMode: "system",
};

type Server = {
  id: string;
  name: string;
  uri: string;
  protocol: string;
  address: string;
  port: number;
  host?: string | null;
  region: string;
  flag: string;
  subscriptionId?: string | null;
  subscriptionName?: string | null;
};

type Subscription = {
  id: string;
  name: string;
  url: string;
  createdAt: number;
  updatedAt: number;
  serverCount: number;
  lastError?: string | null;
};

type StoreSnapshot = {
  subscriptions: Subscription[];
  servers: Server[];
};

type LogLevel = "INFO" | "WARN" | "ERROR" | "DEBUG";

type LogEntry = {
  id: string;
  ts: number;
  level: LogLevel;
  source: string;
  message: string;
};

type RoutingMode = "all_proxy" | "bypass_ru" | "only_list_proxy";

type RouteSettings = {
  mode: RoutingMode;
  bypassPrivate: boolean;
  blockQuic: boolean;
  directRules: string[];
  proxyRules: string[];
  blockRules: string[];
};

const DEFAULT_ROUTE_SETTINGS: RouteSettings = {
  mode: "bypass_ru",
  bypassPrivate: true,
  blockQuic: false,
  directRules: [],
  proxyRules: [],
  blockRules: [],
};

function guessSubscriptionName(url: string): string {
  try {
    const u = new URL(url);
    const host = u.hostname.replace(/^www\./, "");
    const path = u.pathname.split("/").filter(Boolean).slice(-1)[0];
    if (path && path.length <= 32) return `${host} / ${decodeURIComponent(path)}`;
    return host || "Новая подписка";
  } catch {
    return "Новая подписка";
  }
}

const NAV_ITEMS: { id: TabId; label: string; icon: typeof Globe }[] = [
  { id: "proxy", label: "Прокси", icon: Globe },
  { id: "subscriptions", label: "Подписки", icon: Radio },
  { id: "routes", label: "Маршруты", icon: Route },
  { id: "logs", label: "Логи", icon: ScrollText },
];

function pingTone(ping: number | null): string {
  if (ping === null) return "text-on-surface-variant";
  if (ping < 80) return "text-success";
  if (ping < 150) return "text-primary";
  return "text-tertiary";
}

function pingLabel(ping: number | null): string {
  if (ping === null) return "—";
  return `${ping} мс`;
}

function pingBars(ping: number | null): number {
  if (ping === null) return 0;
  if (ping < 80) return 4;
  if (ping < 120) return 3;
  if (ping < 170) return 2;
  return 1;
}

function SignalBars({ ping }: { ping: number | null }) {
  const active = pingBars(ping);
  return (
    <div className="flex items-end gap-0.5 h-4" aria-hidden="true">
      {[1, 2, 3, 4].map((bar) => (
        <span
          key={bar}
          className={`w-1 rounded-full transition-colors ${
            bar <= active ? "bg-current" : "bg-outline-variant/60"
          }`}
          style={{ height: 4 + bar * 3 }}
        />
      ))}
    </div>
  );
}

function formatDate(ts: number): string {
  if (!ts) return "—";
  try {
    return new Date(ts).toLocaleString("ru-RU", {
      day: "2-digit",
      month: "2-digit",
      year: "numeric",
      hour: "2-digit",
      minute: "2-digit",
    });
  } catch {
    return "—";
  }
}

function friendlyError(err: unknown): string {
  if (typeof err === "string") return err;
  if (err && typeof err === "object" && "message" in err) {
    const m = (err as { message?: unknown }).message;
    if (typeof m === "string") return m;
  }
  return "Произошла непредвиденная ошибка";
}

async function loadStore(): Promise<StoreSnapshot> {
  return invoke<StoreSnapshot>("get_store");
}

function NavigationRail({
  active,
  onSelect,
  onOpenSettings,
}: {
  active: TabId;
  onSelect: (tab: TabId) => void;
  onOpenSettings: () => void;
}) {
  const settingsSelected = active === "settings";
  return (
    <aside className="flex w-24 shrink-0 flex-col items-center border-r border-outline-variant/30 bg-surface-container-low px-3 py-5">
      <div className="mb-8 flex h-12 w-12 items-center justify-center rounded-2xl bg-primary-container text-on-primary-container shadow-sm">
        <svg viewBox="0 0 24 24" className="h-6 w-6" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
          <path d="M12 3 18.5 9.5 12 16 5.5 9.5 12 3Z" fill="currentColor" fillOpacity="0.18" />
          <path d="M12 3 18.5 9.5 12 16 5.5 9.5 12 3Z" />
          <path d="M12 3v13" />
          <path d="M5.5 9.5h13" />
          <path d="M12 16c0 1.3.9 2 1.6 2.8.8.9 1.4 1.8 1.4 3.2" />
          <path d="m10.8 20.2 2.2-1.2 2.2 1.2-2.2 1.2-2.2-1.2Z" fill="currentColor" stroke="none" />
        </svg>
      </div>

      <nav className="flex flex-1 flex-col gap-3">
        {NAV_ITEMS.map((item) => {
          const Icon = item.icon;
          const selected = active === item.id;
          return (
            <button
              key={item.id}
              onClick={() => onSelect(item.id)}
              className="group flex flex-col items-center gap-1.5 rounded-2xl px-1 py-1 text-on-surface-variant outline-none transition-colors"
              aria-current={selected ? "page" : undefined}
            >
              <span
                className={`flex h-8 w-14 items-center justify-center rounded-full transition-all duration-200 ${
                  selected
                    ? "bg-secondary-container text-on-secondary-container"
                    : "text-on-surface-variant group-hover:bg-surface-container-high group-hover:text-on-surface"
                }`}
              >
                <Icon className="h-5 w-5" />
              </span>
              <span
                className={`text-[11px] font-medium tracking-wide ${
                  selected ? "text-on-surface" : "text-on-surface-variant"
                }`}
              >
                {item.label}
              </span>
            </button>
          );
        })}
      </nav>

      <button
        onClick={onOpenSettings}
        className={`mt-auto flex h-12 w-12 items-center justify-center rounded-2xl transition-colors ${
          settingsSelected
            ? "bg-secondary-container text-on-secondary-container"
            : "text-on-surface-variant hover:bg-surface-container-high hover:text-on-surface"
        }`}
        aria-label="Настройки"
        title="Настройки"
      >
        <Settings2 className="h-5 w-5" />
      </button>
    </aside>
  );
}

function ModeToggle({
  mode,
  onChange,
}: {
  mode: ProxyMode;
  onChange: (mode: ProxyMode) => void;
}) {
  return (
    <div className="inline-flex items-center rounded-full bg-surface-container-highest/80 p-1 ring-1 ring-outline-variant/30">
      <button
        onClick={() => onChange("system")}
        className={`rounded-full px-4 py-2 text-sm font-medium transition-all ${
          mode === "system"
            ? "bg-secondary-container text-on-secondary-container shadow-sm"
            : "text-on-surface-variant hover:text-on-surface"
        }`}
      >
        Системный прокси
      </button>
      <button
        onClick={() => onChange("tun")}
        className={`rounded-full px-4 py-2 text-sm font-medium transition-all ${
          mode === "tun"
            ? "bg-secondary-container text-on-secondary-container shadow-sm"
            : "text-on-surface-variant hover:text-on-surface"
        }`}
      >
        TUN
      </button>
    </div>
  );
}

function StatusCard({
  connected,
  connecting,
  mode,
  onModeChange,
  onToggle,
  selectedServer,
  canConnect,
}: {
  connected: boolean;
  connecting: boolean;
  mode: ProxyMode;
  onModeChange: (mode: ProxyMode) => void;
  onToggle: () => void;
  selectedServer: Server | undefined;
  canConnect: boolean;
}) {
  const statusLabel = connecting ? "Подключение..." : connected ? "Подключено" : "Отключено";
  const statusHint = connected
    ? `Трафик идёт через ${selectedServer?.name ?? "выбранный сервер"}`
    : canConnect
      ? "Выберите сервер и нажмите «Подключить»"
      : "Добавьте подписку или импортируйте ссылку, чтобы начать";

  return (
    <section
      className="relative rounded-3xl p-6 ring-1 ring-outline-variant/20"
      style={{
        background: connected
          ? "linear-gradient(135deg, color-mix(in srgb, var(--md-sys-color-primary) 18%, var(--md-sys-color-surface-container)) 0%, var(--md-sys-color-surface-container) 58%, color-mix(in srgb, var(--md-sys-color-primary) 10%, var(--md-sys-color-surface-container)) 100%)"
          : "var(--md-sys-color-surface-container)",
      }}
    >
      <div className="relative flex flex-col gap-6 xl:flex-row xl:items-center xl:justify-between">
        <div className="flex min-w-0 items-start gap-5">
          <div
            className={`flex h-16 w-16 shrink-0 items-center justify-center rounded-2xl transition-colors duration-300 ${
              connected
                ? "bg-primary-container text-on-primary-container"
                : "bg-surface-container-highest text-on-surface-variant"
            }`}
          >
            <Power className="h-7 w-7" />
          </div>
          <div className="min-w-0">
            <div className="flex flex-wrap items-center gap-3">
              <h2 className="text-2xl font-semibold tracking-tight text-on-surface">{statusLabel}</h2>
              <span
                className={`inline-flex items-center gap-1.5 rounded-full px-3 py-1 text-xs font-medium ${
                  connected
                    ? "bg-success-container/60 text-success"
                    : "bg-surface-container-highest text-on-surface-variant"
                }`}
              >
                <span
                  className={`h-1.5 w-1.5 rounded-full ${
                    connected ? "bg-success animate-pulse" : "bg-outline"
                  }`}
                />
                {connected ? "Активно" : "Неактивно"}
              </span>
            </div>
            <p className="mt-1.5 text-sm text-on-surface-variant">{statusHint}</p>
            <div className="mt-4 flex flex-wrap items-center gap-3 text-sm text-on-surface-variant">
              <span className="inline-flex items-center gap-2 rounded-full bg-surface-container-high px-3 py-1.5">
                <Wifi className="h-4 w-4 text-primary" />
                {mode === "tun" ? "Режим TUN" : "Системный прокси"}
              </span>
              <span className="inline-flex items-center gap-2 rounded-full bg-surface-container-high px-3 py-1.5">
                <Globe className="h-4 w-4 text-primary" />
                {selectedServer ? selectedServer.name : "Сервер не выбран"}
              </span>
              {connected && selectedServer && (
                <span className="inline-flex items-center gap-2 rounded-full bg-surface-container-high px-3 py-1.5">
                  <Activity className="h-4 w-4 text-primary" />
                  {selectedServer.protocol}
                </span>
              )}
            </div>
          </div>
        </div>

        <div className="flex w-full flex-col items-stretch gap-4 xl:w-[280px] xl:shrink-0 xl:items-end">
          <div className="xl:self-end">
            <ModeToggle mode={mode} onChange={onModeChange} />
          </div>
          <button
            onClick={onToggle}
            disabled={connecting || (!connected && !selectedServer)}
            className={`inline-flex min-h-14 w-full items-center justify-center gap-3 rounded-full px-8 py-4 text-base font-semibold transition-colors duration-150 outline-none focus-visible:ring-2 focus-visible:ring-primary/60 disabled:cursor-not-allowed disabled:opacity-50 ${
              connected
                ? "bg-surface-container-highest text-on-surface border border-outline/40 hover:bg-surface-bright hover:border-outline/60"
                : "bg-primary text-on-primary shadow-none hover:brightness-110 active:brightness-95"
            }`}
          >
            <Power className={`h-5 w-5 ${connecting ? "animate-pulse" : ""}`} />
            {connecting ? "Подключение..." : connected ? "Отключить" : "Подключить"}
          </button>
        </div>
      </div>
    </section>
  );
}

function ServerCard({
  server,
  selected,
  ping,
  pingError,
  checking,
  onSelect,
  onCheck,
}: {
  server: Server;
  selected: boolean;
  ping: number | null;
  pingError: boolean;
  checking: boolean;
  onSelect: () => void;
  onCheck: () => void;
}) {
  return (
    <div
      onClick={onSelect}
      onKeyDown={(e) => {
        if (e.key === "Enter" || e.key === " ") {
          e.preventDefault();
          onSelect();
        }
      }}
      role="button"
      tabIndex={0}
      style={{ transform: "translateZ(0)", backfaceVisibility: "hidden" }}
      className={`group relative flex cursor-pointer flex-col rounded-3xl p-5 text-left transition-colors duration-150 outline-none focus-visible:ring-2 focus-visible:ring-primary/60 shadow-none ${
        selected
          ? "bg-primary-container/25 border-2 border-primary/70"
          : "bg-surface-container border border-outline-variant/20 hover:bg-surface-container-high hover:border-outline-variant/40"
      }`}
    >
      <div className="flex items-start justify-between gap-3">
        <div className="flex items-center gap-3 min-w-0">
          <div className="flex h-12 w-12 shrink-0 items-center justify-center rounded-2xl bg-surface-container-highest text-2xl">
            <span aria-label={server.region}>{server.flag}</span>
          </div>
          <div className="min-w-0">
            <p className="truncate text-[15px] font-semibold text-on-surface">{server.name}</p>
            <p className="mt-0.5 truncate text-xs text-on-surface-variant">
              {server.address}:{server.port}
            </p>
          </div>
        </div>
        {selected && (
          <span className="inline-flex h-7 w-7 shrink-0 items-center justify-center rounded-full bg-primary text-on-primary">
            <CheckCircle2 className="h-4 w-4" />
          </span>
        )}
      </div>

      <div className="mt-4 flex items-center gap-2 text-xs text-on-surface-variant">
        <span className="truncate rounded-full bg-surface-container-high px-2.5 py-1">
          {server.subscriptionName || "Импорт вручную"}
        </span>
      </div>

      <div className="mt-4 flex items-center justify-between gap-3">
        <div className="flex items-center gap-2">
          <span className="rounded-full bg-surface-container-highest/90 px-2.5 py-1 text-[11px] font-medium tracking-wide text-on-surface-variant">
            {server.protocol}
          </span>
          <span
            className={`inline-flex items-center gap-1.5 text-sm font-medium ${
              pingError ? "text-error" : pingTone(ping)
            }`}
            title={pingError ? "Сервер не отвечает" : undefined}
          >
            <SignalBars ping={ping} />
            <span>{pingError ? "ошибка" : pingLabel(ping)}</span>
          </span>
        </div>

        <button
          onClick={(e) => {
            e.stopPropagation();
            onCheck();
          }}
          disabled={checking}
          className="inline-flex items-center gap-2 rounded-full bg-surface-container-highest px-3 py-2 text-xs font-medium text-on-surface-variant transition-colors hover:bg-surface-bright hover:text-on-surface disabled:opacity-60"
          title="Проверить задержку"
        >
          <RefreshCw className={`h-3.5 w-3.5 ${checking ? "animate-spin" : ""}`} />
          {checking ? "Проверка..." : "Пинг"}
        </button>
      </div>
    </div>
  );
}

function ProxiesScreen({
  servers,
  subscriptions,
  loading,
  error,
  onRefreshStore,
  mode,
  onModeChange,
  connectionState,
  connectionError,
  connectedServerId,
  onConnect,
  onDisconnect,
}: {
  servers: Server[];
  subscriptions: Subscription[];
  loading: boolean;
  error: string | null;
  onRefreshStore: () => void;
  mode: ProxyMode;
  onModeChange: (mode: ProxyMode) => void;
  connectionState: "disconnected" | "connecting" | "connected";
  connectionError: string | null;
  connectedServerId: string | null;
  onConnect: (server: Server, mode: ProxyMode) => Promise<void>;
  onDisconnect: () => Promise<void>;
}) {
  const [sourceFilter, setSourceFilter] = useState<string>("all");
  const [regionFilter, setRegionFilter] = useState<string>("all");
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [pings, setPings] = useState<Record<string, number | null>>({});
  const [pingErrors, setPingErrors] = useState<Record<string, boolean>>({});
  const [checkingIds, setCheckingIds] = useState<Record<string, boolean>>({});

  const connected = connectionState === "connected";
  const connecting = connectionState === "connecting";

  useEffect(() => {
    if (!selectedId && servers.length > 0) {
      setSelectedId(servers[0].id);
    } else if (selectedId && !servers.some((s) => s.id === selectedId)) {
      setSelectedId(servers[0]?.id ?? null);
    }
  }, [servers, selectedId]);

  const sourceOptions = useMemo(() => {
    const opts: { id: string; label: string }[] = [{ id: "all", label: "Все источники" }];
    for (const sub of subscriptions) {
      opts.push({ id: sub.id, label: sub.name });
    }
    const hasManual = servers.some((s) => !s.subscriptionId);
    if (hasManual) opts.push({ id: "manual", label: "Импорт вручную" });
    return opts;
  }, [subscriptions, servers]);

  const regionOptions = useMemo(() => {
    const seen = new Map<string, string>();
    for (const s of servers) {
      if (!seen.has(s.region)) seen.set(s.region, s.flag);
    }
    const entries = Array.from(seen.entries()).sort((a, b) => a[0].localeCompare(b[0]));
    return [{ id: "all", label: "Все регионы", flag: "" }, ...entries.map(([id, flag]) => ({ id, label: id, flag }))];
  }, [servers]);

  const visibleServers = useMemo(() => {
    return servers.filter((s) => {
      const sourceOk =
        sourceFilter === "all"
          ? true
          : sourceFilter === "manual"
            ? !s.subscriptionId
            : s.subscriptionId === sourceFilter;
      const regionOk = regionFilter === "all" ? true : s.region === regionFilter;
      return sourceOk && regionOk;
    });
  }, [servers, sourceFilter, regionFilter]);

  const selectedServer = useMemo(
    () => servers.find((s) => s.id === selectedId),
    [servers, selectedId],
  );

  const activeServer = useMemo(
    () => servers.find((s) => s.id === connectedServerId) ?? selectedServer,
    [servers, connectedServerId, selectedServer],
  );

  const handleToggle = () => {
    if (connecting) return;
    if (connected) {
      void onDisconnect();
      return;
    }
    if (!selectedServer) return;
    void onConnect(selectedServer, mode);
  };

  const measurePing = async (server: Server) => {
    try {
      const ping = await invoke<number>("check_ping", {
        address: server.address,
        port: server.port,
      });
      setPings((prev) => ({ ...prev, [server.id]: ping }));
      setPingErrors((prev) => ({ ...prev, [server.id]: false }));
    } catch {
      setPings((prev) => ({ ...prev, [server.id]: null }));
      setPingErrors((prev) => ({ ...prev, [server.id]: true }));
    } finally {
      setCheckingIds((prev) => ({ ...prev, [server.id]: false }));
    }
  };

  const handleCheck = (id: string) => {
    if (checkingIds[id]) return;
    const server = servers.find((s) => s.id === id);
    if (!server) return;
    setCheckingIds((prev) => ({ ...prev, [id]: true }));
    setPingErrors((prev) => ({ ...prev, [id]: false }));
    void measurePing(server);
  };

  const handleCheckAll = () => {
    const targets = visibleServers.filter((s) => !checkingIds[s.id]);
    if (targets.length === 0) return;
    setCheckingIds((prev) => {
      const next = { ...prev };
      targets.forEach((s) => (next[s.id] = true));
      return next;
    });
    setPingErrors((prev) => {
      const next = { ...prev };
      targets.forEach((s) => (next[s.id] = false));
      return next;
    });
    void Promise.allSettled(targets.map((server) => measurePing(server)));
  };

  return (
    <div className="flex h-full min-h-0 flex-col gap-6">
      <header className="flex items-start justify-between gap-4">
        <div>
          <p className="text-sm font-medium tracking-wide text-primary">Kite</p>
          <h1 className="mt-1 text-3xl font-semibold tracking-tight text-on-surface">Прокси</h1>
          <p className="mt-2 text-sm text-on-surface-variant">
            Управление подключением и выбор сервера для sing-box.
          </p>
        </div>
        <div className="hidden items-center gap-2 rounded-full bg-surface-container px-4 py-2 text-sm text-on-surface-variant ring-1 ring-outline-variant/20 md:inline-flex">
          <Clock className="h-4 w-4 text-primary" />
          Серверов: <span className="font-medium text-on-surface">{servers.length}</span>
        </div>
      </header>

      <StatusCard
        connected={connected}
        connecting={connecting}
        mode={mode}
        onModeChange={(m) => {
          if (connected || connecting) return;
          onModeChange(m);
        }}
        onToggle={handleToggle}
        selectedServer={activeServer}
        canConnect={servers.length > 0}
      />

      {connectionError && (
        <div className="rounded-2xl bg-error-container/40 px-4 py-3 text-sm text-on-error-container ring-1 ring-error/20">
          {connectionError}
        </div>
      )}

      <section className="flex min-h-0 flex-1 flex-col">
        <div className="mb-4 flex flex-wrap items-start justify-between gap-4">
          <div>
            <h2 className="text-xl font-semibold text-on-surface">Серверы</h2>
            <p className="mt-1 text-sm text-on-surface-variant">
              Реальные серверы из подписок и импортированных ссылок.
            </p>
          </div>
          <div className="flex flex-wrap items-center gap-3">
            <button
              onClick={onRefreshStore}
              className="inline-flex items-center gap-2 rounded-full bg-surface-container px-4 py-2 text-sm font-medium text-on-surface-variant ring-1 ring-outline-variant/20 transition-colors hover:bg-surface-container-high hover:text-on-surface"
            >
              <RefreshCw className={`h-4 w-4 ${loading ? "animate-spin" : ""}`} />
              Обновить список
            </button>
            <button
              onClick={handleCheckAll}
              disabled={visibleServers.length === 0}
              className="inline-flex items-center gap-2 rounded-full bg-surface-container-high px-4 py-2 text-sm font-medium text-on-surface-variant ring-1 ring-outline-variant/20 transition-colors hover:bg-surface-bright hover:text-on-surface disabled:opacity-50"
            >
              <ArrowDownUp className="h-4 w-4" />
              Проверить все
            </button>
          </div>
        </div>

        <div className="mb-4 flex flex-col gap-3 rounded-3xl bg-surface-container-low p-4 ring-1 ring-outline-variant/15">
          <div className="flex flex-wrap items-center gap-2">
            <span className="mr-2 text-xs font-medium uppercase tracking-wider text-on-surface-variant/80">Источник</span>
            {sourceOptions.map((opt) => {
              const active = opt.id === sourceFilter;
              return (
                <button
                  key={opt.id}
                  onClick={() => setSourceFilter(opt.id)}
                  className={`rounded-full px-4 py-2 text-sm font-medium transition-colors ${
                    active
                      ? "bg-secondary-container text-on-secondary-container"
                      : "bg-surface-container text-on-surface-variant ring-1 ring-outline-variant/20 hover:bg-surface-container-high hover:text-on-surface"
                  }`}
                >
                  {opt.label}
                </button>
              );
            })}
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <span className="mr-2 text-xs font-medium uppercase tracking-wider text-on-surface-variant/80">Регион</span>
            {regionOptions.map((opt) => {
              const active = opt.id === regionFilter;
              return (
                <button
                  key={opt.id}
                  onClick={() => setRegionFilter(opt.id)}
                  className={`rounded-full px-4 py-2 text-sm font-medium transition-colors ${
                    active
                      ? "bg-secondary-container text-on-secondary-container"
                      : "bg-surface-container text-on-surface-variant ring-1 ring-outline-variant/20 hover:bg-surface-container-high hover:text-on-surface"
                  }`}
                >
                  {opt.flag ? `${opt.flag} ${opt.label}` : opt.label}
                </button>
              );
            })}
          </div>
        </div>

        {error && (
          <div className="mb-4 rounded-2xl bg-error-container/40 px-4 py-3 text-sm text-on-error-container ring-1 ring-error/20">
            {error}
          </div>
        )}

        <div className="min-h-0 flex-1 overflow-y-auto px-1 pb-1">
          {loading && servers.length === 0 ? (
            <div className="flex h-48 items-center justify-center rounded-3xl bg-surface-container ring-1 ring-outline-variant/20">
              <div className="flex items-center gap-3 text-on-surface-variant">
                <Loader2 className="h-5 w-5 animate-spin text-primary" />
                Загружаем серверы...
              </div>
            </div>
          ) : visibleServers.length === 0 ? (
            <div className="flex flex-col items-center justify-center rounded-3xl bg-surface-container px-8 py-14 text-center ring-1 ring-outline-variant/20">
              <div className="flex h-16 w-16 items-center justify-center rounded-2xl bg-surface-container-highest text-on-surface-variant">
                <Globe className="h-7 w-7" />
              </div>
              <h3 className="mt-5 text-lg font-semibold text-on-surface">Серверов пока нет</h3>
              <p className="mt-2 max-w-md text-sm leading-6 text-on-surface-variant">
                Добавьте подписку или вставьте ссылку (vless/vmess/trojan/ss) во вкладке «Подписки», и
                серверы появятся здесь.
              </p>
            </div>
          ) : (
            <div className="grid grid-cols-1 gap-4 p-1 md:grid-cols-2 2xl:grid-cols-3">
              {visibleServers.map((server) => (
                <ServerCard
                  key={server.id}
                  server={server}
                  selected={server.id === selectedId}
                  ping={pings[server.id] ?? null}
                  pingError={!!pingErrors[server.id]}
                  checking={!!checkingIds[server.id]}
                  onSelect={() => setSelectedId(server.id)}
                  onCheck={() => handleCheck(server.id)}
                />
              ))}
            </div>
          )}
        </div>
      </section>
    </div>
  );
}

function AddSubscriptionModal({
  open,
  busy,
  error,
  initialName,
  initialUrl,
  onClose,
  onSubmit,
}: {
  open: boolean;
  busy: boolean;
  error: string | null;
  initialName: string;
  initialUrl: string;
  onClose: () => void;
  onSubmit: (name: string, url: string) => void;
}) {
  const [name, setName] = useState("");
  const [url, setUrl] = useState("");

  useEffect(() => {
    if (open) {
      setName(initialName);
      setUrl(initialUrl);
    }
  }, [open, initialName, initialUrl]);

  if (!open) return null;

  const canSubmit = name.trim().length > 0 && url.trim().length > 0 && !busy;

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/45 p-6 backdrop-blur-[2px]">
      <div
        className="absolute inset-0"
        onClick={() => {
          if (!busy) onClose();
        }}
      />
      <div className="relative w-full max-w-xl rounded-3xl bg-surface-container-high p-6 shadow-2xl ring-1 ring-outline-variant/30">
        <div className="flex items-start justify-between gap-4">
          <div>
            <p className="text-sm font-medium text-primary">Новая подписка</p>
            <h2 className="mt-1 text-2xl font-semibold text-on-surface">Добавить подписку</h2>
            <p className="mt-2 text-sm text-on-surface-variant">
              Укажите название и URL. Подписка будет загружена, а серверы — добавлены в список.
            </p>
          </div>
          <button
            onClick={onClose}
            disabled={busy}
            className="flex h-10 w-10 items-center justify-center rounded-full text-on-surface-variant hover:bg-surface-container-highest hover:text-on-surface disabled:opacity-50"
            aria-label="Закрыть"
          >
            <X className="h-5 w-5" />
          </button>
        </div>

        {error && (
          <div className="mt-5 rounded-2xl bg-error-container/40 px-4 py-3 text-sm text-on-error-container ring-1 ring-error/20">
            {error}
          </div>
        )}

        <div className="mt-6 space-y-4">
          <label className="block">
            <span className="mb-2 block text-sm font-medium text-on-surface">Название</span>
            <input
              value={name}
              onChange={(e) => setName(e.target.value)}
              placeholder="Например, Моя подписка"
              className="w-full rounded-2xl bg-surface-container px-4 py-3.5 text-sm text-on-surface outline-none ring-1 ring-outline-variant/30 placeholder:text-on-surface-variant/60 focus:ring-2 focus:ring-primary/60"
              autoFocus
            />
          </label>
          <label className="block">
            <span className="mb-2 block text-sm font-medium text-on-surface">URL подписки</span>
            <input
              value={url}
              onChange={(e) => setUrl(e.target.value)}
              placeholder="https://..."
              className="w-full rounded-2xl bg-surface-container px-4 py-3.5 text-sm text-on-surface outline-none ring-1 ring-outline-variant/30 placeholder:text-on-surface-variant/60 focus:ring-2 focus:ring-primary/60"
            />
          </label>
        </div>

        <div className="mt-7 flex items-center justify-end gap-3">
          <button
            onClick={onClose}
            disabled={busy}
            className="rounded-full px-5 py-3 text-sm font-medium text-primary hover:bg-surface-container-highest disabled:opacity-50"
          >
            Отмена
          </button>
          <button
            onClick={() => canSubmit && onSubmit(name.trim(), url.trim())}
            disabled={!canSubmit}
            className="inline-flex items-center gap-2 rounded-full bg-primary px-6 py-3 text-sm font-semibold text-on-primary transition-all hover:brightness-110 disabled:cursor-not-allowed disabled:opacity-50"
          >
            {busy ? <Loader2 className="h-4 w-4 animate-spin" /> : <Plus className="h-4 w-4" />}
            {busy ? "Добавляем..." : "Добавить"}
          </button>
        </div>
      </div>
    </div>
  );
}

function SubscriptionsScreen({
  subscriptions,
  onAdd,
  onRefresh,
  onRemove,
  onImportClipboard,
  onClearMessages,
  actionError,
  actionNotice,
  busyAction,
  loading,
  modalOpen,
  setModalOpen,
  prefillName,
  prefillUrl,
  onPrefillConsumed,
}: {
  subscriptions: Subscription[];
  onAdd: (name: string, url: string) => Promise<boolean>;
  onRefresh: (id: string) => Promise<void>;
  onRemove: (id: string) => Promise<void>;
  onImportClipboard: () => Promise<void>;
  onClearMessages: () => void;
  actionError: string | null;
  actionNotice: string | null;
  busyAction: string | null;
  loading: boolean;
  modalOpen: boolean;
  setModalOpen: (open: boolean) => void;
  prefillName: string;
  prefillUrl: string;
  onPrefillConsumed: () => void;
}) {
  const openModal = () => {
    onClearMessages();
    setModalOpen(true);
  };

  const handleAdd = async (name: string, url: string) => {
    const ok = await onAdd(name, url);
    if (ok) {
      setModalOpen(false);
      onPrefillConsumed();
    }
  };

  return (
    <div className="flex h-full min-h-0 flex-col gap-6">
      <header className="flex flex-wrap items-start justify-between gap-4">
        <div>
          <p className="text-sm font-medium tracking-wide text-primary">Kite</p>
          <h1 className="mt-1 text-3xl font-semibold tracking-tight text-on-surface">Подписки</h1>
          <p className="mt-2 text-sm text-on-surface-variant">
            Источники серверов. Подписки загружаются по URL, ссылки можно импортировать из буфера.
          </p>
        </div>
        <div className="flex flex-wrap items-center gap-3">
          <button
            onClick={onImportClipboard}
            disabled={busyAction !== null}
            className="inline-flex items-center gap-2 rounded-full bg-surface-container-high px-5 py-3 text-sm font-medium text-on-surface ring-1 ring-outline-variant/20 transition-colors hover:bg-surface-bright disabled:opacity-60"
          >
            {busyAction === "import" ? (
              <Loader2 className="h-4 w-4 animate-spin" />
            ) : (
              <Link2 className="h-4 w-4" />
            )}
            Вставить из буфера обмена
          </button>
          <button
            onClick={openModal}
            disabled={busyAction !== null}
            className="inline-flex items-center gap-2 rounded-full bg-primary px-5 py-3 text-sm font-semibold text-on-primary transition-all hover:brightness-110 disabled:opacity-60"
          >
            <Plus className="h-4 w-4" />
            Добавить подписку
          </button>
        </div>
      </header>

      {actionNotice && (
        <div className="rounded-2xl bg-success-container/35 px-4 py-3 text-sm text-success ring-1 ring-success/20">
          {actionNotice}
        </div>
      )}
      {actionError && (
        <div className="rounded-2xl bg-error-container/40 px-4 py-3 text-sm text-on-error-container ring-1 ring-error/20">
          {actionError}
        </div>
      )}

      <div className="min-h-0 flex-1 overflow-y-auto pr-1">
        {loading && subscriptions.length === 0 ? (
          <div className="flex h-48 items-center justify-center rounded-3xl bg-surface-container ring-1 ring-outline-variant/20">
            <div className="flex items-center gap-3 text-on-surface-variant">
              <Loader2 className="h-5 w-5 animate-spin text-primary" />
              Загружаем подписки...
            </div>
          </div>
        ) : subscriptions.length === 0 ? (
          <div className="flex flex-col items-center justify-center rounded-3xl bg-surface-container px-8 py-16 text-center ring-1 ring-outline-variant/20">
            <div className="flex h-16 w-16 items-center justify-center rounded-2xl bg-primary-container text-on-primary-container">
              <Radio className="h-7 w-7" />
            </div>
            <h2 className="mt-5 text-xl font-semibold text-on-surface">Подписок пока нет</h2>
            <p className="mt-2 max-w-lg text-sm leading-6 text-on-surface-variant">
              Добавьте URL подписки или вставьте одиночную ссылку из буфера обмена. Поддерживаются
              форматы <span className="text-on-surface">vless://</span>,{" "}
              <span className="text-on-surface">vmess://</span>,{" "}
              <span className="text-on-surface">trojan://</span>,{" "}
              <span className="text-on-surface">ss://</span>.
            </p>
            <div className="mt-6 flex flex-wrap items-center justify-center gap-3">
              <button
                onClick={onImportClipboard}
                disabled={busyAction !== null}
                className="inline-flex items-center gap-2 rounded-full bg-surface-container-high px-5 py-3 text-sm font-medium text-on-surface ring-1 ring-outline-variant/20 hover:bg-surface-bright disabled:opacity-60"
              >
                <Link2 className="h-4 w-4" />
                Вставить из буфера обмена
              </button>
              <button
                onClick={openModal}
                disabled={busyAction !== null}
                className="inline-flex items-center gap-2 rounded-full bg-primary px-5 py-3 text-sm font-semibold text-on-primary hover:brightness-110 disabled:opacity-60"
              >
                <Plus className="h-4 w-4" />
                Добавить подписку
              </button>
            </div>
          </div>
        ) : (
          <div className="grid grid-cols-1 gap-4 xl:grid-cols-2">
            {subscriptions.map((sub) => {
              const refreshing = busyAction === `refresh:${sub.id}`;
              const removing = busyAction === `remove:${sub.id}`;
              return (
                <article
                  key={sub.id}
                  className="rounded-3xl bg-surface-container p-5 ring-1 ring-outline-variant/20"
                >
                  <div className="flex items-start justify-between gap-4">
                    <div className="min-w-0">
                      <div className="flex items-center gap-3">
                        <div className="flex h-11 w-11 shrink-0 items-center justify-center rounded-2xl bg-primary-container/70 text-on-primary-container">
                          <Radio className="h-5 w-5" />
                        </div>
                        <div className="min-w-0">
                          <h3 className="truncate text-lg font-semibold text-on-surface">{sub.name}</h3>
                          <p className="mt-0.5 truncate text-xs text-on-surface-variant">{sub.url}</p>
                        </div>
                      </div>
                    </div>
                    <div className="flex items-center gap-2">
                      <button
                        onClick={() => onRefresh(sub.id)}
                        disabled={busyAction !== null}
                        className="inline-flex h-10 w-10 items-center justify-center rounded-full bg-surface-container-high text-on-surface-variant hover:bg-surface-bright hover:text-on-surface disabled:opacity-50"
                        title="Обновить подписку"
                        aria-label="Обновить подписку"
                      >
                        <RefreshCw className={`h-4 w-4 ${refreshing ? "animate-spin" : ""}`} />
                      </button>
                      <button
                        onClick={() => onRemove(sub.id)}
                        disabled={busyAction !== null}
                        className="inline-flex h-10 w-10 items-center justify-center rounded-full bg-surface-container-high text-on-surface-variant hover:bg-error-container/60 hover:text-error disabled:opacity-50"
                        title="Удалить подписку"
                        aria-label="Удалить подписку"
                      >
                        {removing ? <Loader2 className="h-4 w-4 animate-spin" /> : <Trash2 className="h-4 w-4" />}
                      </button>
                    </div>
                  </div>

                  <div className="mt-5 flex flex-wrap items-center gap-3">
                    <span className="inline-flex items-center gap-2 rounded-full bg-surface-container-high px-3 py-1.5 text-sm text-on-surface-variant">
                      <Download className="h-4 w-4 text-primary" />
                      Серверов: <span className="font-medium text-on-surface">{sub.serverCount}</span>
                    </span>
                    <span className="inline-flex items-center gap-2 rounded-full bg-surface-container-high px-3 py-1.5 text-sm text-on-surface-variant">
                      <Clock className="h-4 w-4 text-primary" />
                      Обновлено: <span className="text-on-surface">{formatDate(sub.updatedAt)}</span>
                    </span>
                  </div>

                  {sub.lastError && (
                    <div className="mt-4 rounded-2xl bg-error-container/30 px-3 py-2 text-xs text-on-error-container ring-1 ring-error/15">
                      Ошибка обновления: {sub.lastError}
                    </div>
                  )}
                </article>
              );
            })}
          </div>
        )}
      </div>

      <AddSubscriptionModal
        open={modalOpen}
        busy={busyAction === "add"}
        error={modalOpen ? actionError : null}
        initialName={prefillName}
        initialUrl={prefillUrl}
        onClose={() => setModalOpen(false)}
        onSubmit={handleAdd}
      />
    </div>
  );
}

function Switch({
  checked,
  onChange,
  disabled,
}: {
  checked: boolean;
  onChange: (next: boolean) => void;
  disabled?: boolean;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      disabled={disabled}
      onClick={() => onChange(!checked)}
      className={`relative inline-flex h-8 w-14 shrink-0 items-center rounded-full p-1 transition-colors duration-200 outline-none focus-visible:ring-2 focus-visible:ring-primary/60 disabled:opacity-50 ${
        checked ? "bg-primary" : "bg-surface-container-highest ring-1 ring-outline-variant/50"
      }`}
    >
      <span
        className={`h-6 w-6 rounded-full bg-white shadow transition-transform duration-200 ${
          checked ? "translate-x-6" : "translate-x-0"
        }`}
      />
    </button>
  );
}

function RuleListEditor({
  title,
  description,
  placeholder,
  values,
  onChange,
  tone,
}: {
  title: string;
  description: string;
  placeholder: string;
  values: string[];
  onChange: (next: string[]) => void;
  tone: "direct" | "proxy" | "block";
}) {
  const [draft, setDraft] = useState("");

  const add = () => {
    const parts = draft
      .split(/[\n, ]+/)
      .map((s) => s.trim().toLowerCase())
      .filter(Boolean)
      .map((s) => s.replace(/^\./, ""));
    if (parts.length === 0) return;
    const merged = [...values];
    for (const p of parts) {
      if (!merged.includes(p)) merged.push(p);
    }
    onChange(merged);
    setDraft("");
  };

  const remove = (value: string) => onChange(values.filter((v) => v !== value));

  const toneClasses =
    tone === "direct"
      ? "bg-success-container/35 text-success"
      : tone === "proxy"
        ? "bg-primary-container/35 text-primary"
        : "bg-error-container/35 text-error";

  return (
    <div className="rounded-3xl bg-surface-container p-5 ring-1 ring-outline-variant/20">
      <div className="flex items-start justify-between gap-4">
        <div>
          <h3 className="text-base font-semibold text-on-surface">{title}</h3>
          <p className="mt-1 text-sm text-on-surface-variant">{description}</p>
        </div>
        <span className={`rounded-full px-3 py-1 text-xs font-medium ${toneClasses}`}>{values.length}</span>
      </div>

      <div className="mt-4 flex gap-3">
        <input
          value={draft}
          onChange={(e) => setDraft(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter") {
              e.preventDefault();
              add();
            }
          }}
          placeholder={placeholder}
          className="min-w-0 flex-1 rounded-2xl bg-surface-container-high px-4 py-3 text-sm text-on-surface outline-none ring-1 ring-outline-variant/30 placeholder:text-on-surface-variant/60 focus:ring-2 focus:ring-primary/60"
        />
        <button
          onClick={add}
          className="rounded-2xl bg-surface-container-highest px-4 py-3 text-sm font-medium text-on-surface transition-colors hover:bg-surface-bright"
        >
          Добавить
        </button>
      </div>

      <div className="mt-4 flex min-h-10 flex-wrap gap-2">
        {values.length === 0 ? (
          <span className="text-sm text-on-surface-variant/70">Список пуст</span>
        ) : (
          values.map((value) => (
            <span
              key={value}
              className="inline-flex items-center gap-2 rounded-full bg-surface-container-high px-3 py-1.5 text-sm text-on-surface"
            >
              <span className="max-w-[260px] truncate">{value}</span>
              <button
                onClick={() => remove(value)}
                className="rounded-full p-0.5 text-on-surface-variant hover:bg-surface-bright hover:text-on-surface"
                aria-label={`Удалить ${value}`}
                title="Удалить"
              >
                <X className="h-3.5 w-3.5" />
              </button>
            </span>
          ))
        )}
      </div>
    </div>
  );
}

function RoutesScreen({
  settings,
  loading,
  saving,
  error,
  notice,
  isConnected,
  onChange,
  onSave,
}: {
  settings: RouteSettings;
  loading: boolean;
  saving: boolean;
  error: string | null;
  notice: string | null;
  isConnected: boolean;
  onChange: (next: RouteSettings) => void;
  onSave: () => void;
}) {
  const modes: { id: RoutingMode; title: string; description: string }[] = [
    {
      id: "all_proxy",
      title: "Весь трафик через VPN",
      description: "Всё идёт в proxy, кроме локальной сети (если включён обход).",
    },
    {
      id: "bypass_ru",
      title: "Обход РФ и локальных сетей",
      description: "Домены .ru, .su, .рф идут напрямую. Остальной мир — через VPN.",
    },
    {
      id: "only_list_proxy",
      title: "Только список через VPN",
      description: "По умолчанию напрямую. Через VPN идут только домены из списка ниже.",
    },
  ];

  return (
    <div className="flex h-full min-h-0 flex-col gap-6">
      <header className="flex flex-wrap items-start justify-between gap-4">
        <div>
          <p className="text-sm font-medium tracking-wide text-primary">Kite</p>
          <h1 className="mt-1 text-3xl font-semibold tracking-tight text-on-surface">Маршруты</h1>
          <p className="mt-2 text-sm text-on-surface-variant">
            Раздельное туннелирование: правила формируются в route.rules (sing-box 1.14+).
          </p>
        </div>
        <div className="flex items-center gap-3">
          {isConnected && (
            <span className="hidden rounded-full bg-success-container/40 px-4 py-2 text-sm text-success md:inline-flex">
              VPN подключён — изменения применятся автоматически
            </span>
          )}
          <button
            onClick={onSave}
            disabled={saving || loading}
            className="inline-flex items-center gap-2 rounded-full bg-primary px-5 py-3 text-sm font-semibold text-on-primary transition-all hover:brightness-110 disabled:opacity-60"
          >
            {saving ? <Loader2 className="h-4 w-4 animate-spin" /> : <CheckCircle2 className="h-4 w-4" />}
            {saving ? "Применяем..." : "Сохранить и применить"}
          </button>
        </div>
      </header>

      {notice && (
        <div className="rounded-2xl bg-success-container/35 px-4 py-3 text-sm text-success ring-1 ring-success/20">
          {notice}
        </div>
      )}
      {error && (
        <div className="rounded-2xl bg-error-container/40 px-4 py-3 text-sm text-on-error-container ring-1 ring-error/20">
          {error}
        </div>
      )}

      <div className="min-h-0 flex-1 overflow-y-auto pr-1">
        <div className="space-y-5">
          <section className="rounded-3xl bg-surface-container p-5 ring-1 ring-outline-variant/20">
            <h2 className="text-lg font-semibold text-on-surface">Режим маршрутизации</h2>
            <p className="mt-1 text-sm text-on-surface-variant">
              Выберите, какой трафик по умолчанию идёт через VPN.
            </p>
            <div className="mt-4 grid grid-cols-1 gap-3 xl:grid-cols-3">
              {modes.map((mode) => {
                const active = settings.mode === mode.id;
                return (
                  <button
                    key={mode.id}
                    onClick={() => onChange({ ...settings, mode: mode.id })}
                    className={`rounded-3xl p-4 text-left transition-all ${
                      active
                        ? "bg-primary-container/35 ring-2 ring-primary/70"
                        : "bg-surface-container-high ring-1 ring-outline-variant/20 hover:bg-surface-bright"
                    }`}
                  >
                    <div className="flex items-start justify-between gap-3">
                      <span className="text-sm font-semibold text-on-surface">{mode.title}</span>
                      {active && <CheckCircle2 className="h-5 w-5 shrink-0 text-primary" />}
                    </div>
                    <p className="mt-2 text-sm leading-6 text-on-surface-variant">{mode.description}</p>
                  </button>
                );
              })}
            </div>
          </section>

          <section className="rounded-3xl bg-surface-container p-5 ring-1 ring-outline-variant/20">
            <h2 className="text-lg font-semibold text-on-surface">Быстрые переключатели</h2>
            <div className="mt-4 space-y-4">
              <div className="flex items-center justify-between gap-4 rounded-2xl bg-surface-container-high px-4 py-4">
                <div>
                  <p className="text-sm font-medium text-on-surface">Обход локальной сети</p>
                  <p className="mt-1 text-sm text-on-surface-variant">
                    Локальные/приватные IP (ip_is_private) всегда идут напрямую.
                  </p>
                </div>
                <Switch
                  checked={settings.bypassPrivate}
                  onChange={(v) => onChange({ ...settings, bypassPrivate: v })}
                />
              </div>
              <div className="flex items-center justify-between gap-4 rounded-2xl bg-surface-container-high px-4 py-4">
                <div>
                  <p className="text-sm font-medium text-on-surface">Блокировать QUIC (UDP 443)</p>
                  <p className="mt-1 text-sm text-on-surface-variant">
                    Помогает YouTube и некоторым сервисам работать стабильнее через TCP.
                  </p>
                </div>
                <Switch
                  checked={settings.blockQuic}
                  onChange={(v) => onChange({ ...settings, blockQuic: v })}
                />
              </div>
            </div>
          </section>

          <section className="space-y-4">
            <div className="flex items-end justify-between gap-4">
              <div>
                <h2 className="text-lg font-semibold text-on-surface">Пользовательские правила</h2>
                <p className="mt-1 text-sm text-on-surface-variant">
                  Домены/суффиксы (example.com) или IP/CIDR (1.2.3.4, 10.0.0.0/24). Правила применяются поверх выбранного режима.
                </p>
              </div>
            </div>

            <div className="grid grid-cols-1 gap-4 2xl:grid-cols-3">
              <RuleListEditor
                title="Напрямую (Direct)"
                description="Эти адреса всегда идут в обход VPN."
                placeholder="например, bank.ru"
                values={settings.directRules}
                onChange={(directRules) => onChange({ ...settings, directRules })}
                tone="direct"
              />
              <RuleListEditor
                title="Через VPN (Proxy)"
                description="Эти адреса всегда идут через VPN."
                placeholder="например, youtube.com"
                values={settings.proxyRules}
                onChange={(proxyRules) => onChange({ ...settings, proxyRules })}
                tone="proxy"
              />
              <RuleListEditor
                title="Блокировать (Block)"
                description="Эти адреса будут отклоняться."
                placeholder="например, ads.example.com"
                values={settings.blockRules}
                onChange={(blockRules) => onChange({ ...settings, blockRules })}
                tone="block"
              />
            </div>
          </section>
        </div>
      </div>
    </div>
  );
}

function SettingsScreen({
  settings,
  loading,
  saving,
  error,
  notice,
  palette,
  isConnected,
  tunCapabilityGranted,
  grantingTun,
  onChange,
  onSave,
  onRefreshPalette,
  onGrantTunCapabilities,
  onRefreshTunCapability,
}: {
  settings: AppSettings;
  loading: boolean;
  saving: boolean;
  error: string | null;
  notice: string | null;
  palette: PalettePayload | null;
  isConnected: boolean;
  tunCapabilityGranted: boolean | null;
  grantingTun: boolean;
  onChange: (next: AppSettings) => void;
  onSave: () => void;
  onRefreshPalette: () => void;
  onGrantTunCapabilities: () => void;
  onRefreshTunCapability: () => void;
}) {
  const modeOptions: { id: ThemeMode; label: string }[] = [
    { id: "dark", label: "Тёмная" },
    { id: "light", label: "Светлая" },
    { id: "system", label: "Как в системе" },
  ];

  return (
    <div className="flex h-full min-h-0 flex-col gap-6">
      <header className="flex flex-wrap items-start justify-between gap-4">
        <div>
          <p className="text-sm font-medium tracking-wide text-primary">Kite</p>
          <h1 className="mt-1 text-3xl font-semibold tracking-tight text-on-surface">Настройки</h1>
          <p className="mt-2 text-sm text-on-surface-variant">
            Material You, интеграция с Noctalia и параметры ядра sing-box.
          </p>
        </div>
        <button
          onClick={onSave}
          disabled={saving || loading}
          className="inline-flex items-center gap-2 rounded-full bg-primary px-5 py-3 text-sm font-semibold text-on-primary transition-colors duration-150 hover:brightness-110 disabled:opacity-60"
        >
          {saving ? <Loader2 className="h-4 w-4 animate-spin" /> : <CheckCircle2 className="h-4 w-4" />}
          {saving ? "Сохраняем..." : "Сохранить настройки"}
        </button>
      </header>

      {notice && (
        <div className="rounded-2xl bg-success-container/35 px-4 py-3 text-sm text-success ring-1 ring-success/20">
          {notice}
        </div>
      )}
      {error && (
        <div className="rounded-2xl bg-error-container/40 px-4 py-3 text-sm text-on-error-container ring-1 ring-error/20">
          {error}
        </div>
      )}

      <div className="min-h-0 flex-1 overflow-y-auto pr-1">
        <div className="space-y-5">
          <section className="rounded-3xl bg-surface-container p-5 ring-1 ring-outline-variant/20">
            <div className="flex flex-wrap items-start justify-between gap-4">
              <div>
                <h2 className="text-lg font-semibold text-on-surface">Внешний вид и Material You</h2>
                <p className="mt-1 text-sm text-on-surface-variant">
                  Kite читает живую палитру Noctalia Shell напрямую (GTK, Kitty или community) и обновляется автоматически.
                  Seed-цвет используется для ручного режима и как fallback.
                </p>
              </div>
              <button
                onClick={onRefreshPalette}
                className="inline-flex items-center gap-2 rounded-full bg-surface-container-high px-4 py-2.5 text-sm font-medium text-on-surface ring-1 ring-outline-variant/20 transition-colors hover:bg-surface-bright"
              >
                <RefreshCw className="h-4 w-4" />
                Обновить палитру
              </button>
            </div>

            <div className="mt-5 space-y-5">
              <div>
                <p className="mb-2 text-sm font-medium text-on-surface">Источник палитры</p>
                <div className="inline-flex flex-wrap gap-2 rounded-2xl bg-surface-container-high p-1 ring-1 ring-outline-variant/20">
                  <button
                    onClick={() => onChange({ ...settings, themeSource: "auto" })}
                    className={`rounded-xl px-4 py-2.5 text-sm font-medium transition-colors ${
                      settings.themeSource === "auto"
                        ? "bg-secondary-container text-on-secondary-container"
                        : "text-on-surface-variant hover:text-on-surface"
                    }`}
                  >
                    Noctalia / Система (Авто)
                  </button>
                  <button
                    onClick={() => onChange({ ...settings, themeSource: "manual" })}
                    className={`rounded-xl px-4 py-2.5 text-sm font-medium transition-colors ${
                      settings.themeSource === "manual"
                        ? "bg-secondary-container text-on-secondary-container"
                        : "text-on-surface-variant hover:text-on-surface"
                    }`}
                  >
                    Свой цвет (Seed Color)
                  </button>
                </div>
                <p className="mt-2 break-words text-xs text-on-surface-variant">
                  Текущий источник: {palette?.source ? palette.source : "по умолчанию"}
                </p>
              </div>

              <div className="grid grid-cols-1 gap-5 xl:grid-cols-[1fr_auto]">
                <div>
                  <p className="mb-2 text-sm font-medium text-on-surface">Seed-цвет (для ручного режима и fallback)</p>
                  <div className="flex flex-wrap items-center gap-3">
                    <label className="relative flex h-12 w-14 cursor-pointer items-center justify-center overflow-hidden rounded-2xl ring-1 ring-outline-variant/30">
                      <input
                        type="color"
                        value={normalizeHex(settings.seedColor)}
                        onChange={(e) => onChange({ ...settings, seedColor: normalizeHex(e.target.value), themeSource: "manual" })}
                        className="absolute inset-0 h-full w-full cursor-pointer border-0 bg-transparent p-0"
                        aria-label="Выбрать seed-цвет"
                      />
                    </label>
                    <input
                      value={settings.seedColor}
                      onChange={(e) => onChange({ ...settings, seedColor: e.target.value, themeSource: "manual" })}
                      placeholder="#A8C7FA"
                      className="w-40 rounded-2xl bg-surface-container-high px-4 py-3 text-sm text-on-surface outline-none ring-1 ring-outline-variant/30 placeholder:text-on-surface-variant/60 focus:ring-2 focus:ring-primary/60"
                    />
                    <span className="text-xs text-on-surface-variant">При выборе цвета включается ручной режим</span>
                  </div>

                  <div className="mt-4">
                    <p className="mb-2 text-sm font-medium text-on-surface">Пресеты MD3</p>
                    <div className="flex flex-wrap gap-3">
                      {THEME_PRESETS.map((color) => {
                        const selected = normalizeHex(settings.seedColor) === normalizeHex(color);
                        return (
                          <button
                            key={color}
                            onClick={() => onChange({ ...settings, seedColor: color, themeSource: "manual" })}
                            className={`flex h-11 w-11 items-center justify-center rounded-full ring-2 transition-transform ${selected ? "ring-primary scale-105" : "ring-outline-variant/30 hover:scale-105"}`}
                            style={{ backgroundColor: color }}
                            title={color}
                            aria-label={`Пресет ${color}`}
                          >
                            {selected && <CheckCircle2 className="h-5 w-5 text-[#062e6f]" />}
                          </button>
                        );
                      })}
                    </div>
                  </div>
                </div>

                <div className="min-w-[260px]">
                  <p className="mb-2 text-sm font-medium text-on-surface">Режим темы</p>
                  <div className="flex flex-col gap-2">
                    {modeOptions.map((opt) => {
                      const active = settings.themeMode === opt.id;
                      return (
                        <button
                          key={opt.id}
                          onClick={() => onChange({ ...settings, themeMode: opt.id })}
                          className={`rounded-2xl px-4 py-3 text-left text-sm font-medium transition-colors ${
                            active
                              ? "bg-secondary-container text-on-secondary-container"
                              : "bg-surface-container-high text-on-surface-variant ring-1 ring-outline-variant/20 hover:bg-surface-bright hover:text-on-surface"
                          }`}
                        >
                          {opt.label}
                        </button>
                      );
                    })}
                  </div>
                </div>
              </div>
            </div>
          </section>

          <section className="rounded-3xl bg-surface-container p-5 ring-1 ring-outline-variant/20">
            <h2 className="text-lg font-semibold text-on-surface">Сеть и ядро</h2>
            <p className="mt-1 text-sm text-on-surface-variant">
              Параметры применяются при следующем подключении (или после переподключения).
            </p>

            <div className="mt-5 grid grid-cols-1 gap-4 xl:grid-cols-2">
              <div className="rounded-2xl bg-surface-container-high p-4">
                <p className="text-sm font-medium text-on-surface">Порт mixed (системный прокси)</p>
                <p className="mt-1 text-sm text-on-surface-variant">Локальный inbound для режима «Системный прокси».</p>
                <input
                  type="number"
                  min={1}
                  max={65535}
                  value={settings.mixedPort}
                  onChange={(e) => onChange({ ...settings, mixedPort: Number(e.target.value || 2080) })}
                  className="mt-3 w-40 rounded-2xl bg-surface-container px-4 py-3 text-sm text-on-surface outline-none ring-1 ring-outline-variant/30 focus:ring-2 focus:ring-primary/60"
                />
              </div>

              <div className="rounded-2xl bg-surface-container-high p-4">
                <p className="text-sm font-medium text-on-surface">Стек TUN</p>
                <p className="mt-1 text-sm text-on-surface-variant">Влияет на обработку TCP/UDP в режиме TUN.</p>
                <div className="mt-3 flex flex-wrap gap-2">
                  {([
                    { id: "gvisor", label: "gVisor" },
                    { id: "mixed", label: "Mixed" },
                    { id: "system", label: "System" },
                  ] as const).map((opt) => {
                    const active = settings.tunStack === opt.id;
                    return (
                      <button
                        key={opt.id}
                        onClick={() => onChange({ ...settings, tunStack: opt.id })}
                        className={`rounded-full px-4 py-2 text-sm font-medium transition-colors ${
                          active
                            ? "bg-secondary-container text-on-secondary-container"
                            : "bg-surface-container text-on-surface-variant ring-1 ring-outline-variant/20 hover:bg-surface-bright hover:text-on-surface"
                        }`}
                      >
                        {opt.label}
                      </button>
                    );
                  })}
                </div>
              </div>
            </div>

            <div className="mt-4 flex items-center justify-between gap-4 rounded-2xl bg-surface-container-high px-4 py-4">
              <div>
                <p className="text-sm font-medium text-on-surface">Автозапуск подключения при старте Kite</p>
                <p className="mt-1 text-sm text-on-surface-variant">
                  При запуске приложение попробует подключиться к последнему серверу (если он сохранён).
                </p>
              </div>
              <Switch
                checked={settings.autoConnect}
                onChange={(v) => onChange({ ...settings, autoConnect: v })}
              />
            </div>

            <div className="mt-4 flex items-center justify-between gap-4 rounded-2xl bg-surface-container-high px-4 py-4">
              <div>
                <p className="text-sm font-medium text-on-surface">Автообновление подписок (каждые 3 часа)</p>
                <p className="mt-1 text-sm text-on-surface-variant">
                  Пока Kite запущен, подписки будут обновляться в фоне. Можно обновить вручную из трея.
                </p>
              </div>
              <Switch
                checked={settings.autoUpdateSubscriptions}
                onChange={(v) => onChange({ ...settings, autoUpdateSubscriptions: v })}
              />
            </div>

            <div className="mt-4 rounded-2xl bg-surface-container-high px-4 py-4">
              <div className="flex flex-wrap items-start justify-between gap-4">
                <div className="min-w-0">
                  <p className="text-sm font-medium text-on-surface">Права TUN (cap_net_admin)</p>
                  <p className="mt-1 text-sm text-on-surface-variant">
                    Если права выданы для <span className="font-mono text-[12px]">/usr/bin/sing-box</span>, режим TUN запускается без пароля (без pkexec).
                    Выдача прав выполняется один раз через системное окно polkit.
                  </p>
                </div>
                <div className="flex items-center gap-2">
                  <button
                    onClick={onRefreshTunCapability}
                    className="inline-flex items-center gap-2 rounded-full bg-surface-container px-3 py-2 text-sm font-medium text-on-surface-variant ring-1 ring-outline-variant/20 transition-colors hover:bg-surface-bright hover:text-on-surface"
                    title="Проверить статус прав"
                  >
                    <RefreshCw className="h-4 w-4" />
                    Проверить
                  </button>
                  {tunCapabilityGranted ? (
                    <span className="inline-flex items-center gap-2 rounded-full bg-success-container/50 px-4 py-2 text-sm font-medium text-success ring-1 ring-success/20">
                      <CheckCircle2 className="h-4 w-4" />
                      Права TUN активны (без пароля)
                    </span>
                  ) : (
                    <button
                      onClick={onGrantTunCapabilities}
                      disabled={grantingTun}
                      className="inline-flex items-center gap-2 rounded-full bg-primary px-4 py-2.5 text-sm font-semibold text-on-primary transition-colors hover:brightness-110 disabled:opacity-60"
                    >
                      {grantingTun ? <Loader2 className="h-4 w-4 animate-spin" /> : <Power className="h-4 w-4" />}
                      {grantingTun ? "Выдаём права..." : "Выдать права TUN (без пароля)"}
                    </button>
                  )}
                </div>
              </div>
              {tunCapabilityGranted === false && (
                <p className="mt-3 text-xs text-on-surface-variant">
                  Сейчас при запуске TUN Kite будет использовать pkexec как запасной вариант (с запросом пароля).
                </p>
              )}
            </div>

            {isConnected && (
              <p className="mt-4 text-xs text-on-surface-variant">
                VPN сейчас подключён. Изменения порта/стека применятся при следующем подключении.
              </p>
            )}
          </section>
        </div>
      </div>
    </div>
  );
}

function LogsScreen({
  logs,
  onClear,
}: {
  logs: LogEntry[];
  onClear: () => void;
}) {
  const [filter, setFilter] = useState<"ALL" | LogLevel>("ALL");
  const [autoScroll, setAutoScroll] = useState(true);
  const [query, setQuery] = useState("");
  const [containerEl, setContainerEl] = useState<HTMLDivElement | null>(null);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return logs.filter((l) => {
      if (filter !== "ALL" && l.level !== filter) return false;
      if (q && !`${l.level} ${l.source} ${l.message}`.toLowerCase().includes(q)) return false;
      return true;
    });
  }, [logs, filter, query]);

  useEffect(() => {
    if (!autoScroll || !containerEl) return;
    containerEl.scrollTop = containerEl.scrollHeight;
  }, [filtered, autoScroll, containerEl]);

  const copyLogs = async () => {
    const text = filtered
      .map((l) => `[${new Date(l.ts).toLocaleTimeString("ru-RU")}] [${l.level}] ${l.message}`)
      .join("\n");
    try {
      await navigator.clipboard.writeText(text);
    } catch {
      // ignore
    }
  };

  const levelBadge = (level: LogLevel) => {
    switch (level) {
      case "ERROR":
        return "bg-error-container/50 text-error";
      case "WARN":
        return "bg-tertiary-container/60 text-tertiary";
      case "DEBUG":
        return "bg-surface-container-highest text-on-surface-variant";
      default:
        return "bg-primary-container/40 text-primary";
    }
  };

  return (
    <div className="flex h-full min-h-0 flex-col gap-6">
      <header className="flex flex-wrap items-start justify-between gap-4">
        <div>
          <p className="text-sm font-medium tracking-wide text-primary">Kite</p>
          <h1 className="mt-1 text-3xl font-semibold tracking-tight text-on-surface">Логи</h1>
          <p className="mt-2 text-sm text-on-surface-variant">
            Вывод sing-box в реальном времени. Помогает диагностировать подключение.
          </p>
        </div>
        <div className="flex flex-wrap items-center gap-3">
          <button
            onClick={copyLogs}
            className="inline-flex items-center gap-2 rounded-full bg-surface-container-high px-4 py-2.5 text-sm font-medium text-on-surface ring-1 ring-outline-variant/20 transition-colors hover:bg-surface-bright"
          >
            <Copy className="h-4 w-4" />
            Копировать
          </button>
          <button
            onClick={onClear}
            className="inline-flex items-center gap-2 rounded-full bg-surface-container-high px-4 py-2.5 text-sm font-medium text-on-surface ring-1 ring-outline-variant/20 transition-colors hover:bg-surface-bright"
          >
            <Trash2 className="h-4 w-4" />
            Очистить
          </button>
        </div>
      </header>

      <div className="flex flex-wrap items-center gap-3 rounded-3xl bg-surface-container-low p-4 ring-1 ring-outline-variant/15">
        <div className="flex flex-wrap items-center gap-2">
          <span className="mr-2 text-xs font-medium uppercase tracking-wider text-on-surface-variant/80">Уровень</span>
          {(["ALL", "INFO", "WARN", "ERROR", "DEBUG"] as const).map((lvl) => {
            const active = filter === lvl;
            return (
              <button
                key={lvl}
                onClick={() => setFilter(lvl)}
                className={`rounded-full px-4 py-2 text-sm font-medium transition-colors ${
                  active
                    ? "bg-secondary-container text-on-secondary-container"
                    : "bg-surface-container text-on-surface-variant ring-1 ring-outline-variant/20 hover:bg-surface-container-high hover:text-on-surface"
                }`}
              >
                {lvl === "ALL" ? "Все" : lvl}
              </button>
            );
          })}
        </div>
        <div className="ml-auto flex flex-wrap items-center gap-3">
          <input
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="Фильтр по тексту..."
            className="w-64 rounded-full bg-surface-container px-4 py-2.5 text-sm text-on-surface outline-none ring-1 ring-outline-variant/30 placeholder:text-on-surface-variant/60 focus:ring-2 focus:ring-primary/60"
          />
          <label className="inline-flex cursor-pointer items-center gap-2 rounded-full bg-surface-container px-4 py-2.5 text-sm text-on-surface-variant ring-1 ring-outline-variant/20">
            <input
              type="checkbox"
              checked={autoScroll}
              onChange={(e) => setAutoScroll(e.target.checked)}
              className="accent-[var(--color-primary)]"
            />
            Автопрокрутка
          </label>
        </div>
      </div>

      <div className="min-h-0 flex-1 overflow-hidden rounded-3xl bg-surface-container ring-1 ring-outline-variant/20">
        <div
          ref={setContainerEl}
          className="h-full overflow-auto p-4 font-mono text-[12px] leading-6"
        >
          {filtered.length === 0 ? (
            <div className="flex h-full min-h-[220px] items-center justify-center text-sm text-on-surface-variant">
              {logs.length === 0
                ? "Логов пока нет. Запустите подключение, чтобы увидеть вывод sing-box."
                : "По текущему фильтру записей нет."}
            </div>
          ) : (
            <div className="space-y-1.5">
              {filtered.map((entry) => (
                <div key={entry.id} className="flex items-start gap-3 rounded-xl px-2 py-1.5 hover:bg-surface-container-high/60">
                  <span className="w-20 shrink-0 pt-0.5 text-[11px] text-on-surface-variant/80">
                    {new Date(entry.ts).toLocaleTimeString("ru-RU")}
                  </span>
                  <span className={`mt-0.5 inline-flex w-14 shrink-0 items-center justify-center rounded-full px-2 py-0.5 text-[10px] font-semibold ${levelBadge(entry.level)}`}>
                    {entry.level}
                  </span>
                  <span className="min-w-0 whitespace-pre-wrap break-words text-on-surface/90">
                    {entry.message}
                  </span>
                </div>
              ))}
            </div>
          )}
        </div>
      </div>
      <div className="flex items-center justify-between text-xs text-on-surface-variant/80">
        <span>Записей: {filtered.length} / {logs.length}</span>
        <span>Источник: sing-box (stdout/stderr)</span>
      </div>
    </div>
  );
}


export default function App() {
  const [activeTab, setActiveTab] = useState<TabId>("proxy");
  const [autoConnectTried, setAutoConnectTried] = useState(false);
  const [snapshot, setSnapshot] = useState<StoreSnapshot>({ subscriptions: [], servers: [] });
  const [loading, setLoading] = useState(true);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [actionNotice, setActionNotice] = useState<string | null>(null);
  const [busyAction, setBusyAction] = useState<string | null>(null);
  const [addSubModalOpen, setAddSubModalOpen] = useState(false);
  const [prefillSubscriptionName, setPrefillSubscriptionName] = useState("");
  const [prefillSubscriptionUrl, setPrefillSubscriptionUrl] = useState("");

  const [connectionState, setConnectionState] = useState<"disconnected" | "connecting" | "connected">("disconnected");
  const [connectedServerId, setConnectedServerId] = useState<string | null>(null);
  const [connectedMode, setConnectedMode] = useState<ProxyMode>("tun");
  const [connectionError, setConnectionError] = useState<string | null>(null);

  const [logs, setLogs] = useState<LogEntry[]>([]);

  const [routeSettings, setRouteSettings] = useState<RouteSettings>(DEFAULT_ROUTE_SETTINGS);
  const [routeLoading, setRouteLoading] = useState(true);
  const [routeSaving, setRouteSaving] = useState(false);
  const [routeError, setRouteError] = useState<string | null>(null);
  const [routeNotice, setRouteNotice] = useState<string | null>(null);

  const [appSettings, setAppSettings] = useState<AppSettings>(DEFAULT_APP_SETTINGS);
  const [settingsLoading, setSettingsLoading] = useState(true);
  const [settingsSaving, setSettingsSaving] = useState(false);
  const [settingsError, setSettingsError] = useState<string | null>(null);
  const [settingsNotice, setSettingsNotice] = useState<string | null>(null);
  const [palette, setPalette] = useState<PalettePayload | null>(null);
  const [tunCapabilityGranted, setTunCapabilityGranted] = useState<boolean | null>(null);
  const [grantingTun, setGrantingTun] = useState(false);

  const appendLog = (entry: Omit<LogEntry, "id">) => {
    setLogs((prev) => {
      const next = [...prev, { ...entry, id: `${entry.ts}-${Math.random().toString(36).slice(2, 8)}` }];
      return next.length > 1500 ? next.slice(next.length - 1500) : next;
    });
  };

  const reload = async () => {
    try {
      const next = await loadStore();
      setSnapshot(next);
      setLoadError(null);
    } catch (err) {
      setLoadError(friendlyError(err));
    }
  };

  useEffect(() => {
    let cancelled = false;
    (async () => {
      setLoading(true);
      try {
        const next = await loadStore();
        if (!cancelled) {
          setSnapshot(next);
          setLoadError(null);
        }
      } catch (err) {
        if (!cancelled) setLoadError(friendlyError(err));
      } finally {
        if (!cancelled) setLoading(false);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, []);

  useEffect(() => {
    let cancelled = false;
    (async () => {
      setRouteLoading(true);
      try {
        const rs = await invoke<RouteSettings>("get_route_settings");
        if (!cancelled) {
          setRouteSettings(rs);
          setRouteError(null);
        }
      } catch (err) {
        if (!cancelled) setRouteError(friendlyError(err));
      } finally {
        if (!cancelled) setRouteLoading(false);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, []);

  useEffect(() => {
    let cancelled = false;
    (async () => {
      setSettingsLoading(true);
      try {
        const [s, p, tunCap] = await Promise.all([
          invoke<AppSettings>("get_settings"),
          invoke<PalettePayload>("get_system_palette").catch(() => null),
          invoke<boolean>("get_tun_capability_status").catch(() => false),
        ]);
        if (cancelled) return;
        setAppSettings(s);
        setPalette(p);
        setTunCapabilityGranted(Boolean(tunCap));
        applyTheme({
          source: s.themeSource,
          seedColor: s.seedColor,
          mode: s.themeMode,
        }, p);
        if (s.lastMode === "tun" || s.lastMode === "system") {
          setConnectedMode(s.lastMode);
        }
        setSettingsError(null);
      } catch (err) {
        if (!cancelled) setSettingsError(friendlyError(err));
      } finally {
        if (!cancelled) setSettingsLoading(false);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, []);

  useEffect(() => {
    const activePalette = appSettings.themeSource === "auto" ? palette : null;
    applyTheme({ source: appSettings.themeSource, seedColor: appSettings.seedColor, mode: appSettings.themeMode }, activePalette);
  }, [appSettings.themeSource, appSettings.seedColor, appSettings.themeMode, palette]);

  useEffect(() => {
    if (appSettings.themeMode !== "system") return;
    const m = window.matchMedia?.("(prefers-color-scheme: dark)");
    if (!m) return;
    const handler = () => {
      const activePalette = appSettings.themeSource === "auto" ? palette : null;
      applyTheme({ source: appSettings.themeSource, seedColor: appSettings.seedColor, mode: "system" }, activePalette);
    };
    m.addEventListener?.("change", handler);
    return () => m.removeEventListener?.("change", handler);
  }, [appSettings.themeMode, appSettings.themeSource, appSettings.seedColor, palette]);

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    (async () => {
      const off = await listen<PalettePayload>("theme-palette-updated", (event) => {
        setPalette(event.payload);
      });
      if (cancelled) { off(); return; }
      unlisten = off;
    })();
    return () => { cancelled = true; if (unlisten) unlisten(); };
  }, []);

  // Sync with tray actions / background updates
  useEffect(() => {
    let cancelled = false;
    const unsubs: Array<() => void> = [];
    (async () => {
      const offStatus = await listen<{ connected: boolean; serverId?: string | null; serverName?: string | null; mode?: string | null }>(
        "vpn-status-changed",
        (event) => {
          const p = event.payload;
          if (p.connected) {
            setConnectionState("connected");
            setConnectedServerId(p.serverId ?? null);
            if (p.mode === "tun" || p.mode === "system") setConnectedMode(p.mode);
          } else {
            setConnectionState("disconnected");
            setConnectedServerId(null);
            if (p.mode === "tun" || p.mode === "system") setConnectedMode(p.mode);
          }
        },
      );
      if (cancelled) { offStatus(); return; }
      unsubs.push(offStatus);

      const offStore = await listen<StoreSnapshot>("store-updated", (event) => {
        if (event.payload && Array.isArray(event.payload.servers)) {
          setSnapshot(event.payload);
        }
      });
      if (cancelled) { offStore(); return; }
      unsubs.push(offStore);

      const offRoutes = await listen<RouteSettings>("route-settings-changed", (event) => {
        if (event.payload && event.payload.mode) {
          setRouteSettings(event.payload);
        }
      });
      if (cancelled) { offRoutes(); return; }
      unsubs.push(offRoutes);
    })();
    return () => { cancelled = true; for (const u of unsubs) u(); };
  }, []);

  useEffect(() => {
    if (autoConnectTried) return;
    if (settingsLoading || loading) return;
    if (!appSettings.autoConnect) {
      setAutoConnectTried(true);
      return;
    }
    if (connectionState !== "disconnected") return;

    const server =
      snapshot.servers.find((s) => s.id === appSettings.lastServerId) ??
      snapshot.servers[0];
    if (!server) {
      setAutoConnectTried(true);
      return;
    }
    const mode = (appSettings.lastMode === "tun" || appSettings.lastMode === "system")
      ? appSettings.lastMode
      : "system";
    setAutoConnectTried(true);
    void handleConnect(server, mode);
  }, [autoConnectTried, settingsLoading, loading, appSettings.autoConnect, appSettings.lastServerId, appSettings.lastMode, snapshot.servers, connectionState]);

  useEffect(() => {
    let cancelled = false;
    let unlistenLogs: (() => void) | undefined;
    let unlistenExit: (() => void) | undefined;

    const setup = async () => {
      const offLogs = await listen<LogEntry>("singbox-log", (event) => {
        const p = event.payload;
        if (!p || typeof p.message !== "string") return;
        const level = (p.level as LogLevel) || "INFO";
        appendLog({
          ts: typeof p.ts === "number" ? p.ts : Date.now(),
          level,
          source: p.source || "sing-box",
          message: p.message,
        });
      });

      if (cancelled) {
        offLogs();
        return;
      }
      unlistenLogs = offLogs;

      const offExit = await listen("singbox-exited", () => {
        setConnectionState("disconnected");
        setConnectedServerId(null);
      });

      if (cancelled) {
        offExit();
        unlistenLogs?.();
        unlistenLogs = undefined;
        return;
      }
      unlistenExit = offExit;
    };

    void setup();

    return () => {
      cancelled = true;
      if (unlistenLogs) unlistenLogs();
      if (unlistenExit) unlistenExit();
    };
  }, []);

  const clearMessages = () => {
    setActionError(null);
    setActionNotice(null);
  };

  const runAction = async (
    key: string,
    action: () => Promise<StoreSnapshot>,
    successMessage?: string,
  ) => {
    setBusyAction(key);
    setActionError(null);
    setActionNotice(null);
    try {
      const next = await action();
      setSnapshot(next);
      if (successMessage) setActionNotice(successMessage);
      return true;
    } catch (err) {
      setActionError(friendlyError(err));
      return false;
    } finally {
      setBusyAction(null);
    }
  };

  const handleAdd = async (name: string, url: string) => {
    const ok = await runAction(
      "add",
      () => invoke<StoreSnapshot>("add_subscription", { name, url }),
      `Подписка «${name}» добавлена`,
    );
    if (ok) {
      setPrefillSubscriptionUrl("");
      setPrefillSubscriptionName("");
    }
    return ok;
  };

  const handleRefresh = async (id: string) => {
    const sub = snapshot.subscriptions.find((s) => s.id === id);
    const ok = await runAction(
      `refresh:${id}`,
      () => invoke<StoreSnapshot>("refresh_subscription", { id }),
      sub ? `Подписка «${sub.name}» обновлена` : "Подписка обновлена",
    );
    // Backend persists lastError even when refresh fails; pull it in so the card shows it.
    if (!ok) await reload();
  };

  const handleRemove = async (id: string) => {
    const sub = snapshot.subscriptions.find((s) => s.id === id);
    if (!window.confirm(`Удалить подписку «${sub?.name ?? id}» и все её серверы?`)) return;
    await runAction(
      `remove:${id}`,
      () => invoke<StoreSnapshot>("remove_subscription", { id }),
      "Подписка удалена",
    );
  };

  const handleConnect = async (server: Server, mode: ProxyMode) => {
    setConnectionError(null);
    setConnectionState("connecting");
    appendLog({ ts: Date.now(), level: "INFO", source: "app", message: `Подключение к ${server.name} (${mode})...` });
    try {
      await invoke("connect_server", { server, mode });
      setConnectionState("connected");
      setConnectedServerId(server.id);
      setConnectedMode(mode);
    } catch (err) {
      setConnectionState("disconnected");
      setConnectedServerId(null);
      setConnectionError(friendlyError(err));
      appendLog({ ts: Date.now(), level: "ERROR", source: "app", message: `Ошибка подключения: ${friendlyError(err)}` });
    }
  };

  const handleDisconnect = async () => {
    setConnectionError(null);
    try {
      await invoke("disconnect_server");
    } catch (err) {
      setConnectionError(friendlyError(err));
    } finally {
      setConnectionState("disconnected");
      setConnectedServerId(null);
    }
  };

  const handleSaveRouteSettings = async () => {
    setRouteSaving(true);
    setRouteError(null);
    setRouteNotice(null);
    try {
      const saved = await invoke<RouteSettings>("save_route_settings_cmd", { settings: routeSettings });
      setRouteSettings(saved);
      setRouteNotice(
        connectionState === "connected"
          ? "Маршруты сохранены и применены (sing-box перезапущен)."
          : "Маршруты сохранены. Они будут применены при следующем подключении.",
      );
    } catch (err) {
      setRouteError(friendlyError(err));
    } finally {
      setRouteSaving(false);
    }
  };

  const handleSaveSettings = async () => {
    setSettingsSaving(true);
    setSettingsError(null);
    setSettingsNotice(null);
    try {
      const normalized: AppSettings = {
        ...appSettings,
        seedColor: normalizeHex(appSettings.seedColor, DEFAULT_APP_SETTINGS.seedColor),
        mixedPort: Math.min(65535, Math.max(1, Number(appSettings.mixedPort) || 2080)),
      };
      const saved = await invoke<AppSettings>("save_settings", { settings: normalized });
      setAppSettings(saved);
      setSettingsNotice("Настройки сохранены.");
    } catch (err) {
      setSettingsError(friendlyError(err));
    } finally {
      setSettingsSaving(false);
    }
  };

  const handleGrantTunCapabilities = async () => {
    setGrantingTun(true);
    setSettingsError(null);
    setSettingsNotice(null);
    try {
      const granted = await invoke<boolean>("grant_tun_capabilities");
      setTunCapabilityGranted(granted);
      setSettingsNotice(
        granted
          ? "Права cap_net_admin выданы для /usr/bin/sing-box. Режим TUN теперь запускается без пароля."
          : "Команда выполнена, но права не обнаружены. Проверьте пакет sing-box и повторите попытку.",
      );
    } catch (err) {
      setSettingsError(friendlyError(err));
    } finally {
      setGrantingTun(false);
    }
  };

  const handleRefreshTunCapability = async () => {
    try {
      const granted = await invoke<boolean>("get_tun_capability_status");
      setTunCapabilityGranted(granted);
      setSettingsNotice(granted ? "Права TUN активны." : "Права TUN не выданы.");
      setSettingsError(null);
    } catch (err) {
      setSettingsError(friendlyError(err));
    }
  };

  const handleRefreshPalette = async () => {
    try {
      const p = await invoke<PalettePayload>("get_system_palette");
      setPalette(p);
      setSettingsNotice("Палитра обновлена.");
      setSettingsError(null);
    } catch (err) {
      setSettingsError(friendlyError(err));
    }
  };

  const handleImportClipboard = async () => {
    setBusyAction("import");
    setActionError(null);
    setActionNotice(null);
    try {
      let text = "";
      try {
        text = await readClipboardText();
      } catch {
        try {
          text = await navigator.clipboard.readText();
        } catch {
          text = window.prompt("Вставьте ссылку или URL подписки (http/https/vless/vmess/trojan/ss)") ?? "";
        }
      }
      const trimmed = text.trim();
      if (!trimmed) {
        throw new Error("Буфер обмена пуст или доступ к нему запрещён");
      }

      // Smart paste: http(s) URL -> open Add Subscription modal with prefilled URL.
      if (/^https?:\/\//i.test(trimmed)) {
        const suggested = guessSubscriptionName(trimmed);
        setPrefillSubscriptionUrl(trimmed);
        setPrefillSubscriptionName(suggested);
        setActiveTab("subscriptions");
        setAddSubModalOpen(true);
        setActionNotice("Ссылка подписки обнаружена — проверьте название и нажмите «Добавить».");
        return;
      }

      const next = await invoke<StoreSnapshot>("import_link", { link: trimmed });
      setSnapshot(next);
      const added = next.servers.length - snapshot.servers.length;
      setActionNotice(added > 0 ? `Импортировано серверов: ${added}` : "Серверы импортированы");
    } catch (err) {
      setActionError(friendlyError(err));
    } finally {
      setBusyAction(null);
    }
  };

  const handleRefreshStore = async () => {
    setLoading(true);
    await reload();
    setLoading(false);
  };

  return (
    <div className="flex h-full bg-surface text-on-surface">
      <NavigationRail active={activeTab} onSelect={setActiveTab} onOpenSettings={() => setActiveTab("settings")} />
      <main className="min-w-0 flex-1 overflow-hidden bg-surface">
        <div className="mx-auto flex h-full max-w-[1600px] flex-col px-8 py-7">
          {activeTab === "proxy" && (
            <ProxiesScreen
              servers={snapshot.servers}
              subscriptions={snapshot.subscriptions}
              loading={loading}
              error={loadError}
              onRefreshStore={handleRefreshStore}
              mode={connectedMode}
              onModeChange={setConnectedMode}
              connectionState={connectionState}
              connectionError={connectionError}
              connectedServerId={connectedServerId}
              onConnect={handleConnect}
              onDisconnect={handleDisconnect}
            />
          )}
          {activeTab === "subscriptions" && (
            <SubscriptionsScreen
              subscriptions={snapshot.subscriptions}
              onAdd={handleAdd}
              onRefresh={handleRefresh}
              onRemove={handleRemove}
              onImportClipboard={handleImportClipboard}
              onClearMessages={clearMessages}
              actionError={actionError}
              actionNotice={actionNotice}
              busyAction={busyAction}
              loading={loading}
              modalOpen={addSubModalOpen}
              setModalOpen={setAddSubModalOpen}
              prefillName={prefillSubscriptionName}
              prefillUrl={prefillSubscriptionUrl}
              onPrefillConsumed={() => {
                setPrefillSubscriptionName("");
                setPrefillSubscriptionUrl("");
              }}
            />
          )}
          {activeTab === "routes" && (
            <RoutesScreen
              settings={routeSettings}
              loading={routeLoading}
              saving={routeSaving}
              error={routeError}
              notice={routeNotice}
              isConnected={connectionState === "connected"}
              onChange={(next) => {
                setRouteNotice(null);
                setRouteError(null);
                setRouteSettings(next);
              }}
              onSave={() => void handleSaveRouteSettings()}
            />
          )}
          {activeTab === "logs" && (
            <LogsScreen logs={logs} onClear={() => setLogs([])} />
          )}
          {activeTab === "settings" && (
            <SettingsScreen
              settings={appSettings}
              loading={settingsLoading}
              saving={settingsSaving}
              error={settingsError}
              notice={settingsNotice}
              palette={palette}
              isConnected={connectionState === "connected"}
              tunCapabilityGranted={tunCapabilityGranted}
              grantingTun={grantingTun}
              onChange={(next) => {
                setSettingsError(null);
                setSettingsNotice(null);
                setAppSettings(next);
              }}
              onSave={() => void handleSaveSettings()}
              onRefreshPalette={() => void handleRefreshPalette()}
              onGrantTunCapabilities={() => void handleGrantTunCapabilities()}
              onRefreshTunCapability={() => void handleRefreshTunCapability()}
            />
          )}
        </div>
      </main>
    </div>
  );
}
