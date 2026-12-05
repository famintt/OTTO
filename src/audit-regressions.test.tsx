import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { api, defaultSettings, on, type CoreStatus, type Profile, type Snapshot, type Settings as AppSettings } from "./ipc";
import Settings from "./pages/Settings";
import Home from "./pages/Home";
import Profiles from "./pages/Profiles";
import Logs from "./pages/Logs";
import App from "./App";

vi.mock("./ipc", async (original) => {
  const actual = await original<typeof import("./ipc")>();
  return {
    ...actual,
    on: vi.fn(),
    api: Object.fromEntries(Object.keys(actual.api).map((key) => [key, vi.fn()])),
  };
});

const savedSettings = (patch: Partial<AppSettings> = {}): AppSettings => ({ ...defaultSettings, revision: 7, ctl_secret: "controller-secret", ...patch });
const status: CoreStatus = { running: true, vpn_active: false, pid: 1, version: "test", uptime_secs: 1, ctl_port: 9090, error: null };
const profile: Profile = {
  id: 1, name: "Clash subscription", kind: "remote", url: "https://user:password@example.invalid/api/path-secret?token=query-secret&format=clash#fragment-secret",
  node_count: 2, updated_at: 1700000000, clash_yaml: "proxies: []", otter_links: [],
};

beforeEach(() => {
  vi.resetAllMocks();
  vi.mocked(on).mockResolvedValue(null);
  vi.mocked(api.settingsGet).mockResolvedValue(savedSettings());
  vi.mocked(api.coreStatus).mockResolvedValue(status);
  vi.mocked(api.appInfo).mockResolvedValue({ version: "1.7.0", work_dir: "", core: null, core_version: null });
  vi.mocked(api.otterStatus).mockResolvedValue({ running: false, count: 0, socks_port: 0, uptime_secs: 0, link: "", exe: null, error: null, nodes: [] });
  vi.mocked(api.snapshot).mockResolvedValue({ up_speed: 0, down_speed: 0, up_total: 0, down_total: 0, conn_count: 0, mem_bytes: 0, started_at: 0 });
  vi.mocked(api.lanIp).mockResolvedValue("127.0.0.1");
  vi.mocked(api.profiles).mockResolvedValue([profile]);
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
});
afterEach(() => { cleanup(); vi.useRealTimers(); vi.restoreAllMocks(); });

