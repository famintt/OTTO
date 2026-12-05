import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { api, defaultSettings, on, type CoreStatus, type ProxyNode } from "./ipc";
import Home from "./pages/Home";
import Proxies from "./pages/Proxies";
import Connections from "./pages/Connections";
import Rules from "./pages/Rules";

vi.mock("./ipc", async (original) => {
  const actual = await original<typeof import("./ipc")>();
  return { ...actual, on: vi.fn(), api: Object.fromEntries(Object.keys(actual.api).map((key) => [key, vi.fn()])) };
});

const status: CoreStatus = { running: true, vpn_active: false, pid: 1, version: "test", uptime_secs: 1, ctl_port: 9090, error: null };
const live: ProxyNode = { name: "live-controller-name", group: "节点选择", kind: "VLESS", delay: null, selected: true };
const offline: ProxyNode = { ...live, name: "offline-clash-name", selected: false };
const listeners = new Map<string, (payload: unknown) => void>();
const deferred = <T,>() => {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((done) => { resolve = done; });
  return { promise, resolve };
};

beforeEach(() => {
  vi.resetAllMocks();
  listeners.clear();
  vi.mocked(on).mockImplementation(async (event, callback) => {
    listeners.set(event, (payload) => callback(payload as never));
    return () => { listeners.delete(event); };
  });
  vi.mocked(api.settingsGet).mockResolvedValue({ ...defaultSettings, revision: 7, active_profile: 1 });
  vi.mocked(api.snapshot).mockResolvedValue({ up_speed: 0, down_speed: 0, up_total: 0, down_total: 0, conn_count: 0, mem_bytes: 0, started_at: 0 });
  vi.mocked(api.lanIp).mockResolvedValue("127.0.0.1");
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
  vi.mocked(api.coreStatus).mockResolvedValue(status);
  vi.mocked(api.proxies).mockResolvedValue([live]);
  vi.mocked(api.nodes).mockResolvedValue([offline]);
});
afterEach(() => { cleanup(); vi.useRealTimers(); vi.restoreAllMocks(); });

