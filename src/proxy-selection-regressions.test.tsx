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

  it("replaces redundant automatic-group rows with two Auto/Manual cards and toggles manual node selection cleanly", async () => {
    const user = userEvent.setup();
    const autoOption: ProxyNode = { name: "自动选择", group: "节点选择", kind: "URLTest", delay: null, selected: true, selectable: true };
    const directOption: ProxyNode = { name: "DIRECT", group: "节点选择", kind: "Direct", delay: null, selected: false, selectable: true };
    const liveNodes = [
      { ...alpha, group: "自动选择", delay: 35, selected: true, selectable: false },
      { ...otter, group: "自动选择", delay: 88, selected: false, selectable: false },
      autoOption,
      { ...alpha, delay: 35, selected: false },
      { ...otter, delay: 88, selected: false },
      directOption,
    ];
    setNodes(liveNodes);
    render(<Proxies />);

    const autoCard = await screen.findByRole("button", { name: /^自动/ });
    const manualCard = screen.getByRole("button", { name: /^手动/ });
    expect(autoCard.getAttribute("aria-pressed")).toBe("true");
    expect(manualCard.getAttribute("aria-pressed")).toBe("false");
    expect(within(autoCard).getByText("Alpha")).toBeTruthy();
    expect(within(autoCard).getByText("35 ms")).toBeTruthy();
    expect(within(autoCard).getByText("当前")).toBeTruthy();
    // Auto mode hides the concrete node list and never duplicates read-only 自动选择 rows.
    expect(screen.queryByRole("button", { name: /选择节点/ })).toBeNull();

    // Clicking 手动 opens the concrete node list without issuing a premature backend switch.
    await user.click(manualCard);
    expect(api.proxySelect).not.toHaveBeenCalled();
    expect(manualCard.getAttribute("aria-pressed")).toBe("true");
    expect(autoCard.getAttribute("aria-pressed")).toBe("false");
    expect(screen.getByText(/请选择一个节点以切换到手动模式/)).toBeTruthy();
    expect(row(alpha.name)).toBeTruthy();
    expect(row(otter.name)).toBeTruthy();
    expect(row("DIRECT")).toBeTruthy();
    expect(screen.queryByRole("button", { name: /选择节点 自动选择/ })).toBeNull();
    expect(screen.queryByRole("button", { name: /（自动选择）/ })).toBeNull();

    // Clicking 自动 while backend is still Auto collapses the list without calling proxySelect.
    await user.click(autoCard);
    expect(api.proxySelect).not.toHaveBeenCalled();
    expect(autoCard.getAttribute("aria-pressed")).toBe("true");
    expect(screen.queryByRole("button", { name: /选择节点/ })).toBeNull();

    // Opening 手动 again and selecting a concrete node commits via proxySelect.
    await user.click(manualCard);
    setNodes([
      { ...alpha, group: "自动选择", delay: 35, selected: true, selectable: false },
      { ...otter, group: "自动选择", delay: 88, selected: false, selectable: false },
      { ...autoOption, selected: false },
      { ...alpha, delay: 35, selected: false },
      { ...otter, delay: 88, selected: true },
      directOption,
    ]);
    await user.click(row(otter.name));
    expect(api.proxySelect).toHaveBeenLastCalledWith("节点选择", otter.name);
    await waitFor(() => expect(row(otter.name).getAttribute("aria-pressed")).toBe("true"));
    expect(within(manualCard).getByText("Otter 香港")).toBeTruthy();
    expect(within(manualCard).getByText("已启用")).toBeTruthy();
    expect(within(row(otter.name)).getByText("当前")).toBeTruthy();

    // Clicking 自动 from Manual switches backend back to 自动选择 and collapses the manual list.
    setNodes(liveNodes);
    await user.click(autoCard);
    expect(api.proxySelect).toHaveBeenLastCalledWith("节点选择", "自动选择");
    await waitFor(() => expect(autoCard.getAttribute("aria-pressed")).toBe("true"));
    expect(screen.queryByRole("button", { name: /选择节点/ })).toBeNull();
    expect(screen.getByRole("status").textContent).toContain("已切换至 自动选择");
  });

  it("supports stopped-core offline Auto/Manual preselection and latency retention across mode toggle", async () => {
    const user = userEvent.setup();
    vi.mocked(api.coreStatus).mockResolvedValue({ ...status, running: false, pid: null });
    const autoOption: ProxyNode = { name: "自动选择", group: "节点选择", kind: "URLTest", delay: null, selected: true, selectable: true };
    const offlineNodes = [autoOption, { ...alpha, selected: false }, { ...otter, selected: false }];
    setNodes(offlineNodes);
    render(<Proxies />);

    const autoCard = await screen.findByRole("button", { name: /^自动/ });
    const manualCard = screen.getByRole("button", { name: /^手动/ });
    expect(autoCard.getAttribute("aria-pressed")).toBe("true");
    expect(within(autoCard).getByText("下次启动")).toBeTruthy();
    expect(screen.queryByRole("button", { name: /选择节点/ })).toBeNull();

    // Testing delay while in Auto mode updates the Auto card summary AND carries over to Manual rows.
    await user.click(screen.getByRole("button", { name: "延迟测试" }));
    await waitFor(() => expect(within(autoCard).getByText("42 ms")).toBeTruthy());
    expect(within(autoCard).getByText("当前最低：Alpha")).toBeTruthy();

    await user.click(manualCard);
    expect(within(row(alpha.name)).getByText("42ms")).toBeTruthy();
    expect(within(row(otter.name)).getByText("超时")).toBeTruthy();

    setNodes([{ ...autoOption, selected: false }, { ...alpha, selected: true }, { ...otter, selected: false }]);
    await user.click(row(alpha.name));
    await waitFor(() => expect(row(alpha.name).getAttribute("aria-pressed")).toBe("true"));
    expect(within(row(alpha.name)).getByText("下次启动")).toBeTruthy();
    expect(within(manualCard).getByText("已预选")).toBeTruthy();
    expect(screen.getByRole("status").textContent).toContain("已预选 Alpha，下次启动生效");

    setNodes(offlineNodes);
    await user.click(autoCard);
    await waitFor(() => expect(autoCard.getAttribute("aria-pressed")).toBe("true"));
    expect(screen.queryByRole("button", { name: /选择节点/ })).toBeNull();
    expect(within(autoCard).getByText("下次启动")).toBeTruthy();
    expect(api.coreStart).not.toHaveBeenCalled();
  });

  it("reports skipped Otter socks5 nodes on Android stopped-core latency test", async () => {
    const user = userEvent.setup();
    vi.mocked(api.coreStatus).mockResolvedValue({ ...status, running: false, pid: null });
    vi.mocked(api.proxyDelay).mockResolvedValue([{ ...alpha, delay: 42 }]);
    render(<Proxies />);
    await screen.findByRole("button", { name: /选择节点 Otter 香港/ });
    await user.click(screen.getByRole("button", { name: "延迟测试" }));
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("1 个 Otter 节点需要先启动内核才能测速，其余节点已测完。");
    expect(within(row(alpha.name)).getByText("42ms")).toBeTruthy();
  });

  it("handles a core restart emitted mid-proxySelect without swallowing confirmation or errors", async () => {
    const user = userEvent.setup();
    const pendingSwitch = deferred<void>();
    vi.mocked(api.proxySelect).mockImplementationOnce(async () => {
      const restarted: CoreStatus = { ...status, pid: 2 };
      vi.mocked(api.coreStatus).mockResolvedValue(restarted);
      setNodes([{ ...alpha, selected: false }, { ...otter, selected: true }]);
      listeners.get("core://status")?.({ ...status, running: false, pid: null });
      listeners.get("core://status")?.(restarted);
      await pendingSwitch.promise;
    });
    render(<Proxies />);
    await measured();
    await user.click(row(otter.name));
    await act(async () => { pendingSwitch.resolve(); });
    await waitFor(() => expect(row(otter.name).getAttribute("aria-pressed")).toBe("true"));
    expect(screen.getByRole("status").textContent).toContain("已切换至 Otter 香港");
    // Session changed (pid 1 -> 2), so stale latency from pid 1 was invalidated cleanly.
    expect(within(row(alpha.name)).getByText("—")).toBeTruthy();

    // If a mid-restart selection fails, the error must remain visible instead of being cancelled by core://status.
    const failedSwitch = deferred<void>();
    vi.mocked(api.proxySelect).mockImplementationOnce(async () => {
      const stopped: CoreStatus = { ...status, running: false, pid: null };
      vi.mocked(api.coreStatus).mockResolvedValue(stopped);
      listeners.get("core://status")?.(stopped);
      await failedSwitch.promise;
    });
    await user.click(row(alpha.name));
    await act(async () => { failedSwitch.reject(new Error("Otter 启动失败")); });
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("Otter 启动失败");
  });

  it("supports manual node search, latency ascending sort, Otter badge, and per-node delay test", async () => {
    const user = userEvent.setup();
    vi.spyOn(window.navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (Linux; Android 15)");
    const gamma: ProxyNode = { name: "Otter 新加坡", group: "节点选择", kind: "Socks5", delay: null, selected: false, selectable: true };
    setNodes([
      { ...alpha, delay: 120, selected: true },
      { ...otter, delay: 45, selected: false },
      gamma,
    ]);
    vi.mocked(api.proxyDelayOne).mockResolvedValueOnce(18).mockResolvedValueOnce(null);
    render(<Proxies />);
    await screen.findByRole("button", { name: /选择节点 Otter 新加坡/ });

    // Multi-handle Otter is active on Android too; Otter protocol badge stays visible without stale single-node limit notice.
    expect(screen.queryByText(/Android 端同时仅运行 1 个 Otter 节点/)).toBeNull();
    expect(within(row(otter.name)).getByText("Otter")).toBeTruthy();

    // Per-node delay test via proxy_delay_one updates single node without touching others.
    await user.click(screen.getByRole("button", { name: "测速 Otter 新加坡" }));
    expect(api.proxyDelayOne).toHaveBeenCalledWith("节点选择", "Otter 新加坡");
    await waitFor(() => expect(within(row("Otter 新加坡")).getByText("18ms")).toBeTruthy());
    expect(within(row(alpha.name)).getByText("120ms")).toBeTruthy();

    // Sort by latency ascending orders 18ms -> 45ms -> 120ms.
    await user.click(screen.getByRole("button", { name: "延迟升序" }));
    const ordered = screen.getAllByRole("button", { name: /选择节点/ }).map((el) => el.getAttribute("aria-label"));
    expect(ordered).toEqual([
      "选择节点 Otter 新加坡（节点选择）",
      "选择节点 Otter 香港（节点选择）",
      "选择节点 Alpha（节点选择）",
    ]);

    // Search filters by name or Otter protocol keyword and shows empty state when no match.
    const search = screen.getByLabelText("搜索节点");
    await user.type(search, "otter");
    expect(screen.getAllByRole("button", { name: /选择节点/ })).toHaveLength(2);
    await user.clear(search);
    await user.type(search, "不存在节点");
    expect(screen.getByText("未找到匹配的节点")).toBeTruthy();

    // Per-node timeout returns null and shows 超时 cleanly.
    await user.clear(search);
    await user.click(screen.getByRole("button", { name: "测速 Alpha" }));
    await waitFor(() => expect(within(row(alpha.name)).getByText("超时")).toBeTruthy());
    vi.restoreAllMocks();
  });

  it("clears stale search filters on newly imported profile and tests concrete nodes cleanly in Manual mode", async () => {
    const user = userEvent.setup();
    render(<Proxies />);
    await screen.findByRole("button", { name: /选择节点 Alpha/ });
    await user.type(screen.getByLabelText("搜索节点"), "Alpha");
    expect(screen.queryByRole("button", { name: /选择节点 Otter 香港/ })).toBeNull();

    // Simulate importing a fresh single-node profile (active_profile=2, default Auto selected).
    const imported: Settings = { ...initialSettings, revision: 8, active_profile: 2, proxy_selections: {} };
    const newProfile: Profile = { id: 2, name: "fresh-node", kind: "local", url: null, node_count: 1, updated_at: 20, nodes: ["vless://fresh"], otter_links: [] };
    const freshAuto: ProxyNode = { name: "自动选择", group: "节点选择", kind: "URLTest", delay: null, selected: true, selectable: true };
    const freshLeaf: ProxyNode = { name: "Fresh-SG", group: "节点选择", kind: "VLESS", delay: null, selected: false, selectable: true };
    const freshDirect: ProxyNode = { name: "DIRECT", group: "节点选择", kind: "Direct", delay: null, selected: false, selectable: true };
    vi.mocked(api.settingsGet).mockResolvedValue(imported);
    vi.mocked(api.profiles).mockResolvedValue([profile, newProfile]);
    setNodes([
      { ...freshLeaf, group: "自动选择", selected: false, selectable: false },
      freshAuto,
      freshLeaf,
      freshDirect,
    ]);
    vi.mocked(api.proxyDelay).mockResolvedValue([{ ...freshLeaf, delay: 29 }]);
    vi.mocked(api.proxyDelayOne).mockResolvedValue(24);

    await emit("core://settings", imported);
    const manualCard = await screen.findByRole("button", { name: /^手动/ });
    await user.click(manualCard);

    // Search input was cleared so Fresh-SG is immediately visible (never hidden as "未找到匹配的节点").
    expect((screen.getByLabelText("搜索节点") as HTMLInputElement).value).toBe("");
    await screen.findByRole("button", { name: "选择节点 Fresh-SG（节点选择）" });

    // Both batch 延迟测试 and per-node 测速 work cleanly in Manual mode on the newly imported profile.
    await user.click(screen.getByRole("button", { name: "延迟测试" }));
    await waitFor(() => expect(within(row("Fresh-SG")).getByText("29ms")).toBeTruthy());
    expect(screen.queryByRole("alert")).toBeNull();

    await user.click(screen.getByRole("button", { name: "测速 Fresh-SG" }));
    await waitFor(() => expect(within(row("Fresh-SG")).getByText("24ms")).toBeTruthy());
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
