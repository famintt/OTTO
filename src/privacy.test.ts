import { describe, expect, it } from "vitest";
import { maskProfileName, maskSubscriptionUrl, redactSensitiveUrls } from "./privacy";

const secret = "https://user:password@example.invalid/api/path-token?token=query-token&format=clash#fragment-token";

describe("subscription privacy", () => {
  it.each([
    [secret, "https://example.invalid/…?…#…"],
    ["https://example.invalid/?format=clash", "https://example.invalid/?…"],
    ["HTTPS://example.invalid/a/b?TOKEN=x&TOKEN=y", "https://example.invalid/…?…"],
    ["https://[::1]:8080/sub/%E4%B8%AD?access_token=x", "https://[::1]:8080/…?…"],
    ["https://example.invalid/a?%74oken=secret", "https://example.invalid/…?…"],
    ["vless://uuid@host.invalid:443?security=tls", "vless://…"],
    ["https://%invalid/path?token=x", "链接已隐藏"],
    ["not a url token=secret", "链接已隐藏"],
  ])("masks %s", (input, expected) => expect(maskSubscriptionUrl(input)).toBe(expected));

  it("redacts repeated request URLs in transport errors", () => {
    const output = redactSensitiveUrls("error sending request for url (" + secret + ") then " + secret);
    expect(output).toContain("error sending request for url");
    for (const token of ["password", "path-token", "query-token", "fragment-token"]) expect(output).not.toContain(token);
  });

  it("redacts query tokens following parentheses inside a URL path", () => {
    expect(redactSensitiveUrls("error: https://example.invalid/path(foo)?token=secret)")).not.toContain("secret");
  });

  it("removes credentials from legacy profile names containing URL authority", () => {
    expect(maskProfileName("user:password@example.invalid · 2 节点", secret)).toBe("example.invalid · 2 节点");
    expect(maskProfileName("user@example.invalid · 2 节点", "https://user@example.invalid/sub")).toBe("example.invalid · 2 节点");
  });
});