describe("controller node lists", () => {
  it.each(["HTTP 401 unauthorized", "controller timeout"])("shows %s and never falls back to offline nodes while running", async (error) => {
    vi.mocked(api.proxies).mockRejectedValue(new Error(error));
    render(<Proxies />);
    expect((await screen.findByRole("alert")).textContent).toContain(error);
    expect(api.nodes).not.toHaveBeenCalled();
    expect(screen.queryByText(offline.name)).toBeNull();
    expect(screen.queryByRole("button", { name: /选择节点/ })).toBeNull();
    expect(screen.queryByText(/还没有节点/)).toBeNull();
  });

  it("keeps an empty live response separate from offline previews", async () => {
    vi.mocked(api.proxies).mockResolvedValue([]);
    render(<Proxies />);
    await screen.findByText("运行中的内核未返回代理节点，请检查配置后刷新。");
    expect(api.nodes).not.toHaveBeenCalled();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.queryByText(offline.name)).toBeNull();
  });

  it("persists stopped-core Clash preselection and reloads the confirmed next-start selection", async () => {
    const user = userEvent.setup();
    vi.mocked(api.coreStatus).mockResolvedValue({ ...status, running: false });
    vi.mocked(api.nodes).mockResolvedValueOnce([offline]).mockResolvedValue([{ ...offline, selected: true }]);
    vi.mocked(api.proxySelect).mockResolvedValue(undefined);
    render(<Proxies />);
    const row = await screen.findByRole("button", { name: /选择节点 offline-clash-name/ });
    expect((row as HTMLButtonElement).disabled).toBe(false);
    expect((screen.getByRole("button", { name: "延迟测试" }) as HTMLButtonElement).disabled).toBe(false);
    await user.click(row);
    expect(api.proxySelect).toHaveBeenCalledWith("节点选择", offline.name);
    await screen.findByText("下次启动");
    expect(screen.getByRole("button", { name: /选择节点 offline-clash-name/ }).getAttribute("aria-pressed")).toBe("true");
    expect(api.proxies).not.toHaveBeenCalled();
    expect(api.nodes).toHaveBeenCalledTimes(2);
    expect(api.coreStart).not.toHaveBeenCalled();
    expect(screen.getByText(/可预选，下次启动生效/)).toBeTruthy();
  });

  it("shows stopped persistence errors without claiming the new node is selected", async () => {
    const user = userEvent.setup();
    vi.mocked(api.coreStatus).mockResolvedValue({ ...status, running: false });
    vi.mocked(api.proxySelect).mockRejectedValue(new Error("disk full"));
    render(<Proxies />);
    const row = await screen.findByRole("button", { name: /选择节点 offline-clash-name/ });
    await user.click(row);
    expect((await screen.findByRole("alert")).textContent).toContain("disk full");
    expect(row.getAttribute("aria-pressed")).toBe("false");
    expect(api.nodes).toHaveBeenCalledTimes(1);
    expect(api.proxies).not.toHaveBeenCalled();
    expect(api.coreStart).not.toHaveBeenCalled();
  });

  it("never renders read-only automatic-group rows as selectable items and allows the real selector", async () => {
    const user = userEvent.setup();
    vi.mocked(api.proxies).mockResolvedValue([
      { ...live, group: "自动选择", selectable: false },
      { ...live, name: "自动选择", kind: "URLTest", selected: false, selectable: true },
      { ...live, selectable: true },
    ]);
    render(<Proxies />);
    const manualRow = await screen.findByRole("button", { name: "选择节点 live-controller-name（节点选择）" });
    expect(screen.queryByRole("button", { name: "选择节点 live-controller-name（自动选择）" })).toBeNull();
    expect((manualRow as HTMLButtonElement).disabled).toBe(false);
    const autoCard = screen.getByRole("button", { name: /^自动/ });
    expect(within(autoCard).getByText("live-controller-name")).toBeTruthy();
    await user.click(autoCard);
    expect(api.proxySelect).toHaveBeenCalledWith("节点选择", "自动选择");
  });

  it("explains that importing is not enough when no profile is enabled", async () => {
    vi.mocked(api.coreStatus).mockResolvedValue({ ...status, running: false });
    vi.mocked(api.nodes).mockResolvedValue([]);
    render(<Proxies />);
    expect((await screen.findByText(/请到「订阅」页导入并「启用」配置/)).textContent).toContain("已有订阅");
  });

  it("clears stale clickable nodes when a live refresh fails", async () => {
    const user = userEvent.setup();
    render(<Proxies />);
    await screen.findByRole("button", { name: /选择节点 live-controller-name/ });
    vi.mocked(api.proxies).mockRejectedValue(new Error("controller disconnected"));
    await user.click(screen.getByRole("button", { name: "刷新" }));
    expect((await screen.findByRole("alert")).textContent).toContain("controller disconnected");
    expect(screen.queryByRole("button", { name: /选择节点/ })).toBeNull();
    expect(api.nodes).not.toHaveBeenCalled();
  });

  it("shows selection errors and retries using the actual live node name", async () => {
    const user = userEvent.setup();
    vi.mocked(api.proxySelect).mockRejectedValueOnce(new Error("selection HTTP 401")).mockResolvedValue(undefined);
    render(<Proxies />);
    const row = await screen.findByRole("button", { name: /选择节点 live-controller-name/ });
    await user.click(row);
    expect((await screen.findByRole("alert")).textContent).toContain("selection HTTP 401");
    expect(api.proxySelect).toHaveBeenLastCalledWith("节点选择", "live-controller-name");
    expect(api.proxies).toHaveBeenCalledTimes(1);
    expect(api.nodes).not.toHaveBeenCalled();
    await user.click(row);
    await waitFor(() => expect(api.proxies).toHaveBeenCalledTimes(2));
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("shows delay failures instead of silently retaining an untested result", async () => {
    const user = userEvent.setup();
    vi.mocked(api.proxyDelay).mockRejectedValue(new Error("delay HTTP 401"));
    render(<Proxies />);
    await screen.findByRole("button", { name: /选择节点 live-controller-name/ });
    await user.click(screen.getByRole("button", { name: "延迟测试" }));
    expect((await screen.findByRole("alert")).textContent).toContain("delay HTTP 401");
  });
});

describe("latency request ownership", () => {
  it("tests imported offline nodes without starting the main core or taking over traffic", async () => {
    const user = userEvent.setup();
    vi.mocked(api.coreStatus).mockResolvedValue({ ...status, running: false });
    vi.mocked(api.proxyDelay).mockResolvedValue([{ ...offline, delay: 42 }]);
    render(<Proxies />);
    await screen.findByRole("button", { name: /选择节点 offline-clash-name/ });
    await user.click(screen.getByRole("button", { name: "延迟测试" }));
    await screen.findByText("42ms");
    expect(api.proxyDelay).toHaveBeenCalledWith("节点选择");
    expect(api.proxies).not.toHaveBeenCalled();
    expect(api.coreStart).not.toHaveBeenCalled();
    expect(api.coreRestart).not.toHaveBeenCalled();
    expect(api.sysProxy).not.toHaveBeenCalled();
    expect(api.settingsSet).not.toHaveBeenCalled();
  });

  it("applies returned delays only to the requested group, including duplicate node names", async () => {
    const user = userEvent.setup();
    vi.mocked(api.proxies).mockResolvedValue([live, { ...live, group: "其他组" }]);
    vi.mocked(api.proxyDelay).mockResolvedValue([{ ...live, delay: 42 }, { ...live, group: "其他组", delay: 999 }]);
    render(<Proxies />);
    await screen.findByRole("button", { name: "选择节点 live-controller-name（节点选择）" });
    await user.click(screen.getAllByRole("button", { name: "延迟测试" })[0]);
    await screen.findByText("42ms");
    expect(within(screen.getByRole("button", { name: "选择节点 live-controller-name（其他组）" })).queryByText("999ms")).toBeNull();
    expect(within(screen.getByRole("button", { name: "选择节点 live-controller-name（其他组）" })).getByText("—")).toBeTruthy();
  });

  it("reports a missing batch result and clears the previous latency instead of displaying stale success", async () => {
    const user = userEvent.setup();
    vi.mocked(api.proxies).mockResolvedValue([{ ...live, delay: 55 }]);
    vi.mocked(api.proxyDelay).mockResolvedValue([]);
    render(<Proxies />);
    await screen.findByText("55ms");
    await user.click(screen.getByRole("button", { name: "延迟测试" }));
    expect((await screen.findByRole("alert")).textContent).toContain("未返回");
    expect(screen.queryByText("55ms")).toBeNull();
    expect(screen.queryByText("超时")).toBeNull();
  });

  it("accepts a leaf-only batch without treating group references or DIRECT as missing results", async () => {
    const user = userEvent.setup();
    vi.mocked(api.proxies).mockResolvedValue([
      live,
      { ...live, name: "自动选择", kind: "url-test", selected: false },
      { ...live, name: "链式代理", kind: "Relay", selected: false },
      { ...live, name: "DIRECT", kind: "Direct", selected: false },
    ]);
    vi.mocked(api.proxyDelay).mockResolvedValue([{ ...live, delay: 42 }]);
    render(<Proxies />);
    await screen.findByRole("button", { name: /选择节点 live-controller-name/ });
    await user.click(screen.getByRole("button", { name: "延迟测试" }));
    await screen.findByText("42ms");
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.queryByRole("button", { name: "选择节点 自动选择（节点选择）" })).toBeNull();
    expect(screen.getByRole("button", { name: /^自动/ })).toBeTruthy();
    expect(within(screen.getByRole("button", { name: "选择节点 DIRECT（节点选择）" })).getByText("—")).toBeTruthy();
  });

  it("keeps a group containing only nonmeasurable references disabled", async () => {
    vi.mocked(api.proxies).mockResolvedValue([
      { ...live, name: "自动选择", kind: "url-test" },
      { ...live, name: "链式代理", kind: "Relay" },
      { ...live, name: "丢弃", kind: "reject-drop" },
    ]);
    render(<Proxies />);
    await screen.findByRole("button", { name: /^自动/ });
    expect((screen.getByRole("button", { name: "延迟测试" }) as HTMLButtonElement).disabled).toBe(true);
    expect(api.proxyDelay).not.toHaveBeenCalled();
  });

  it("discards an old profile batch even when the new profile reuses its group and node name", async () => {
    const user = userEvent.setup();
    const old = deferred<ProxyNode[]>();
    vi.mocked(api.proxyDelay).mockReturnValueOnce(old.promise).mockResolvedValue([{ ...live, delay: 42 }]);
    render(<Proxies />);
    await screen.findByRole("button", { name: /选择节点 live-controller-name/ });
    await user.click(screen.getByRole("button", { name: "延迟测试" }));
    await waitFor(() => expect(api.proxyDelay).toHaveBeenCalledTimes(1));
    await act(async () => { listeners.get("core://settings")?.({ ...defaultSettings, revision: 8, active_profile: 2 }); });
    await waitFor(() => expect(api.proxies).toHaveBeenCalledTimes(2));
    await user.click(screen.getByRole("button", { name: "延迟测试" }));
    await screen.findByText("42ms");
    await act(async () => { old.resolve([{ ...live, delay: 999 }]); });
    expect(screen.getByText("42ms")).toBeTruthy();
    expect(screen.queryByText("999ms")).toBeNull();
  });

  it("shows an offline Home test result without changing system proxy or TUN settings", async () => {
    const user = userEvent.setup();
    vi.mocked(api.nodes).mockResolvedValue([{ ...offline, selected: true }]);
    vi.mocked(api.proxyDelay).mockResolvedValue([{ ...offline, delay: 42 }]);
    render(<Home status={{ ...status, running: false }} mode="rule" onMode={vi.fn()} />);
    await user.click(screen.getByRole("button", { name: "重新检测" }));
    await screen.findByText("42 ms");
    expect(screen.getByText("节点选择 · offline-clash-name")).toBeTruthy();
    expect(api.proxies).not.toHaveBeenCalled();
    expect(api.proxyDelay).toHaveBeenCalledWith("节点选择");
    expect(api.coreStart).not.toHaveBeenCalled();
    expect(api.coreRestart).not.toHaveBeenCalled();
    expect(api.sysProxy).not.toHaveBeenCalled();
    expect(api.settingsSet).not.toHaveBeenCalled();
  });

  it("tests the best leaf offline when Home is in default Auto mode while the core is stopped", async () => {
    const user = userEvent.setup();
    vi.mocked(api.nodes).mockResolvedValue([
      { name: "自动选择", group: "节点选择", kind: "URLTest", delay: null, selected: true, selectable: true },
      { name: "HK-Slow", group: "节点选择", kind: "vless", delay: null, selected: false, selectable: true },
      { name: "JP-Fast", group: "节点选择", kind: "trojan", delay: null, selected: false, selectable: true },
      { name: "DIRECT", group: "节点选择", kind: "Direct", delay: null, selected: false, selectable: true },
    ]);
    vi.mocked(api.proxyDelay).mockResolvedValue([
      { name: "HK-Slow", group: "节点选择", kind: "vless", delay: 118, selected: false },
      { name: "JP-Fast", group: "节点选择", kind: "trojan", delay: 31, selected: false },
    ]);
    render(<Home status={{ ...status, running: false }} mode="rule" onMode={vi.fn()} />);
    await user.click(screen.getByRole("button", { name: "重新检测" }));
    await screen.findByText("31 ms");
    expect(screen.getByText("自动选择 · JP-Fast")).toBeTruthy();
    expect(api.proxyDelay).toHaveBeenCalledWith("节点选择");
  });

  it("tests testable leaves on Home even when a freshly reloaded running URLTest group has no selected leaf yet", async () => {
    const user = userEvent.setup();
    vi.mocked(api.proxies).mockResolvedValue([
      { name: "自动选择", group: "节点选择", kind: "URLTest", delay: null, selected: true, selectable: true },
      { name: "Fresh-SG", group: "自动选择", kind: "VLESS", delay: null, selected: false, selectable: false },
      { name: "Fresh-SG", group: "节点选择", kind: "VLESS", delay: null, selected: false, selectable: true },
    ]);
    vi.mocked(api.proxyDelay).mockResolvedValue([
      { name: "Fresh-SG", group: "自动选择", kind: "VLESS", delay: 37, selected: false },
    ]);
    render(<Home status={status} mode="rule" onMode={vi.fn()} />);
    await user.click(screen.getByRole("button", { name: "重新检测" }));
    await screen.findByText("37 ms");
    expect(screen.getByText("自动选择 · Fresh-SG")).toBeTruthy();
    expect(api.proxyDelay).toHaveBeenCalledWith("自动选择");
  });

  it.each(["URLTest", "url-test", "LOAD-BALANCE", "Relay"])("resolves the selected %s group to the actual leaf tested by Home", async (kind) => {
    const user = userEvent.setup();
    vi.mocked(api.proxies).mockResolvedValue([
      { ...live, name: "自动选择", kind },
      { ...live, group: "自动选择" },
    ]);
    vi.mocked(api.proxyDelay).mockResolvedValue([{ ...live, group: "自动选择", delay: 42 }]);
    render(<Home status={status} mode="rule" onMode={vi.fn()} />);
    await user.click(screen.getByRole("button", { name: "重新检测" }));
    await screen.findByText("42 ms");
    expect(api.proxyDelay).toHaveBeenCalledWith("自动选择");
    expect(screen.getByText("自动选择 · live-controller-name")).toBeTruthy();
  });

  it("discards Home results from a previous subscription while the core remains running", async () => {
    const user = userEvent.setup();
    const old = deferred<ProxyNode[]>();
    vi.mocked(api.proxyDelay).mockReturnValueOnce(old.promise).mockResolvedValue([{ ...live, delay: 42 }]);
    render(<Home status={status} mode="rule" onMode={vi.fn()} />);
    await user.click(screen.getByRole("button", { name: "重新检测" }));
    await waitFor(() => expect(api.proxyDelay).toHaveBeenCalledTimes(1));
    await act(async () => { listeners.get("core://settings")?.({ ...defaultSettings, revision: 8, active_profile: 2 }); });
    await user.click(screen.getByRole("button", { name: "重新检测" }));
    await screen.findByText("42 ms");
    await act(async () => { old.resolve([{ ...live, delay: 999 }]); });
    expect(screen.getByText("42 ms")).toBeTruthy();
    expect(screen.queryByText("999 ms")).toBeNull();
  });

  it("invalidates Home results when a running core is replaced without an intervening stopped render", async () => {
    const user = userEvent.setup();
    const old = deferred<ProxyNode[]>();
    vi.mocked(api.proxyDelay).mockReturnValue(old.promise);
    const view = render(<Home status={status} mode="rule" onMode={vi.fn()} />);
    await user.click(screen.getByRole("button", { name: "重新检测" }));
    await waitFor(() => expect(api.proxyDelay).toHaveBeenCalledTimes(1));
    view.rerender(<Home status={{ ...status, pid: 2 }} mode="rule" onMode={vi.fn()} />);
    await act(async () => { old.resolve([{ ...live, delay: 999 }]); });
    expect(screen.queryByText("999 ms")).toBeNull();
    expect(screen.getByText("未测试")).toBeTruthy();
  });

  it("keeps explicit backend cancellation visible and redacts sensitive failure URLs", async () => {
    const user = userEvent.setup();
    vi.mocked(api.proxyDelay).mockRejectedValue(new Error("配置已变化，测速已取消 https://user:password@example.invalid/private?token=secret"));
    render(<Home status={{ ...status, running: false }} mode="rule" onMode={vi.fn()} />);
    vi.mocked(api.nodes).mockResolvedValue([{ ...offline, selected: true }]);
    await user.click(screen.getByRole("button", { name: "重新检测" }));
    await screen.findByText("检测失败");
    expect(screen.getByText(/配置已变化，测速已取消/).textContent).not.toContain("password");
    expect(screen.getByText(/配置已变化，测速已取消/).textContent).not.toContain("token=secret");
  });
});