describe("settings transaction UI", () => {
  it("keeps typing local and uses each returned revision on later saves", async () => {
    const user = userEvent.setup();
    vi.mocked(api.settingsSet).mockImplementation(async (draft) => ({ ...draft, revision: draft.revision + 1 }));
    render(<Settings />);
    const port = await screen.findByLabelText("混合代理端口");
    await user.clear(port); await user.type(port, "8123");
    expect(api.settingsSet).not.toHaveBeenCalled();
    await user.click(screen.getByRole("button", { name: "保存设置" }));
    await screen.findByText("设置已保存");
    expect(api.settingsSet).toHaveBeenLastCalledWith(expect.objectContaining({ mixed_port: 8123, revision: 7, ctl_secret: "controller-secret" }));
    await user.clear(port); await user.type(port, "8124");
    await user.click(screen.getByRole("button", { name: "保存设置" }));
    await screen.findByText("设置已保存");
    expect(api.settingsSet).toHaveBeenCalledTimes(2);
    expect(api.settingsSet).toHaveBeenLastCalledWith(expect.objectContaining({ mixed_port: 8124, revision: 8 }));
  });

  it("keeps the failed draft visible and explicitly reloads a conflicting version", async () => {
    const user = userEvent.setup();
    vi.mocked(api.settingsSet).mockRejectedValue(new Error("设置版本冲突"));
    render(<Settings />);
    const port = await screen.findByLabelText("混合代理端口") as HTMLInputElement;
    fireEvent.change(port, { target: { value: "8123" } });
    await user.click(screen.getByRole("button", { name: "保存设置" }));
    expect((await screen.findByRole("alert")).textContent).toContain("设置版本冲突");
    expect(port.value).toBe("8123");
    vi.mocked(api.settingsGet).mockResolvedValue(savedSettings({ revision: 9, mixed_port: 8234 }));
    await user.click(screen.getByRole("button", { name: "重新载入（放弃修改）" }));
    await waitFor(() => expect(port.value).toBe("8234"));
    vi.mocked(api.settingsSet).mockImplementation(async (draft) => ({ ...draft, revision: 10 }));
    fireEvent.change(port, { target: { value: "8235" } });
    await user.click(screen.getByRole("button", { name: "保存设置" }));
    await screen.findByText("设置已保存");
    expect(api.settingsSet).toHaveBeenLastCalledWith(expect.objectContaining({ mixed_port: 8235, revision: 9 }));
  });

  it("does not replace blank or invalid ports with defaults", async () => {
    const user = userEvent.setup();
    render(<Settings />);
    const port = await screen.findByLabelText("混合代理端口");
    fireEvent.change(port, { target: { value: "" } });
    await user.click(screen.getByRole("button", { name: "保存设置" }));
    expect((await screen.findByRole("alert")).textContent).toContain("1–65535");
    expect(api.settingsSet).not.toHaveBeenCalled();
  });

  it("blocks repeated saves while a transaction is pending", async () => {
    const user = userEvent.setup();
    let finish!: (value: AppSettings) => void;
    vi.mocked(api.settingsSet).mockReturnValue(new Promise((resolve) => { finish = resolve; }));
    render(<Settings />);
    const port = await screen.findByLabelText("混合代理端口");
    fireEvent.change(port, { target: { value: "8123" } });
    await user.dblClick(screen.getByRole("button", { name: "保存设置" }));
    expect(api.settingsSet).toHaveBeenCalledTimes(1);
    expect((port as HTMLInputElement).disabled).toBe(true);
    await act(async () => finish(savedSettings({ mixed_port: 8123, revision: 8 })));
    await screen.findByText("设置已保存");
  });

  it("reports settings read failures instead of offering fabricated defaults", async () => {
    vi.mocked(api.settingsGet).mockRejectedValue(new Error("disk unreadable"));
    render(<Settings />);
    expect((await screen.findByRole("alert")).textContent).toContain("disk unreadable");
    expect(screen.queryByLabelText("混合代理端口")).toBeNull();
    expect(api.settingsSet).not.toHaveBeenCalled();
  });

  it("adapts Settings for Android, exposes silent log level, and redacts Otter errors", async () => {
    vi.spyOn(window.navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (Linux; Android 15)");
    vi.mocked(api.otterStatus).mockResolvedValue({
      running: true,
      count: 2,
      socks_port: 17800,
      uptime_secs: 5,
      link: "",
      exe: null,
      error: "connect failed https://user:secret@example.invalid/path?token=abc",
      nodes: [
        { name: "Otter", port: 17800, uptime_secs: 5 },
        { name: "Otter", port: 17801, uptime_secs: 5 },
      ],
    });
    render(<Settings />);
    await screen.findByText("Android 内置 JNI (libotter_android.so)");
    expect(screen.queryByRole("button", { name: "开机自启" })).toBeNull();
    expect(screen.queryByText("未找到 otter-client.exe")).toBeNull();
    expect(document.body.textContent).not.toContain("secret");
    expect(document.body.textContent).not.toContain("token=abc");
    const logLevel = screen.getByLabelText("日志等级") as HTMLSelectElement;
    expect(Array.from(logLevel.options).map((o) => o.value)).toContain("silent");
  });

  it("supports 3-way system/light/dark theme switching in Settings", async () => {
    const user = userEvent.setup();
    localStorage.removeItem("otto.theme");
    render(<Settings />);
    await screen.findByText("界面主题");
    await user.click(screen.getByRole("button", { name: "深色" }));
    expect(localStorage.getItem("otto.theme")).toBe("dark");
    expect(document.documentElement.dataset.theme).toBe("dark");
    await user.click(screen.getByRole("button", { name: "浅色" }));
    expect(localStorage.getItem("otto.theme")).toBe("light");
    expect(document.documentElement.dataset.theme).toBe("light");
    await user.click(screen.getByRole("button", { name: "跟随系统" }));
    expect(localStorage.getItem("otto.theme")).toBe("system");
  });
});

describe("home runtime and delay UI", () => {
  it("submits TUN once and never triggers a second core restart", async () => {
    const user = userEvent.setup();
    vi.mocked(api.settingsSet).mockImplementation(async (draft) => ({ ...draft, revision: 8 }));
    render(<Home status={status} mode="rule" onMode={vi.fn()} />);
    const toggle = screen.getByRole("button", { name: "TUN 设置" });
    await waitFor(() => expect((toggle as HTMLButtonElement).disabled).toBe(false));
    await user.click(toggle);
    await waitFor(() => expect(toggle.getAttribute("aria-pressed")).toBe("true"));
    expect(api.settingsSet).toHaveBeenCalledTimes(1);
    expect(api.settingsSet).toHaveBeenCalledWith(expect.objectContaining({ tun: true, revision: 7 }));
    expect(api.coreRestart).not.toHaveBeenCalled();
  });

  it("shows live switching feedback while TUN toggle is in-flight", async () => {
    const user = userEvent.setup();
    let finish!: (value: AppSettings) => void;
    vi.mocked(api.settingsSet).mockReturnValue(new Promise((resolve) => { finish = resolve; }));
    render(<Home status={status} mode="rule" onMode={vi.fn()} />);
    const toggle = screen.getByRole("button", { name: "TUN 设置" });
    await waitFor(() => expect((toggle as HTMLButtonElement).disabled).toBe(false));
    await user.click(toggle);
    expect(screen.getByText("正在切换虚拟网卡…")).toBeTruthy();
    expect((toggle as HTMLButtonElement).disabled).toBe(true);
    await act(async () => finish(savedSettings({ tun: true, revision: 8 })));
    await screen.findByText("TUN 已启用");
  });

  it("shows TUN errors without changing the saved switch", async () => {
    const user = userEvent.setup();
    vi.mocked(api.settingsSet).mockRejectedValue(new Error("candidate failed; rolled back"));
    render(<Home status={status} mode="rule" onMode={vi.fn()} />);
    const toggle = screen.getByRole("button", { name: "TUN 设置" });
    await waitFor(() => expect((toggle as HTMLButtonElement).disabled).toBe(false));
    await user.click(toggle);
    expect((await screen.findByRole("alert")).textContent).toContain("rolled back");
    expect(toggle.getAttribute("aria-pressed")).toBe("false");
    expect(api.coreRestart).not.toHaveBeenCalled();
  });

  it("allows disabling saved TUN after startup failed without starting the core", async () => {
    const user = userEvent.setup();
    vi.mocked(api.settingsGet).mockResolvedValue(savedSettings({ tun: true }));
    vi.mocked(api.settingsSet).mockImplementation(async (draft) => ({ ...draft, revision: 8 }));
    render(<Home status={{ ...status, running: false, error: "TUN 需要管理员权限" }} mode="rule" onMode={vi.fn()} />);
    const toggle = screen.getByRole("button", { name: "TUN 设置" });
    await waitFor(() => expect(toggle.getAttribute("aria-pressed")).toBe("true"));
    expect((toggle as HTMLButtonElement).disabled).toBe(false);
    await user.click(toggle);
    await waitFor(() => expect(toggle.getAttribute("aria-pressed")).toBe("false"));
    expect(api.settingsSet).toHaveBeenCalledWith(expect.objectContaining({ tun: false, revision: 7 }));
    expect(api.coreStart).not.toHaveBeenCalled();
    expect(api.coreRestart).not.toHaveBeenCalled();
  });

  it("allows releasing system proxy ownership after the core stops", async () => {
    const user = userEvent.setup();
    vi.mocked(api.settingsGet).mockResolvedValue(savedSettings({ sys_proxy: true }));
    vi.mocked(api.sysProxy).mockResolvedValue(undefined);
    render(<Home status={{ ...status, running: false }} mode="rule" onMode={vi.fn()} />);
    const toggle = screen.getByRole("button", { name: "系统代理" });
    await waitFor(() => expect((toggle as HTMLButtonElement).disabled).toBe(false));
    await user.click(toggle);
    await waitFor(() => expect(toggle.getAttribute("aria-pressed")).toBe("false"));
    expect(api.sysProxy).toHaveBeenCalledWith(false);
    expect(api.coreStart).not.toHaveBeenCalled();
  });

  it("uses vpn_active rather than a saved TUN preference for Android status", async () => {
    vi.spyOn(window.navigator, "userAgent", "get").mockReturnValue("Android");
    vi.mocked(api.settingsGet).mockResolvedValue(savedSettings({ tun: true }));
    const view = render(<Home status={status} mode="rule" onMode={vi.fn()} />);
    await screen.findByText("VPN 未建立（设置已启用）");
    expect(screen.queryByText("VPN 服务已建立")).toBeNull();
    view.rerender(<Home status={{ ...status, vpn_active: true }} mode="rule" onMode={vi.fn()} />);
    expect(screen.getByText("VPN 服务已建立")).toBeTruthy();
    view.rerender(<Home status={{ ...status, vpn_active: false }} mode="rule" onMode={vi.fn()} />);
    expect(screen.getByText("VPN 未建立（设置已启用）")).toBeTruthy();
  });

  it.each([false, true])("guides Android users without an active VPN when saved TUN is %s", async (tun) => {
    vi.spyOn(window.navigator, "userAgent", "get").mockReturnValue("Android");
    vi.mocked(api.settingsGet).mockResolvedValue(savedSettings({ tun }));
    const view = render(<Home status={status} mode="rule" onMode={vi.fn()} />);
    await screen.findByText(tun ? "VPN 未建立（设置已启用）" : "VPN 未建立（启动内核时将自动开启）");
    const guidance = screen.getByRole("status");
    expect(guidance.className).toBe("notice span-12");
    expect(guidance.textContent).toContain("内核已运行");
    expect(guidance.textContent).toContain("Android VPN 隧道尚未建立");
    expect(guidance.textContent).toContain("设备流量尚未被代理");
    expect(guidance.textContent).toContain("请开启「VPN / 虚拟网卡」或重启内核");
    expect(screen.queryByRole("alert")).toBeNull();

    view.rerender(<Home status={{ ...status, vpn_active: true }} mode="rule" onMode={vi.fn()} />);
    expect(screen.queryByRole("status")).toBeNull();
    expect(screen.getByText("VPN 服务已建立")).toBeTruthy();
    view.rerender(<Home status={{ ...status, running: false }} mode="rule" onMode={vi.fn()} />);
    expect(screen.queryByRole("status")).toBeNull();
  });

  it("matches the requested group and selected name even when delay rows omit selected", async () => {
    const user = userEvent.setup();
    vi.mocked(api.proxies).mockResolvedValue([
      { name: "wrong", group: "其他组", kind: "test", delay: null, selected: true },
      { name: "target", group: "节点选择", kind: "test", delay: null, selected: true },
    ]);
    vi.mocked(api.proxyDelay).mockResolvedValue([
      { name: "target", group: "其他组", kind: "test", delay: 999, selected: false },
      { name: "target", group: "节点选择", kind: "test", delay: 42, selected: false },
    ]);
    render(<Home status={status} mode="rule" onMode={vi.fn()} />);
    await user.click(screen.getByRole("button", { name: "重新检测" }));
    await screen.findByText("42 ms");
    expect(api.proxyDelay).toHaveBeenCalledWith("节点选择");
    expect(screen.queryByText("999 ms")).toBeNull();
  });

  it("distinguishes no selection and timeout, then clears the stopped session result while allowing a new test", async () => {
    const user = userEvent.setup();
    vi.mocked(api.proxies).mockResolvedValue([]);
    const view = render(<Home status={status} mode="rule" onMode={vi.fn()} />);
    await user.click(screen.getByRole("button", { name: "重新检测" }));
    await screen.findByText("无当前节点");
    vi.mocked(api.proxies).mockResolvedValue([{ name: "target", group: "节点选择", kind: "test", delay: null, selected: true }]);
    vi.mocked(api.proxyDelay).mockResolvedValue([{ name: "target", group: "节点选择", kind: "test", delay: null, selected: true }]);
    await user.click(screen.getByRole("button", { name: "重新检测" }));
    await screen.findByText("测试超时");
    view.rerender(<Home status={{ ...status, running: false }} mode="rule" onMode={vi.fn()} />);
    expect((screen.getByRole("button", { name: "重新检测" }) as HTMLButtonElement).disabled).toBe(false);
    expect(screen.queryByText("测试超时")).toBeNull();
  });

  it("refreshes runtime metrics immediately on auto-start and PID changes, then clears them on stop", async () => {
    vi.useFakeTimers();
    const live: Snapshot = {
      up_speed: 2048, down_speed: 3072, up_total: 1024, down_total: 2048,
      conn_count: 4, mem_bytes: 5 * 1024 * 1024, started_at: 1700000000,
    };
    const stopped = { ...status, running: false, pid: null };
    const view = render(<Home status={stopped} mode="rule" onMode={vi.fn()} />);
    await act(async () => {});
    expect(api.snapshot).not.toHaveBeenCalled();

    vi.mocked(api.snapshot).mockResolvedValue(live);
    await act(async () => { view.rerender(<Home status={status} mode="rule" onMode={vi.fn()} />); });
    expect(api.snapshot).toHaveBeenCalledTimes(1);
    expect(view.container.querySelector(".speed-up")?.textContent).toBe("↑ 2.00KB/s");
    expect(view.container.querySelector(".speed-down")?.textContent).toBe("↓ 3.00KB/s");
    expect(screen.getByText("活跃连接").parentElement?.textContent).toContain("4 Connections");
    expect(screen.getByText("内存信息").parentElement?.textContent).toContain("5.00 MB");
    expect(screen.getByText("启动时间").parentElement?.textContent).toContain(new Date(live.started_at * 1000).toLocaleTimeString("zh-CN", { hour12: false }));

    vi.mocked(api.snapshot).mockResolvedValue({ ...live, up_speed: 4096, conn_count: 8 });
    await act(async () => { view.rerender(<Home status={{ ...status, pid: 2 }} mode="rule" onMode={vi.fn()} />); });
    expect(api.snapshot).toHaveBeenCalledTimes(2);
    expect(view.container.querySelector(".speed-up")?.textContent).toBe("↑ 4.00KB/s");
    expect(screen.getByText("活跃连接").parentElement?.textContent).toContain("8 Connections");

    // Stopped metrics stay empty and stop polling completely.
    await act(async () => { view.rerender(<Home status={stopped} mode="rule" onMode={vi.fn()} />); });
    expect(api.snapshot).toHaveBeenCalledTimes(2);
    expect(view.container.querySelector(".speed-up")?.textContent).toBe("↑ 0B/s");
    expect(view.container.querySelector(".speed-down")?.textContent).toBe("↓ 0B/s");
    expect(screen.getByText("活跃连接").parentElement?.textContent).toContain("0 Connections");
    expect(screen.getByText("内存信息").parentElement?.textContent).toContain("0 B");
    expect(screen.getByText("启动时间").parentElement?.textContent).toContain("--:--:--");
    await act(async () => { await vi.advanceTimersByTimeAsync(1000); });
    expect(api.snapshot).toHaveBeenCalledTimes(2);
    expect(screen.getByText("活跃连接").parentElement?.textContent).toContain("0 Connections");
  });

  it("ignores delayed snapshots from a previous session after stop and restart", async () => {
    vi.useFakeTimers();
    let finish!: (value: Snapshot) => void;
    vi.mocked(api.snapshot).mockReturnValueOnce(new Promise((resolve) => { finish = resolve; }));
    const view = render(<Home status={status} mode="rule" onMode={vi.fn()} />);
    await act(async () => {});
    await act(async () => { view.rerender(<Home status={{ ...status, running: false, pid: null }} mode="rule" onMode={vi.fn()} />); });
    expect(screen.getByText("活跃连接").parentElement?.textContent).toContain("0 Connections");

    const live: Snapshot = { up_speed: 0, down_speed: 0, up_total: 0, down_total: 0, conn_count: 4, mem_bytes: 0, started_at: 0 };
    vi.mocked(api.snapshot).mockResolvedValue(live);
    await act(async () => { view.rerender(<Home status={{ ...status, pid: 2 }} mode="rule" onMode={vi.fn()} />); });
    expect(screen.getByText("活跃连接").parentElement?.textContent).toContain("4 Connections");
    await act(async () => { finish({ ...live, conn_count: 99 }); });
    expect(screen.getByText("活跃连接").parentElement?.textContent).toContain("4 Connections");
  });

  it("displays traffic total with its unit inside the Home ring", async () => {
    vi.mocked(api.snapshot).mockResolvedValue({
      up_speed: 0, down_speed: 0, up_total: 1024, down_total: 2048, conn_count: 0, mem_bytes: 0, started_at: 0,
    });
    render(<Home status={status} mode="rule" onMode={vi.fn()} />);
    await screen.findByText("3.00");
    expect(screen.getByText("KB")).toBeTruthy();
  });

  it("shows active subscription & current node overview on Home with quick navigation", async () => {
    const user = userEvent.setup();
    const onNavigate = vi.fn();
    vi.mocked(api.settingsGet).mockResolvedValue(savedSettings({ active_profile: 1 }));
    vi.mocked(api.proxies).mockResolvedValue([
      { name: "自动选择", group: "节点选择", kind: "URLTest", delay: null, selected: true, selectable: true },
      { name: "JP-Edge", group: "自动选择", kind: "VLESS", delay: 32, selected: true, selectable: false },
    ]);
    render(<Home status={status} mode="rule" onMode={vi.fn()} onNavigate={onNavigate} />);
    await screen.findByText("Clash subscription");
    await screen.findByText("JP-Edge");
    await user.click(screen.getByRole("button", { name: "切换节点" }));
    await user.click(screen.getByRole("button", { name: "管理订阅" }));
    expect(onNavigate).toHaveBeenNthCalledWith(1, "proxies");
    expect(onNavigate).toHaveBeenNthCalledWith(2, "profiles");
  });
});

describe("application settings consumers", () => {
  it("keeps the previous mode and shows failed mode commits", async () => {
    const user = userEvent.setup();
    vi.mocked(api.settingsSet).mockRejectedValue(new Error("reload rejected"));
    render(<App />);
    const global = screen.getByRole("button", { name: "全局" });
    const rule = within(global.parentElement!).getByRole("button", { name: "规则" });
    await user.click(global);
    expect((await screen.findByRole("alert")).textContent).toContain("reload rejected");
    expect(rule.className).toBe("on");
    expect(global.className).not.toBe("on");
    expect(api.settingsSet).toHaveBeenCalledWith(expect.objectContaining({ mode: "global", revision: 7 }));
  });

  it("uses applied mode responses and ignores older settings events", async () => {
    const user = userEvent.setup();
    const handlers = new Map<string, (payload: unknown) => void>();
    vi.mocked(on).mockImplementation(async (event, cb) => {
      handlers.set(event, cb as (payload: unknown) => void);
      return null;
    });
    vi.mocked(api.settingsSet).mockImplementation(async (draft) => ({ ...draft, revision: 8 }));
    render(<App />);
    const global = screen.getByRole("button", { name: "全局" });
    await user.click(global);
    await waitFor(() => expect(global.className).toBe("on"));
    await act(async () => handlers.get("core://settings")?.(savedSettings({ revision: 9, mode: "direct" })));
    const direct = screen.getByRole("button", { name: "直连" });
    expect(direct.className).toBe("on");
    await act(async () => handlers.get("core://settings")?.(savedSettings({ revision: 8, mode: "rule" })));
    expect(direct.className).toBe("on");
  });

  it("awaits Android consent and a fresh TUN save before starting the core after an upgrade", async () => {
    const user = userEvent.setup();
    vi.spyOn(window.navigator, "userAgent", "get").mockReturnValue("Android");
    vi.mocked(api.coreStatus).mockResolvedValue({ ...status, running: false, pid: null });
    vi.mocked(api.settingsGet).mockResolvedValue(savedSettings({ tun: false }));
    const order: string[] = [];
    let consent!: () => void;
    let save!: (value: AppSettings) => void;
    vi.mocked(api.vpnConsent).mockImplementation(() => {
      order.push("consent");
      return new Promise((resolve) => { consent = resolve; });
    });
    vi.mocked(api.settingsSet).mockImplementation(() => {
      order.push("save");
      return new Promise((resolve) => { save = resolve; });
    });
    vi.mocked(api.coreStart).mockImplementation(async () => {
      order.push("start");
      return { ...status, vpn_active: true };
    });
    render(<App />);
    await waitFor(() => expect((screen.getByRole("button", { name: "TUN 设置" }) as HTMLButtonElement).disabled).toBe(false));
    const current = savedSettings({ revision: 9, tun: false, mode: "global", mixed_port: 8123 });
    vi.mocked(api.settingsGet).mockResolvedValue(current).mockImplementationOnce(async () => {
      order.push("settings");
      return current;
    });
    await user.click(screen.getByRole("button", { name: "启动内核" }));
    expect(order).toEqual(["consent"]);
    expect(api.settingsSet).not.toHaveBeenCalled();
    expect(api.coreStart).not.toHaveBeenCalled();

    await act(async () => { consent(); });
    expect(order).toEqual(["consent", "settings", "save"]);
    expect(api.settingsSet).toHaveBeenCalledTimes(1);
    expect(api.settingsSet).toHaveBeenCalledWith({ ...current, tun: true });
    expect(api.coreStart).not.toHaveBeenCalled();

    const saved = { ...current, revision: 10, tun: true };
    vi.mocked(api.settingsGet).mockResolvedValue(saved);
    await act(async () => { save(saved); });
    await screen.findByRole("button", { name: "停止内核" });
    expect(order).toEqual(["consent", "settings", "save", "start"]);
    expect(api.vpnConsent).toHaveBeenCalledTimes(1);
    expect(api.coreStart).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("button", { name: "全局" }).className).toBe("on");
  });

  it.each(["consent", "settings read", "settings save"])("does not start Android core after a failed %s", async (stage) => {
    const user = userEvent.setup();
    vi.spyOn(window.navigator, "userAgent", "get").mockReturnValue("Android");
    vi.mocked(api.coreStatus).mockResolvedValue({ ...status, running: false, pid: null });
    vi.mocked(api.settingsGet).mockResolvedValue(savedSettings({ tun: false }));
    vi.mocked(api.vpnConsent).mockResolvedValue(undefined);
    render(<App />);
    await waitFor(() => expect((screen.getByRole("button", { name: "TUN 设置" }) as HTMLButtonElement).disabled).toBe(false));
    const error = new Error(stage + " failed");
    if (stage === "consent") vi.mocked(api.vpnConsent).mockRejectedValue(error);
    if (stage === "settings read") vi.mocked(api.settingsGet).mockRejectedValue(error);
    if (stage === "settings save") vi.mocked(api.settingsSet).mockRejectedValue(error);
    await user.click(screen.getByRole("button", { name: "启动内核" }));
    expect((await screen.findByRole("alert")).textContent).toContain(stage + " failed");
    expect(api.vpnConsent).toHaveBeenCalledTimes(1);
    expect(api.coreStart).not.toHaveBeenCalled();
    if (stage !== "settings save") expect(api.settingsSet).not.toHaveBeenCalled();
  });

  it.each(["event", "poll"])("clears stale startup errors only on a healthy stopped-to-running %s update", async (source) => {
    vi.useFakeTimers();
    const handlers = new Map<string, (payload: unknown) => void>();
    vi.mocked(on).mockImplementation(async (event, cb) => {
      handlers.set(event, cb as (payload: unknown) => void);
      return null;
    });
    const stopped = { ...status, running: false, pid: null };
    vi.mocked(api.coreStatus).mockResolvedValue(stopped);
    vi.mocked(api.coreStart).mockRejectedValue(new Error("startup controller not ready"));
    render(<App />);
    await act(async () => {});
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: "启动内核" })); });
    expect(screen.getByRole("alert").textContent).toContain("startup controller not ready");
    expect(handlers.has("core://status")).toBe(true);
    const update = async (next: CoreStatus) => {
      vi.mocked(api.coreStatus).mockResolvedValue(next);
      await act(async () => {
        if (source === "event") handlers.get("core://status")!(next);
        else await vi.advanceTimersByTimeAsync(2000);
      });
    };

    await update({ ...status, error: "core still starting" });
    expect(screen.getByRole("alert").textContent).toContain("startup controller not ready");
    await update(stopped);
    expect(screen.getByRole("alert").textContent).toContain("startup controller not ready");
    await update(status);
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.getByRole("button", { name: "停止内核" })).toBeTruthy();
  });

  it.each(["event", "poll"])("preserves mode-save errors on %s updates while already running", async (source) => {
    vi.useFakeTimers();
    const handlers = new Map<string, (payload: unknown) => void>();
    vi.mocked(on).mockImplementation(async (event, cb) => {
      handlers.set(event, cb as (payload: unknown) => void);
      return null;
    });
    vi.mocked(api.settingsSet).mockRejectedValue(new Error("mode reload rejected"));
    render(<App />);
    await act(async () => {});
    expect(screen.getByRole("button", { name: "停止内核" })).toBeTruthy();
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: "全局" })); });
    expect(screen.getByRole("alert").textContent).toContain("出站模式保存失败：Error: mode reload rejected");
    expect(handlers.has("core://status")).toBe(true);
    const next = { ...status, uptime_secs: 3 };
    vi.mocked(api.coreStatus).mockResolvedValue(next);
    await act(async () => {
      if (source === "event") handlers.get("core://status")!(next);
      else await vi.advanceTimersByTimeAsync(2000);
    });
    expect(screen.getByRole("alert").textContent).toContain("mode reload rejected");
    const global = screen.getByRole("button", { name: "全局" });
    expect(within(global.parentElement!).getByRole("button", { name: "规则" }).className).toBe("on");
  });

  it("requests Android VPN consent proactively before coreStart when TUN is enabled", async () => {
    const user = userEvent.setup();
    vi.spyOn(window.navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (Linux; Android 15)");
    const order: string[] = [];
    vi.mocked(api.coreStatus).mockResolvedValue({ ...status, running: false, pid: null });
    vi.mocked(api.settingsGet).mockResolvedValue(savedSettings({ tun: true }));
    vi.mocked(api.vpnConsent).mockImplementation(async () => { order.push("consent"); });
    vi.mocked(api.coreStart).mockImplementation(async () => { order.push("start"); return { ...status, running: true, vpn_active: true }; });
    render(<App />);
    const startBtn = await screen.findByRole("button", { name: "启动内核" });
    await waitFor(() => expect(api.settingsGet).toHaveBeenCalled());
    await user.click(startBtn);
    await screen.findByRole("button", { name: "停止内核" });
    expect(order).toEqual(["consent", "start"]);
    expect(api.vpnConsent).toHaveBeenCalledTimes(1);
    expect(api.settingsSet).not.toHaveBeenCalled();
    expect(api.coreStart).toHaveBeenCalledTimes(1);
  });

  it("cleans up the Logs event subscription if unmounted before listen resolves", async () => {
    let resolveListen!: (fn: () => void) => void;
    const unlisten = vi.fn();
    vi.mocked(api.logs).mockResolvedValue([]);
    vi.mocked(on).mockImplementation(() => new Promise((resolve) => { resolveListen = resolve; }));
    const view = render(<Logs />);
    view.unmount();
    await act(async () => { resolveListen(unlisten); });
    expect(unlisten).toHaveBeenCalledTimes(1);
  });

  it("filters, copies, and clears logs cleanly", async () => {
    const user = userEvent.setup();
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
    vi.mocked(api.logs).mockResolvedValue([
      { ts: 1700000000, level: "info", msg: "otter bridge ready" },
      { ts: 1700000001, level: "error", msg: "dns timeout" },
    ]);
    render(<Logs />);
    await screen.findByText("otter bridge ready");
    await user.type(screen.getByLabelText("搜索日志"), "otter");
    expect(screen.getByText("otter bridge ready")).toBeTruthy();
    expect(screen.queryByText("dns timeout")).toBeNull();
    await user.click(screen.getByRole("button", { name: "复制" }));
    expect(writeText).toHaveBeenCalledTimes(1);
    expect(writeText.mock.calls[0][0]).toContain("otter bridge ready");
    expect(writeText.mock.calls[0][0]).not.toContain("dns timeout");
    await user.click(screen.getByRole("button", { name: "清空" }));
    expect(screen.getByText("暂无日志")).toBeTruthy();
  });

  it("caps Logs DOM rows to latest 400 entries while keeping truncation hint", async () => {
    const many = Array.from({ length: 420 }, (_, i) => ({
      ts: 1700000000 + i,
      level: "info",
      msg: `line-${i}`,
    }));
    vi.mocked(api.logs).mockResolvedValue(many);
    render(<Logs />);
    await screen.findByText("仅显示最新 400 / 420 行，请使用搜索筛选");
    expect(screen.getByText("line-419")).toBeTruthy();
    expect(screen.queryByText("line-0")).toBeNull();
  });

  it("does not poll Home snapshots while stopped or while document is hidden", async () => {
    vi.useFakeTimers();
    const view = render(<Home status={{ ...status, running: false, pid: null }} mode="rule" onMode={vi.fn()} />);
    await act(async () => { await vi.advanceTimersByTimeAsync(3000); });
    expect(api.snapshot).not.toHaveBeenCalled();

    view.rerender(<Home status={status} mode="rule" onMode={vi.fn()} />);
    await act(async () => {});
    expect(api.snapshot).toHaveBeenCalledTimes(1);

    Object.defineProperty(document, "hidden", { configurable: true, value: true });
    document.dispatchEvent(new Event("visibilitychange"));
    await act(async () => { await vi.advanceTimersByTimeAsync(4000); });
    expect(api.snapshot).toHaveBeenCalledTimes(1);

    Object.defineProperty(document, "hidden", { configurable: true, value: false });
    document.dispatchEvent(new Event("visibilitychange"));
    await act(async () => {});
    expect(api.snapshot).toHaveBeenCalledTimes(2);
  });
});

