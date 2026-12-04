import type { Settings } from "./ipc";

export type SettingsDraft = Omit<Settings, "mixed_port" | "ctl_port"> & { mixed_port: string; ctl_port: string };

export function settingsDraft(settings: Settings): SettingsDraft {
  return { ...settings, mixed_port: String(settings.mixed_port), ctl_port: String(settings.ctl_port) };
}

export function validateSettings(draft: SettingsDraft): Settings {
  const port = (value: string, label: string) => {
    if (!/^\d+$/.test(value) || Number(value) < 1 || Number(value) > 65535) {
      throw new Error(label + "必须是 1–65535 之间的整数");
    }
    return Number(value);
  };
  const mixed_port = port(draft.mixed_port, "混合代理端口");
  const ctl_port = port(draft.ctl_port, "控制端口");
  if (mixed_port === ctl_port) throw new Error("混合代理端口和控制端口不能相同");
  let testUrl: URL;
  try { testUrl = new URL(draft.test_url); }
  catch { throw new Error("延迟测试地址必须是有效的 HTTP 或 HTTPS URL"); }
  if (testUrl.protocol !== "http:" && testUrl.protocol !== "https:") {
    throw new Error("延迟测试地址必须是有效的 HTTP 或 HTTPS URL");
  }
  return { ...draft, mixed_port, ctl_port };
}
