import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { api, defaultSettings, on, type CoreStatus, type Profile, type Settings as AppSettings } from "./ipc";
import Settings from "./pages/Settings";
import Home from "./pages/Home";
import Profiles from "./pages/Profiles";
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
  vi.mocked(api.appInfo).mockResolvedValue({ version: "1.6.6", work_dir: "", core: null, core_version: null });
  vi.mocked(api.otterStatus).mockResolvedValue({ running: false, count: 0, socks_port: 0, uptime_secs: 0, link: "", exe: null, error: null, nodes: [] });
  vi.mocked(api.snapshot).mockResolvedValue({ up_speed: 0, down_speed: 0, up_total: 0, down_total: 0, conn_count: 0, mem_bytes: 0, started_at: 0 });
  vi.mocked(api.lanIp).mockResolvedValue("127.0.0.1");
  vi.mocked(api.profiles).mockResolvedValue([profile]);
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); });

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
