import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { api, defaultSettings, on, type CoreStatus, type Profile, type ProxyNode, type Settings } from "./ipc";
import Proxies from "./pages/Proxies";

vi.mock("./ipc", async (original) => {
  const actual = await original<typeof import("./ipc")>();
  return { ...actual, on: vi.fn(), api: Object.fromEntries(Object.keys(actual.api).map((key) => [key, vi.fn()])) };
});

const status: CoreStatus = { running: true, vpn_active: false, pid: 1, version: "test", uptime_secs: 1, ctl_port: 9090, error: null };
const initialSettings: Settings = { ...defaultSettings, revision: 7, active_profile: 1, proxy_selections: { "1": "Alpha" } };
const profile: Profile = { id: 1, name: "subscription", kind: "remote", url: null, node_count: 2, updated_at: 10, nodes: ["vless://original"], otter_links: ["otter://original"] };
const alpha: ProxyNode = { name: "Alpha", group: "节点选择", kind: "VLESS", delay: null, selected: true, selectable: true };
const otter: ProxyNode = { ...alpha, name: "Otter 香港", kind: "Socks5", selected: false };
const listeners = new Map<string, (payload: unknown) => void>();
const deferred = <T,>() => {
  let resolve!: (value: T) => void;
  let reject!: (reason: Error) => void;
  const promise = new Promise<T>((done, fail) => { resolve = done; reject = fail; });
  return { promise, resolve, reject };
};
const row = (name = otter.name, group = "节点选择") => screen.getByRole("button", { name: "选择节点 " + name + "（" + group + "）" });
const emit = async (event: string, value: unknown) => { await act(async () => { listeners.get(event)?.(value); }); };
const setNodes = (nodes: ProxyNode[]) => {
  vi.mocked(api.proxies).mockResolvedValue(nodes);
  vi.mocked(api.nodes).mockResolvedValue(nodes);
};
const measured = async () => {
  const user = userEvent.setup();
  await screen.findByRole("button", { name: /选择节点 Otter 香港/ });
  await user.click(screen.getByRole("button", { name: "延迟测试" }));
  await screen.findByText("42ms");
  return user;
};

beforeEach(() => {
  vi.resetAllMocks();
  listeners.clear();
  vi.mocked(on).mockImplementation(async (event, callback) => {
    listeners.set(event, (payload) => callback(payload as never));
    return () => { listeners.delete(event); };
  });
  vi.mocked(api.settingsGet).mockResolvedValue(initialSettings);
  vi.mocked(api.profiles).mockResolvedValue([profile]);
  vi.mocked(api.coreStatus).mockResolvedValue(status);
  setNodes([alpha, otter]);
  vi.mocked(api.proxyDelay).mockResolvedValue([{ ...alpha, delay: 42 }, { ...otter, delay: null }]);
  vi.mocked(api.proxySelect).mockResolvedValue(undefined);
});
afterEach(cleanup);

