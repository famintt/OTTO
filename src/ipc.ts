import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export const inTauri = typeof (window as any).__TAURI_INTERNALS__ !== "undefined";

export type Mode = "rule" | "global" | "direct";

export interface Settings {
  revision: number;
  mixed_port: number;
  ctl_port: number;
  mode: Mode;
  sys_proxy: boolean;
  tun: boolean;
  allow_lan: boolean;
  ipv6: boolean;
  autostart: boolean;
  log_level: string;
  test_url: string;
  active_profile: number;
  proxy_selections: Record<string, string>;
  ctl_secret: string;
}

export interface OtterNodeStatus { name: string; port: number; uptime_secs: number; }

export interface OtterStatus {
  running: boolean;
  count: number;
  socks_port: number;
  uptime_secs: number;
  link: string;
  exe: string | null;
  error: string | null;
  nodes: OtterNodeStatus[];
}

export interface CoreStatus {
  running: boolean;
  vpn_active: boolean;
  pid: number | null;
  version: string | null;
  uptime_secs: number;
  ctl_port: number;
  error: string | null;
}

export interface Snapshot {
  up_speed: number;
  down_speed: number;
  up_total: number;
  down_total: number;
  conn_count: number;
  mem_bytes: number;
  started_at: number;
}

export interface ProxyNode {
  name: string;
  kind: string;
  group: string;
  delay: number | null;
  selected: boolean;
  selectable?: boolean;
}

export interface Profile {
  id: number;
  name: string;
  kind: "local" | "remote";
  url: string | null;
  node_count: number;
  updated_at: number;
  nodes?: string[];
  otter_links?: string[];
  /** 订阅是 Clash 配置时保存的原文(仅后端使用) */
  clash_yaml?: string | null;
}

export interface LogLine { ts: number; level: string; msg: string; }
export interface Connection { id: string; host: string; rule: string; chain: string; up: number; down: number; start: number; }

export const defaultSettings: Settings = {
  mixed_port: 7890, ctl_port: 9090, mode: "rule", sys_proxy: false, tun: false,
  allow_lan: false, ipv6: false, autostart: false, log_level: "info", test_url: "https://www.gstatic.com/generate_204",
  active_profile: 0, proxy_selections: {}, revision: 0, ctl_secret: "",
};

const fallback = {
  core_status: { running: false, vpn_active: false, pid: null, version: null, uptime_secs: 0, ctl_port: 9091, error: null } as CoreStatus,
  snapshot: { up_speed: 0, down_speed: 0, up_total: 0, down_total: 0, conn_count: 0, mem_bytes: 0, started_at: 0 } as Snapshot,
  otter_status: { running: false, count: 0, socks_port: 0, uptime_secs: 0, link: "", exe: null, error: null, nodes: [] } as OtterStatus,
};

async function call<T>(cmd: string, args?: Record<string, unknown>, fb?: T): Promise<T> {
  if (!inTauri) {
    if (fb !== undefined) return fb;
    throw new Error("not running inside Tauri");
  }
  return (await invoke(cmd, args)) as T;
}

export const api = {
  coreStatus: () => call<CoreStatus>("core_status", undefined, fallback.core_status),
  coreStart: () => call<CoreStatus>("core_start"),
  coreStop: () => call<CoreStatus>("core_stop"),
  snapshot: () => call<Snapshot>("core_snapshot", undefined, fallback.snapshot),
  settingsGet: () => call<Settings>("settings_get", undefined, defaultSettings),
  settingsSet: (s: Settings) => call<Settings>("settings_set", { settings: s }),
  proxies: () => call<ProxyNode[]>("proxies_list", undefined, []),
  proxySelect: (group: string, name: string) => call<void>("proxy_select", { group, name }),
  coreRestart: () => call<CoreStatus>("core_restart"),
  proxyDelay: (group?: string) => call<ProxyNode[]>("proxy_delay", { group }, []),
  proxyDelayOne: (group: string, name: string) => call<number | null>("proxy_delay_one", { group, name }, null),
  profiles: () => call<Profile[]>("profiles_list", undefined, []),
  profileAdd: (link: string) => call<Profile>("profile_add", { link }),
  profileRefresh: (id: number) => call<Profile>("profile_refresh", { id }),
  profileActivate: (id: number) => call<void>("profile_activate", { id }),
  profileDelete: (id: number) => call<void>("profile_delete", { id }),
  nodes: () => call<ProxyNode[]>("nodes_list", undefined, []),
  connections: () => call<Connection[]>("connections_list", undefined, []),
  connectionClose: (id: string) => call<void>("connection_close", { id }),
  connectionsCloseAll: () => call<void>("connections_close_all"),
  rules: () => call<string[]>("rules_list", undefined, []),
  logs: (limit = 200) => call<LogLine[]>("logs_tail", { limit }, []),
  sysProxy: (on: boolean) => call<void>("sysproxy_set", { on }),
  /** Android 首次开启 VPN 会弹系统授权窗口；桌面端是空操作 */
  vpnConsent: () => call<void>("vpn_consent", undefined, undefined),
  lanIp: () => call<string>("lan_ip", undefined, "127.0.0.1"),
  appInfo: () => call<{ version: string; work_dir: string; core: string | null; core_version: string | null }>(
    "app_info", undefined, { version: "1.7.0", work_dir: "", core: null, core_version: null },
  ),
  corePathInfo: () => call<string | null>("core_path_info", undefined, null),
  otterStatus: () => call<OtterStatus>("otter_status", undefined, fallback.otter_status),
  otterExe: () => call<string | null>("otter_exe", undefined, null),
};

export function on<T>(event: string, cb: (payload: T) => void): Promise<UnlistenFn | null> {
  if (!inTauri) return Promise.resolve(null);
  return listen<T>(event, (e) => cb(e.payload));
}

export function fmtBytes(n: number, perSec = false): { v: string; unit: string } {
  if (!n || n < 1) return { v: "0", unit: perSec ? "B/s" : "B" };
  const units = ["B", "KB", "MB", "GB", "TB"];
  let i = 0;
  let x = n;
  while (x >= 1024 && i < units.length - 1) { x /= 1024; i++; }
  return { v: x >= 100 ? x.toFixed(0) : x.toFixed(2), unit: units[i] + (perSec ? "/s" : "") };
}

export function fmtDuration(secs: number): string {
  if (!secs) return "--:--:--";
  const h = Math.floor(secs / 3600);
  const m = Math.floor((secs % 3600) / 60);
  const s = secs % 60;
  return [h, m, s].map((v) => String(v).padStart(2, "0")).join(":");
}
