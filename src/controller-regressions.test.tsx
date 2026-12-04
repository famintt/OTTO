import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { api, type CoreStatus, type ProxyNode } from "./ipc";
import Proxies from "./pages/Proxies";
import Connections from "./pages/Connections";
import Rules from "./pages/Rules";

vi.mock("./ipc", async (original) => {
  const actual = await original<typeof import("./ipc")>();
  return { ...actual, api: Object.fromEntries(Object.keys(actual.api).map((key) => [key, vi.fn()])) };
});

const status: CoreStatus = { running: true, vpn_active: false, pid: 1, version: "test", uptime_secs: 1, ctl_port: 9090, error: null };
const live: ProxyNode = { name: "live-controller-name", group: "节点选择", kind: "VLESS", delay: null, selected: true };
const offline: ProxyNode = { ...live, name: "offline-clash-name", selected: false };

beforeEach(() => {
  vi.resetAllMocks();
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
    expect((screen.getByRole("button", { name: "延迟测试" }) as HTMLButtonElement).disabled).toBe(true);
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

  it("keeps automatic-group members read-only but allows the real selector", async () => {
    const user = userEvent.setup();
    vi.mocked(api.proxies).mockResolvedValue([{ ...live, group: "自动选择", selectable: false }, { ...live, selectable: true }]);
    render(<Proxies />);
    const auto = await screen.findByRole("button", { name: "选择节点 live-controller-name（自动选择）" });
    expect((auto as HTMLButtonElement).disabled).toBe(true);
    await user.click(auto);
    expect(api.proxySelect).not.toHaveBeenCalled();
    expect((screen.getByRole("button", { name: "选择节点 live-controller-name（节点选择）" }) as HTMLButtonElement).disabled).toBe(false);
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
});
