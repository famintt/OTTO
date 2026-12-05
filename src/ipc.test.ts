import { invoke } from "@tauri-apps/api/core";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

type Api = typeof import("./ipc")["api"];

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

const originalTauri = Object.getOwnPropertyDescriptor(window, "__TAURI_INTERNALS__");
const commands = [
  {
    command: "proxy_delay_one",
    args: { group: "节点选择 / group", name: "node / 节点?x=1" },
    result: 42,
    run: (api: Api) => api.proxyDelayOne("节点选择 / group", "node / 节点?x=1"),
  },
  {
    command: "connection_close",
    args: { id: "connection / 连接?x=1" },
    result: undefined,
    run: (api: Api) => api.connectionClose("connection / 连接?x=1"),
  },
  {
    command: "connections_close_all",
    args: undefined,
    result: undefined,
    run: (api: Api) => api.connectionsCloseAll(),
  },
];

async function loadApi(tauri: boolean): Promise<Api> {
  if (tauri) Object.defineProperty(window, "__TAURI_INTERNALS__", { configurable: true, value: {} });
  else Reflect.deleteProperty(window, "__TAURI_INTERNALS__");
  return (await import("./ipc")).api;
}

beforeEach(() => {
  vi.resetModules();
  vi.mocked(invoke).mockReset();
});

afterEach(() => {
  if (originalTauri) Object.defineProperty(window, "__TAURI_INTERNALS__", originalTauri);
  else Reflect.deleteProperty(window, "__TAURI_INTERNALS__");
});

describe("frontend command contracts", () => {
  it.each(commands)("forwards $command with the exact command and arguments", async ({ command, args, result, run }) => {
    const api = await loadApi(true);
    vi.mocked(invoke).mockResolvedValue(result);

    await expect(run(api)).resolves.toBe(result);

    expect(invoke).toHaveBeenCalledTimes(1);
    expect(invoke).toHaveBeenCalledWith(command, args);
  });

  it.each(commands)("propagates live $command errors without using a preview fallback", async ({ run }) => {
    const api = await loadApi(true);
    const error = new Error("controller HTTP 401 unauthorized");
    vi.mocked(invoke).mockRejectedValue(error);

    await expect(run(api)).rejects.toBe(error);
    expect(invoke).toHaveBeenCalledTimes(1);
  });

  it.each([null, 0])("preserves a single-node delay result of %s", async (delay) => {
    const api = await loadApi(true);
    vi.mocked(invoke).mockResolvedValue(delay);

    await expect(api.proxyDelayOne("group", "node")).resolves.toBe(delay);
  });

  it("returns null for a single-node delay in a browser preview without invoking Tauri", async () => {
    const api = await loadApi(false);

    await expect(api.proxyDelayOne("group", "node")).resolves.toBeNull();
    expect(invoke).not.toHaveBeenCalled();
  });

  it("does not claim a browser preview closed a connection", async () => {
    const api = await loadApi(false);

    await expect(api.connectionClose("id")).rejects.toThrow("not running inside Tauri");
    await expect(api.connectionsCloseAll()).rejects.toThrow("not running inside Tauri");
    expect(invoke).not.toHaveBeenCalled();
  });
});