describe("proxy selection confirmation and latency retention", () => {
  it.each([true, false])("keeps success and timeout measurements through the selection settings echo (running=%s)", async (running) => {
    vi.mocked(api.coreStatus).mockResolvedValue({ ...status, running, pid: running ? 1 : null });
    const selection = deferred<void>();
    vi.mocked(api.proxySelect).mockImplementation(async () => {
      const saved = { ...initialSettings, revision: 8, proxy_selections: { "1": otter.name } };
      vi.mocked(api.settingsGet).mockResolvedValue(saved);
      setNodes([{ ...alpha, selected: false }, { ...otter, selected: true }]);
      listeners.get("core://settings")?.(saved);
      await selection.promise;
    });
    render(<Proxies />);
    const user = await measured();
    expect(within(row()).getByText("超时")).toBeTruthy();
    await user.click(row());
    expect(screen.getByRole("status").textContent).toContain("正在切换");
    expect(within(row(alpha.name)).getByText("42ms")).toBeTruthy();
    expect(within(row()).getByText("超时")).toBeTruthy();
    expect((row() as HTMLButtonElement).disabled).toBe(true);
    expect(running ? api.proxies : api.nodes).toHaveBeenCalledTimes(1);
    await act(async () => { selection.resolve(); });
    await waitFor(() => expect(row().getAttribute("aria-pressed")).toBe("true"));
    expect(within(row(alpha.name)).getByText("42ms")).toBeTruthy();
    expect(within(row()).getByText("超时")).toBeTruthy();
    expect(screen.getByRole("status").textContent).toContain(running ? "已切换" : "下次启动生效");
    expect(api.proxySelect).toHaveBeenCalledTimes(1);
    expect(api.coreStart).not.toHaveBeenCalled();
  });

  it("retains measurements on confirmed selection and a manual list refresh without an event", async () => {
    render(<Proxies />);
    const user = await measured();
    setNodes([{ ...alpha, selected: false }, { ...otter, selected: true }]);
    await user.click(row());
    await waitFor(() => expect(row().getAttribute("aria-pressed")).toBe("true"));
    expect(within(row(alpha.name)).getByText("42ms")).toBeTruthy();
    expect(within(row()).getByText("超时")).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "刷新" }));
    await waitFor(() => expect((row() as HTMLButtonElement).disabled).toBe(false));
    expect(within(row(alpha.name)).getByText("42ms")).toBeTruthy();
    expect(within(row()).getByText("超时")).toBeTruthy();
  });

  it("keeps selection failures visible and preserves measurements for retry", async () => {
    vi.mocked(api.proxySelect).mockRejectedValue(new Error("failed https://user:password@example.invalid/private?token=secret"));
    render(<Proxies />);
    const user = await measured();
    await user.click(row());
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("节点选择失败");
    expect(alert.textContent).not.toContain("password");
    expect(alert.textContent).not.toContain("token=secret");
    expect(row().getAttribute("aria-pressed")).toBe("false");
    expect(within(row(alpha.name)).getByText("42ms")).toBeTruthy();
    expect(within(row()).getByText("超时")).toBeTruthy();
    expect((row() as HTMLButtonElement).disabled).toBe(false);
  });

  it("reports an unconfirmed selection instead of claiming success", async () => {
    render(<Proxies />);
    const user = await measured();
    await user.click(row());
    expect((await screen.findByRole("alert")).textContent).toContain("未确认");
    expect(row().getAttribute("aria-pressed")).toBe("false");
    expect(screen.queryByRole("status")).toBeNull();
    expect(within(row(alpha.name)).getByText("42ms")).toBeTruthy();
  });

  it("clears stale clickable rows after a selection confirmation read fails and retains results for a safe retry", async () => {
    render(<Proxies />);
    const user = await measured();
    vi.mocked(api.proxies).mockRejectedValueOnce(new Error("controller disconnected"));
    await user.click(row());
    expect((await screen.findByRole("alert")).textContent).toContain("节点切换已提交，但代理列表读取失败");
    expect(screen.queryByRole("button", { name: /选择节点/ })).toBeNull();
    await user.click(screen.getByRole("button", { name: "刷新" }));
    await screen.findByRole("button", { name: /选择节点 Otter 香港/ });
    expect(within(row(alpha.name)).getByText("42ms")).toBeTruthy();
    expect(within(row()).getByText("超时")).toBeTruthy();
  });

  it("puts the manual selector before automatic read-only groups and explains where to switch", async () => {
    setNodes([{ ...otter, group: "自动选择", selectable: false }, alpha, otter]);
    render(<Proxies />);
    await screen.findByRole("button", { name: /选择节点 Otter 香港（自动选择）/ });
    expect(screen.getAllByRole("button", { name: /选择节点/ })[0]).toBe(row(alpha.name));
    expect((row(otter.name, "自动选择") as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByText(/自动组.*节点选择/)).toBeTruthy();
  });
});