describe("controller read-only pages", () => {
  it("shows connection read failures and clears them after the next successful poll", async () => {
    vi.useFakeTimers();
    vi.mocked(api.connections).mockRejectedValueOnce(new Error("connections HTTP 401")).mockResolvedValue([
      { id: "test", host: "example.invalid", rule: "MATCH", chain: "test", up: 1, down: 2, start: 1 },
    ]);
    render(<Connections />);
    await act(async () => {});
    expect(screen.getByRole("alert").textContent).toContain("connections HTTP 401");
    expect(screen.queryByText("暂无活动连接")).toBeNull();
    await act(async () => { await vi.advanceTimersByTimeAsync(2000); });
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.getByText("example.invalid")).toBeTruthy();
  });

  it("shows rule failures and supports a successful manual retry", async () => {
    const user = userEvent.setup();
    vi.mocked(api.rules).mockRejectedValueOnce(new Error("rules timeout")).mockResolvedValue(["MATCH,节点选择"]);
    render(<Rules />);
    expect((await screen.findByRole("alert")).textContent).toContain("rules timeout");
    expect(screen.queryByText("内核未运行或暂无规则")).toBeNull();
    await user.click(screen.getByRole("button", { name: "刷新规则" }));
    await screen.findByText("MATCH,节点选择");
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("shows clean empty states without controller errors when core is stopped", () => {
    render(<>
      <Connections running={false} />
      <Rules running={false} />
    </>);
    expect(screen.getByText("内核未运行，启动内核后可查看活动连接")).toBeTruthy();
    expect(screen.getByText("内核未运行或暂无规则")).toBeTruthy();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(api.connections).not.toHaveBeenCalled();
    expect(api.rules).not.toHaveBeenCalled();
    expect((screen.getByRole("button", { name: "刷新规则" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("closes a single connection and closes all connections via controller IPC", async () => {
    const user = userEvent.setup();
    vi.mocked(api.connections)
      .mockResolvedValueOnce([
        { id: "c1", host: "one.example", rule: "MATCH", chain: "Alpha", up: 10, down: 20, start: 1 },
        { id: "c2", host: "two.example", rule: "MATCH", chain: "Alpha", up: 30, down: 40, start: 2 },
      ])
      .mockResolvedValueOnce([
        { id: "c2", host: "two.example", rule: "MATCH", chain: "Alpha", up: 30, down: 40, start: 2 },
      ])
      .mockResolvedValueOnce([]);
    vi.mocked(api.connectionClose).mockResolvedValue(undefined);
    vi.mocked(api.connectionsCloseAll).mockResolvedValue(undefined);

    render(<Connections running />);
    await screen.findByText("one.example");
    await user.click(screen.getByRole("button", { name: "断开连接 one.example" }));
    expect(api.connectionClose).toHaveBeenCalledWith("c1");
    await waitFor(() => expect(screen.queryByText("one.example")).toBeNull());
    expect(screen.getByText("two.example")).toBeTruthy();

    await user.click(screen.getByRole("button", { name: "全部断开" }));
    expect(api.connectionsCloseAll).toHaveBeenCalledTimes(1);
    await screen.findByText("暂无活动连接");
  });

  it("pauses Connections polling while document is hidden and caps rendered DOM rows at 300", async () => {
    vi.useFakeTimers();
    const many = Array.from({ length: 305 }, (_, i) => ({
      id: "c" + i,
      host: `host-${i}.example`,
      rule: "MATCH",
      chain: "Alpha",
      up: 1,
      down: 2,
      start: 1,
    }));
    vi.mocked(api.connections).mockResolvedValue(many);
    render(<Connections running />);
    await act(async () => {});
    expect(api.connections).toHaveBeenCalledTimes(1);
    expect(screen.getByText("仅显示前 300 / 305 条，请使用搜索缩小范围")).toBeTruthy();

    Object.defineProperty(document, "hidden", { configurable: true, value: true });
    document.dispatchEvent(new Event("visibilitychange"));
    await act(async () => { await vi.advanceTimersByTimeAsync(6000); });
    expect(api.connections).toHaveBeenCalledTimes(1);

    Object.defineProperty(document, "hidden", { configurable: true, value: false });
    document.dispatchEvent(new Event("visibilitychange"));
    await act(async () => {});
    expect(api.connections).toHaveBeenCalledTimes(2);
  });
});