describe("subscription privacy and errors", () => {
  it("hides link credentials until an explicit reveal and remasks on refresh", async () => {
    const user = userEvent.setup();
    render(<Profiles />);
    await screen.findByText("Clash subscription");
    for (const secret of ["password", "path-secret", "query-secret", "fragment-secret"]) expect(document.body.textContent).not.toContain(secret);
    const input = screen.getByLabelText("订阅或节点链接") as HTMLInputElement;
    expect(input.type).toBe("password");
    await user.click(screen.getByRole("button", { name: "显示完整链接" }));
    expect(document.body.textContent).toContain(profile.url);
    await user.click(screen.getByRole("button", { name: "刷新列表" }));
    await screen.findByRole("button", { name: "显示完整链接" });
    expect(document.body.textContent).not.toContain("query-secret");
    expect(api.profiles).toHaveBeenCalledTimes(2);
  });

  it.each(["启用", "删除", "更新"])("reports %s failures, keeps the list, and redacts URLs in errors", async (action) => {
    const user = userEvent.setup();
    const fail = new Error("request rejected: " + profile.url);
    vi.mocked(api.profileActivate).mockRejectedValue(fail);
    vi.mocked(api.profileDelete).mockRejectedValue(fail);
    vi.mocked(api.profileRefresh).mockRejectedValue(fail);
    render(<Profiles />);
    await screen.findByText("Clash subscription");
    await user.click(screen.getByRole("button", { name: action }));
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("失败");
    expect(alert.textContent).toContain("request rejected");
    for (const secret of ["password", "path-secret", "query-secret", "fragment-secret"]) expect(alert.textContent).not.toContain(secret);
    expect(screen.getByText("Clash subscription")).toBeTruthy();
    expect(api.profiles).toHaveBeenCalledTimes(1);
  });
});