describe("proxy measurement cache isolation and asynchronous ownership", () => {
  it("reuses measurements for an external selection-only update and ignores duplicate settings events", async () => {
    render(<Proxies />);
    await measured();
    const saved = { ...initialSettings, revision: 8, proxy_selections: { "1": otter.name } };
    vi.mocked(api.settingsGet).mockResolvedValue(saved);
    setNodes([{ ...alpha, selected: false }, { ...otter, selected: true }]);
    await emit("core://settings", saved);
    await waitFor(() => expect(row().getAttribute("aria-pressed")).toBe("true"));
    expect(within(row(alpha.name)).getByText("42ms")).toBeTruthy();
    expect(within(row()).getByText("超时")).toBeTruthy();
    await emit("core://settings", saved);
    await emit("core://settings", initialSettings);
    expect(api.proxies).toHaveBeenCalledTimes(2);
  });

  it("invalidates the cache when the same profile changes node content without changing timestamps or names", async () => {
    render(<Proxies />);
    await measured();
    const saved = { ...initialSettings, revision: 8 };
    vi.mocked(api.settingsGet).mockResolvedValue(saved);
    vi.mocked(api.profiles).mockResolvedValue([{ ...profile, otter_links: ["otter://replacement"] }]);
    await emit("core://settings", saved);
    await waitFor(() => expect(api.proxies).toHaveBeenCalledTimes(2));
    expect(within(row(alpha.name)).getByText("—")).toBeTruthy();
    expect(within(row()).getByText("—")).toBeTruthy();
    expect(screen.queryByText("42ms")).toBeNull();
  });

  it.each(["profile", "test URL"])("does not reuse measurements across a changed %s", async (change) => {
    render(<Proxies />);
    await measured();
    const saved = change === "profile"
      ? { ...initialSettings, revision: 8, active_profile: 2 }
      : { ...initialSettings, revision: 8, test_url: "https://example.invalid/generate_204" };
    vi.mocked(api.settingsGet).mockResolvedValue(saved);
    vi.mocked(api.profiles).mockResolvedValue([{ ...profile, id: saved.active_profile }]);
    await emit("core://settings", saved);
    await waitFor(() => expect(api.proxies).toHaveBeenCalledTimes(2));
    expect(within(row(alpha.name)).getByText("—")).toBeTruthy();
    expect(within(row()).getByText("—")).toBeTruthy();
  });

  it("invalidates measurements when the core session changes and deduplicates repeated status events during reads", async () => {
    render(<Proxies />);
    await measured();
    const next = { ...status, pid: 2 };
    const list = deferred<ProxyNode[]>();
    vi.mocked(api.coreStatus).mockResolvedValue(next);
    vi.mocked(api.proxies).mockReturnValueOnce(list.promise);
    await emit("core://status", next);
    await waitFor(() => expect(api.proxies).toHaveBeenCalledTimes(2));
    await emit("core://status", next);
    await emit("core://status", next);
    expect(api.proxies).toHaveBeenCalledTimes(2);
    await act(async () => { list.resolve([alpha, otter]); });
    expect(within(row(alpha.name)).getByText("—")).toBeTruthy();
    expect(within(row()).getByText("—")).toBeTruthy();
  });

  it("discards a stale offline test result after starting the core and finishing a new live test", async () => {
    const batch = deferred<ProxyNode[]>();
    const stopped = { ...status, running: false, pid: null };
    vi.mocked(api.coreStatus).mockResolvedValue(stopped);
    vi.mocked(api.proxyDelay).mockReturnValueOnce(batch.promise).mockResolvedValue([{ ...alpha, delay: 42 }, { ...otter, delay: 21 }]);
    const user = userEvent.setup();
    render(<Proxies />);
    await screen.findByRole("button", { name: /选择节点 Otter 香港/ });
    await user.click(screen.getByRole("button", { name: "延迟测试" }));
    vi.mocked(api.coreStatus).mockResolvedValue(status);
    await emit("core://status", status);
    await waitFor(() => expect((screen.getByRole("button", { name: "延迟测试" }) as HTMLButtonElement).disabled).toBe(false));
    await user.click(screen.getByRole("button", { name: "延迟测试" }));
    await screen.findByText("21ms");
    await act(async () => { batch.resolve([{ ...alpha, delay: 999 }, { ...otter, delay: 999 }]); });
    expect(within(row()).getByText("21ms")).toBeTruthy();
    expect(screen.queryByText("999ms")).toBeNull();
  });

  it("does not apply a delayed selection completion to a replacement profile", async () => {
    const selection = deferred<void>();
    vi.mocked(api.proxySelect).mockReturnValue(selection.promise);
    render(<Proxies />);
    const user = await measured();
    fireEvent.click(row());
    fireEvent.click(row());
    expect(api.proxySelect).toHaveBeenCalledTimes(1);
    const saved = { ...initialSettings, revision: 8, active_profile: 2 };
    vi.mocked(api.settingsGet).mockResolvedValue(saved);
    vi.mocked(api.profiles).mockResolvedValue([{ ...profile, id: 2 }]);
    setNodes([{ ...alpha, name: "replacement", selected: true }]);
    await emit("core://settings", saved);
    await screen.findByRole("button", { name: /选择节点 replacement/ });
    await act(async () => { selection.reject(new Error("old selection failed")); });
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.queryByRole("status")).toBeNull();
    expect(screen.queryByRole("button", { name: /选择节点 Otter 香港/ })).toBeNull();
    await user.click(screen.getByRole("button", { name: "刷新" }));
    expect(api.proxySelect).toHaveBeenCalledTimes(1);
  });
});
