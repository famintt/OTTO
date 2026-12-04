/** Hide credentials, path tokens, query values and fragments until the user reveals a link. */
export function maskSubscriptionUrl(value: string): string {
  try {
    const url = new URL(value);
    if (url.protocol !== "http:" && url.protocol !== "https:") return url.protocol + "//…";
    return url.origin + (url.pathname === "/" ? "/" : "/…") + (url.search ? "?…" : "") + (url.hash ? "#…" : "");
  } catch {
    return "链接已隐藏";
  }
}

/** Older saved profile names may include the URL authority with userinfo. */
export function maskProfileName(name: string, sourceUrl: string | null): string {
  if (!sourceUrl) return redactSensitiveUrls(name);
  try {
    const url = new URL(sourceUrl);
    const authority = sourceUrl.match(/^[a-z][a-z\d+.-]*:\/\/([^/?#]*)/i)?.[1];
    const safeName = authority?.includes("@") ? name.split(authority).join(url.host) : name;
    return redactSensitiveUrls(safeName);
  } catch {
    return "远程订阅";
  }
}

/** Backend transport errors may include the original request URL. */
export function redactSensitiveUrls(value: string): string {
  return value.replace(/[a-z][a-z\d+.-]*:\/\/[^\s<>"'`]+/gi, maskSubscriptionUrl);
}
