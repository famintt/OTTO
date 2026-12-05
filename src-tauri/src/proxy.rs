//! 节点链接解析(tuic / snell / anytls / vless + 常见协议)与 mihomo 配置生成

use std::collections::{HashMap, HashSet};

use serde_yaml::{Mapping, Value};

use crate::model::Settings;

/// 解析器预算也供订阅下载/导入入口复用,超限时不导入部分节点。
pub const MAX_URI_BYTES: usize = 16 * 1024;
pub const MAX_SUBSCRIPTION_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_SUBSCRIPTION_ENTRIES: usize = 10_000;
const MAX_QUERY_PARAMS: usize = 128;

/// 解析后的节点:名字 + mihomo proxies 条目
#[derive(Debug, Clone)]
pub struct Node {
    pub name: String,
    pub body: Mapping,
}

/// 节点协议类型(vless/tuic/snell/anytls/trojan)
pub fn node_kind(n: &Node) -> String {
    n.body
        .get(Value::String("type".into()))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string()
}

fn s(v: &str) -> Value {
    Value::String(v.to_string())
}

fn pct(input: &str) -> Result<String, String> {
    fn hex(byte: u8) -> Option<u8> {
        match byte {
            b'0'..=b'9' => Some(byte - b'0'),
            b'a'..=b'f' => Some(byte - b'a' + 10),
            b'A'..=b'F' => Some(byte - b'A' + 10),
            _ => None,
        }
    }
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let high = bytes.get(i + 1).and_then(|b| hex(*b));
            let low = bytes.get(i + 2).and_then(|b| hex(*b));
            match (high, low) {
                (Some(high), Some(low)) => out.push((high << 4) | low),
                _ => return Err("百分号编码无效,应为 % 后跟两位十六进制数字".into()),
            }
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    let decoded = String::from_utf8(out).map_err(|_| "百分号编码不是有效的 UTF-8")?;
    if decoded.chars().any(char::is_control) {
        return Err("链接字段不能包含控制字符".into());
    }
    Ok(decoded)
}

/// 拆出 scheme://userinfo@host:port?query#fragment
struct Parts {
    userinfo: String,
    host: String,
    port: u16,
    query: Vec<(String, String)>,
    frag: String,
}

fn split_uri(uri: &str) -> Result<Parts, String> {
    let (_, rest) = uri.split_once("://").ok_or("缺少 scheme://")?;
    let (before_frag, frag) = match rest.split_once('#') {
        Some((a, b)) => (a, pct(b)?),
        None => (rest, String::new()),
    };
    let (main, query) = match before_frag.split_once('?') {
        Some((a, b)) => (a, b),
        None => (before_frag, ""),
    };
    let (userinfo, hostport) = match main.rsplit_once('@') {
        Some((a, b)) => (pct(a)?, b),
        None => (String::new(), main),
    };
    // 允许常见分享链接在 authority 后带一个根路径 /。
    let hostport = hostport.strip_suffix('/').unwrap_or(hostport);
    let (host, port) = if let Some(inner) = hostport.strip_prefix('[') {
        let (h, p) = inner.split_once(']').ok_or("IPv6 地址缺少 ]")?;
        h.parse::<std::net::Ipv6Addr>().map_err(|_| "IPv6 地址无效")?;
        (h, p.strip_prefix(':').ok_or("端口无效")?)
    } else {
        let (h, p) = hostport.rsplit_once(':').ok_or("地址或端口无效")?;
        if h.chars().any(|c| c.is_whitespace() || c.is_control() || ":[]@/\\%".contains(c)) {
            return Err("地址无效,IPv6 地址必须使用方括号".into());
        }
        (h, p)
    };
    if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
        return Err("端口无效".into());
    }
    let port = port.parse::<u16>().map_err(|_| "端口无效")?;
    if host.is_empty() || port == 0 {
        return Err("地址或端口无效".into());
    }
    let mut params = Vec::new();
    for kv in query.split('&').filter(|kv| !kv.is_empty()) {
        if params.len() >= MAX_QUERY_PARAMS {
            return Err("链接查询参数过多".into());
        }
        let (key, value) = kv.split_once('=').unwrap_or((kv, ""));
        params.push((pct(key)?.to_ascii_lowercase(), pct(value)?));
    }
    let host = host.to_string();
    let query = params;
    Ok(Parts { userinfo, host, port, query, frag })
}

fn get<'a>(q: &'a [(String, String)], key: &str) -> Option<&'a str> {
    q.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v.as_str()).filter(|v| !v.is_empty())
}

fn truthy(q: &[(String, String)], key: &str) -> bool {
    matches!(get(q, key), Some(v) if v == "1" || v.eq_ignore_ascii_case("true"))
}

fn insecure(q: &[(String, String)]) -> bool {
    ["insecure", "allowInsecure", "allow_insecure"].iter().any(|key| truthy(q, key))
}

fn alpn_list(v: &str) -> Value {
    Value::Sequence(v.split(',').filter(|x| !x.is_empty()).map(s).collect())
}

fn host_port(m: &mut Mapping, p: &Parts) {
    m.insert(s("server"), s(&p.host));
    m.insert(s("port"), Value::Number(p.port.into()));
}

fn name_of(p: &Parts, fallback: &str) -> String {
    if p.frag.is_empty() { fallback.to_string() } else { p.frag.clone() }
}

/// tuic://uuid:password@host:port?...
fn parse_tuic(p: &Parts) -> Result<Node, String> {
    let (uuid, password) = match p.userinfo.split_once(':') {
        Some((u, pw)) => (u.to_string(), pw.to_string()),
        None => (p.userinfo.clone(), String::new()),
    };
    if uuid.is_empty() {
        return Err("tuic 缺少 uuid".into());
    }
    let mut m = Mapping::new();
    m.insert(s("type"), s("tuic"));
    host_port(&mut m, p);
    m.insert(s("uuid"), s(&uuid));
    if let Some(tok) = get(&p.query, "token") {
        m.insert(s("token"), s(tok));
    } else if !password.is_empty() {
        m.insert(s("password"), s(&password));
    }
    if let Some(v) = get(&p.query, "sni").or_else(|| get(&p.query, "peer")) {
        m.insert(s("sni"), s(v));
    }
    if let Some(v) = get(&p.query, "alpn") {
        m.insert(s("alpn"), alpn_list(v));
    }
    if let Some(v) = get(&p.query, "congestion_control").or_else(|| get(&p.query, "congestion-controller")) {
        m.insert(s("congestion-controller"), s(v));
    }
    if let Some(v) = get(&p.query, "udp_relay_mode").or_else(|| get(&p.query, "udp-relay-mode")) {
        m.insert(s("udp-relay-mode"), s(v));
    }
    if truthy(&p.query, "reduce_rtt") || truthy(&p.query, "reduce-rtt") {
        m.insert(s("reduce-rtt"), Value::Bool(true));
    }
    if truthy(&p.query, "disable_sni") || truthy(&p.query, "disable-sni") {
        m.insert(s("disable-sni"), Value::Bool(true));
    }
    if insecure(&p.query) {
        m.insert(s("skip-cert-verify"), Value::Bool(true));
    }
    if let Some(v) = get(&p.query, "heartbeat_interval").or_else(|| get(&p.query, "heartbeat-interval")) {
        if let Ok(n) = v.parse::<u64>() {
            m.insert(s("heartbeat-interval"), Value::Number(n.into()));
        }
    }
    if let Some(v) = get(&p.query, "request_timeout").or_else(|| get(&p.query, "request-timeout")) {
        if let Ok(n) = v.parse::<u64>() {
            m.insert(s("request-timeout"), Value::Number(n.into()));
        }
    }
    Ok(Node { name: name_of(p, "TUIC 节点"), body: m })
}

/// snell://psk@host:port?version=&obfs=
fn parse_snell(p: &Parts) -> Result<Node, String> {
    let psk = p.userinfo.trim_matches('/').to_string();
    if psk.is_empty() {
        return Err("snell 缺少 psk".into());
    }
    let mut m = Mapping::new();
    m.insert(s("type"), s("snell"));
    host_port(&mut m, p);
    m.insert(s("psk"), s(&psk));
    let version: u64 = get(&p.query, "version").and_then(|v| v.parse().ok()).unwrap_or(4);
    m.insert(s("version"), Value::Number(version.into()));
    m.insert(s("udp"), Value::Bool(true));
    let obfs = get(&p.query, "obfs").unwrap_or("");
    if !obfs.is_empty() && obfs != "none" {
        let mut o = Mapping::new();
        o.insert(s("mode"), s(obfs));
        if let Some(h) = get(&p.query, "obfs-host").or_else(|| get(&p.query, "obfs_host")) {
            o.insert(s("host"), s(h));
        }
        m.insert(s("obfs-opts"), Value::Mapping(o));
    }
    Ok(Node { name: name_of(p, "Snell 节点"), body: m })
}

/// anytls://password@host:port?sni=&insecure=
fn parse_anytls(p: &Parts) -> Result<Node, String> {
    if p.userinfo.is_empty() {
        return Err("anytls 缺少密码".into());
    }
    let mut m = Mapping::new();
    m.insert(s("type"), s("anytls"));
    host_port(&mut m, p);
    m.insert(s("password"), s(&p.userinfo));
    m.insert(s("udp"), Value::Bool(true));
    if let Some(v) = get(&p.query, "sni") {
        m.insert(s("sni"), s(v));
    }
    if let Some(v) = get(&p.query, "alpn") {
        m.insert(s("alpn"), alpn_list(v));
    }
    if let Some(v) = get(&p.query, "fp").or_else(|| get(&p.query, "client-fingerprint")) {
        m.insert(s("client-fingerprint"), s(v));
    }
    if insecure(&p.query) {
        m.insert(s("skip-cert-verify"), Value::Bool(true));
    }
    Ok(Node { name: name_of(p, "AnyTLS 节点"), body: m })
}

/// vless://uuid@host:port?type=ws&security=tls&sni=&pbk=&sid=&flow=
fn parse_vless(p: &Parts) -> Result<Node, String> {
    if p.userinfo.is_empty() {
        return Err("vless 缺少 uuid".into());
    }
    let mut m = Mapping::new();
    m.insert(s("type"), s("vless"));
    host_port(&mut m, p);
    m.insert(s("uuid"), s(&p.userinfo));
    m.insert(s("udp"), Value::Bool(true));
    m.insert(s("encryption"), s(get(&p.query, "encryption").unwrap_or("none")));

    let security = get(&p.query, "security").unwrap_or("none");
    if security == "tls" || security == "xtls" || security == "reality" {
        m.insert(s("tls"), Value::Bool(true));
    }
    if let Some(v) = get(&p.query, "sni").or_else(|| get(&p.query, "peer")) {
        m.insert(s("servername"), s(v));
    }
    if let Some(v) = get(&p.query, "fp") {
        m.insert(s("client-fingerprint"), s(v));
    }
    if let Some(v) = get(&p.query, "flow") {
        m.insert(s("flow"), s(v));
    }
    if let Some(v) = get(&p.query, "alpn") {
        m.insert(s("alpn"), alpn_list(v));
    }
    if security == "reality" {
        let mut r = Mapping::new();
        if let Some(v) = get(&p.query, "pbk").or_else(|| get(&p.query, "public-key")) {
            r.insert(s("public-key"), s(v));
        }
        if let Some(v) = get(&p.query, "sid").or_else(|| get(&p.query, "short-id")) {
            r.insert(s("short-id"), s(v));
        }
        if !r.is_empty() {
            m.insert(s("reality-opts"), Value::Mapping(r));
        }
    }
    if insecure(&p.query) {
        m.insert(s("skip-cert-verify"), Value::Bool(true));
    }

    let raw_net = get(&p.query, "type").unwrap_or("tcp");
    let net = if raw_net == "http" { "h2" } else { raw_net };
    m.insert(s("network"), s(net));
    match net {
        "ws" => {
            let mut o = Mapping::new();
            o.insert(s("path"), s(get(&p.query, "path").unwrap_or("/")));
            if let Some(h) = get(&p.query, "host") {
                let mut hd = Mapping::new();
                hd.insert(s("Host"), s(h));
                o.insert(s("headers"), Value::Mapping(hd));
            }
            m.insert(s("ws-opts"), Value::Mapping(o));
        }
        "grpc" => {
            let mut o = Mapping::new();
            o.insert(s("grpc-service-name"), s(get(&p.query, "serviceName").unwrap_or("")));
            m.insert(s("grpc-opts"), Value::Mapping(o));
        }
        "h2" => {
            let mut o = Mapping::new();
            o.insert(s("path"), s(get(&p.query, "path").unwrap_or("/")));
            if let Some(h) = get(&p.query, "host") {
                o.insert(s("host"), Value::Sequence(vec![s(h)]));
            }
            m.insert(s("h2-opts"), Value::Mapping(o));
        }
        _ => {}
    }
    Ok(Node { name: name_of(p, "VLESS 节点"), body: m })
}

fn parse_trojan(p: &Parts) -> Result<Node, String> {
    if p.userinfo.is_empty() {
        return Err("trojan 缺少密码".into());
    }
    let mut m = Mapping::new();
    m.insert(s("type"), s("trojan"));
    host_port(&mut m, p);
    m.insert(s("password"), s(&p.userinfo));
    m.insert(s("udp"), Value::Bool(true));
    if let Some(v) = get(&p.query, "sni").or_else(|| get(&p.query, "peer")) {
        m.insert(s("sni"), s(v));
    }
    if let Some(v) = get(&p.query, "alpn") {
        m.insert(s("alpn"), alpn_list(v));
    }
    if let Some(v) = get(&p.query, "fp").or_else(|| get(&p.query, "client-fingerprint")) {
        m.insert(s("client-fingerprint"), s(v));
    }
    if insecure(&p.query) {
        m.insert(s("skip-cert-verify"), Value::Bool(true));
    }
    let net = get(&p.query, "type").unwrap_or("tcp");
    match net {
        "ws" => {
            m.insert(s("network"), s("ws"));
            let mut o = Mapping::new();
            o.insert(s("path"), s(get(&p.query, "path").unwrap_or("/")));
            if let Some(h) = get(&p.query, "host") {
                let mut hd = Mapping::new();
                hd.insert(s("Host"), s(h));
                o.insert(s("headers"), Value::Mapping(hd));
            }
            m.insert(s("ws-opts"), Value::Mapping(o));
        }
        "grpc" => {
            m.insert(s("network"), s("grpc"));
            let mut o = Mapping::new();
            o.insert(s("grpc-service-name"), s(get(&p.query, "serviceName").unwrap_or("")));
            m.insert(s("grpc-opts"), Value::Mapping(o));
        }
        _ => {}
    }
    Ok(Node { name: name_of(p, "Trojan 节点"), body: m })
}

pub fn b64_encode(data: &[u8]) -> String {
    const STD: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((data.len() + 2) / 3 * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(STD[(n >> 18) as usize & 63] as char);
        out.push(STD[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { STD[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { STD[n as usize & 63] as char } else { '=' });
    }
    out
}

fn b64_decode(input: &str) -> Option<Vec<u8>> {
    if input.len() > MAX_SUBSCRIPTION_BYTES {
        return None;
    }
    const STD: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    const URL: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let table: &[u8] = if input.contains('-') || input.contains('_') { URL } else { STD };
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf: u32 = 0;
    let mut bits = 0;
    let mut symbols = 0;
    let mut padding = 0;
    for c in input.bytes() {
        if c.is_ascii_whitespace() {
            continue;
        }
        if c == b'=' {
            padding += 1;
            if padding > 2 {
                return None;
            }
            continue;
        }
        if padding != 0 {
            return None;
        }
        let val = table.iter().position(|&x| x == c)? as u32;
        symbols += 1;
        buf = (buf << 6) | val;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1 << bits) - 1;
        }
    }
    if symbols % 4 == 1 || buf != 0 || (padding != 0 && (symbols + padding) % 4 != 0) {
        return None;
    }
    Some(out)
}

fn decode_link_base64(value: &str) -> Result<String, String> {
    let bytes = b64_decode(value).ok_or("节点 Base64 编码无效")?;
    let value = String::from_utf8(bytes).map_err(|_| "节点 Base64 不是有效 UTF-8")?;
    Ok(value)
}

/// SIP002 userinfo (明文或 Base64) 及旧式整段 Base64 SS 分享链接。
fn parse_ss(uri: &str) -> Result<Node, String> {
    let rest = uri.split_once("://").unwrap().1;
    let main_end = rest.find(['?', '#']).unwrap_or(rest.len());
    let main = &rest[..main_end];
    let mut p = if main.contains('@') { split_uri(uri)? } else {
        let decoded = decode_link_base64(main)?;
        let (auth, host) = decoded.rsplit_once('@').ok_or("ss 缺少地址")?;
        let mut p = split_uri(&format!("ss://placeholder@{host}{}", &rest[main_end..]))?;
        p.userinfo = auth.to_string();
        p
    };
    if !p.userinfo.contains(':') { p.userinfo = decode_link_base64(&p.userinfo)?; }
    if p.userinfo.chars().any(char::is_control) { return Err("ss 认证信息不能包含控制字符".into()); }
    let (cipher, password) = p.userinfo.split_once(':').ok_or("ss 缺少加密方式或密码")?;
    if cipher.is_empty() || password.is_empty() { return Err("ss 缺少加密方式或密码".into()); }
    let mut m = Mapping::new();
    m.insert(s("type"), s("ss"));
    host_port(&mut m, &p);
    m.insert(s("cipher"), s(cipher));
    m.insert(s("password"), s(password));
    m.insert(s("udp"), Value::Bool(true));
    if let Some(plugin) = get(&p.query, "plugin") {
        let mut fields = plugin.split(';');
        let plugin = match fields.next().unwrap_or("") {
            "obfs-local" | "simple-obfs" => "obfs",
            "v2ray-plugin" => "v2ray-plugin",
            _ => return Err("ss 插件暂不支持,请使用 Clash 格式订阅".into()),
        };
        let mut options = Mapping::new();
        for field in fields.filter(|field| !field.is_empty()) {
            let (key, value) = field.split_once('=').unwrap_or((field, ""));
            let key = match (plugin, key) { ("obfs", "obfs") => "mode", ("obfs", "obfs-host") => "host", _ => key };
            options.insert(s(key), if value.is_empty() { Value::Bool(true) } else { s(value) });
        }
        m.insert(s("plugin"), s(plugin));
        m.insert(s("plugin-opts"), Value::Mapping(options));
    }
    Ok(Node { name: name_of(&p, "Shadowsocks 节点"), body: m })
}

/// v2rayN / v2rayNG 的 vmess://Base64(JSON) 分享格式。
fn parse_vmess(uri: &str) -> Result<Node, String> {
    let rest = uri.split_once("://").unwrap().1;
    let (encoded, fragment) = rest.split_once('#').unwrap_or((rest, ""));
    let decoded = decode_link_base64(&pct(encoded)?)?;
    let value: serde_json::Value = serde_json::from_str(&decoded).map_err(|_| "vmess JSON 无效")?;
    let field = |key: &str| -> String {
        value.get(key).and_then(|v| v.as_str().map(str::to_string).or_else(|| v.as_u64().map(|n| n.to_string()))).unwrap_or_default()
    };
    for key in ["add", "id", "ps", "net", "host", "path", "sni", "scy", "tls", "alpn", "fp"] {
        if field(key).chars().any(char::is_control) { return Err("vmess 字段不能包含控制字符".into()); }
    }
    let host = field("add");
    let authority = if host.contains(':') && !host.starts_with('[') { format!("[{host}]") } else { host };
    if authority.contains(['@', '?', '#']) { return Err("vmess 地址无效".into()); }
    let p = split_uri(&format!("vmess://{authority}:{}", field("port")))?;
    let uuid = field("id");
    if uuid.is_empty() { return Err("vmess 缺少 uuid".into()); }
    let alter_id = match value.get("aid") {
        None => 0,
        Some(_) => field("aid").parse::<u32>().map_err(|_| "vmess alterId 无效")?,
    };
    let cipher = field("scy");
    let mut m = Mapping::new();
    m.insert(s("type"), s("vmess"));
    host_port(&mut m, &p);
    m.insert(s("uuid"), s(&uuid));
    m.insert(s("alterId"), Value::Number(alter_id.into()));
    m.insert(s("cipher"), s(if cipher.is_empty() { "auto" } else { &cipher }));
    m.insert(s("udp"), Value::Bool(true));
    let tls = field("tls");
    if tls == "tls" || tls == "1" || tls == "true" {
        m.insert(s("tls"), Value::Bool(true));
        let sni = field("sni");
        if !sni.is_empty() { m.insert(s("servername"), s(&sni)); }
        let alpn = field("alpn");
        if !alpn.is_empty() { m.insert(s("alpn"), alpn_list(&alpn)); }
        let fp = field("fp");
        if !fp.is_empty() { m.insert(s("client-fingerprint"), s(&fp)); }
    } else if !tls.is_empty() && tls != "none" && tls != "0" && tls != "false" {
        return Err("vmess TLS 类型暂不支持,请使用 Clash 格式订阅".into());
    }
    if matches!(field("allowInsecure").as_str(), "1" | "true") || value.get("allowInsecure").and_then(|v| v.as_bool()) == Some(true) {
        m.insert(s("skip-cert-verify"), Value::Bool(true));
    }
    let network = field("net");
    match network.as_str() {
        "" | "tcp" => {
            if !matches!(field("type").as_str(), "" | "none") { return Err("vmess TCP 伪装暂不支持,请使用 Clash 格式订阅".into()); }
        }
        "ws" | "h2" | "http" | "grpc" => {
            let net = if network == "http" { "h2" } else { &network };
            m.insert(s("network"), s(net));
            let mut opts = Mapping::new();
            let path = field("path");
            let host = field("host");
            match net {
                "ws" => {
                    opts.insert(s("path"), s(if path.is_empty() { "/" } else { &path }));
                    if !host.is_empty() { let mut headers = Mapping::new(); headers.insert(s("Host"), s(&host)); opts.insert(s("headers"), Value::Mapping(headers)); }
                }
                "h2" => {
                    opts.insert(s("path"), s(if path.is_empty() { "/" } else { &path }));
                    if !host.is_empty() { opts.insert(s("host"), alpn_list(&host)); }
                }
                "grpc" => { opts.insert(s("grpc-service-name"), s(&path)); }
                _ => unreachable!(),
            }
            m.insert(s(&format!("{net}-opts")), Value::Mapping(opts));
        }
        _ => return Err("vmess 传输类型暂不支持,请使用 Clash 格式订阅".into()),
    }
    let name = if fragment.is_empty() { field("ps") } else { pct(fragment)? };
    Ok(Node { name: if name.is_empty() { "VMess 节点".into() } else { name }, body: m })
}

fn parse_hysteria2(p: &Parts) -> Result<Node, String> {
    if p.userinfo.is_empty() { return Err("hysteria2 缺少认证信息".into()); }
    let mut m = Mapping::new();
    m.insert(s("type"), s("hysteria2"));
    host_port(&mut m, p);
    m.insert(s("password"), s(&p.userinfo));
    if let Some(v) = get(&p.query, "sni").or_else(|| get(&p.query, "peer")) { m.insert(s("sni"), s(v)); }
    if insecure(&p.query) { m.insert(s("skip-cert-verify"), Value::Bool(true)); }
    if let Some(v) = get(&p.query, "alpn") { m.insert(s("alpn"), alpn_list(v)); }
    if let Some(v) = get(&p.query, "obfs") {
        if v != "salamander" { return Err("hysteria2 混淆类型无效".into()); }
        let password = get(&p.query, "obfs-password").ok_or("hysteria2 缺少混淆密码")?;
        m.insert(s("obfs"), s(v));
        m.insert(s("obfs-password"), s(password));
    }
    for key in ["up", "down"] { if let Some(v) = get(&p.query, key) { m.insert(s(key), s(v)); } }
    Ok(Node { name: name_of(p, "Hysteria2 节点"), body: m })
}

/// 单个链接 → 节点
pub fn parse_uri(uri: &str) -> Result<Node, String> {
    if uri.len() > MAX_URI_BYTES {
        return Err("节点链接超过 16 KiB 上限".into());
    }
    let uri = uri.trim();
    let (scheme, _) = uri.split_once("://").ok_or("缺少 scheme://")?;
    // 不支持的协议不进入任何字段解码,也不在错误中回显凭据。
    if !["tuic", "snell", "anytls", "vless", "trojan", "ss", "vmess", "hysteria2", "hy2"].iter().any(|s| scheme.eq_ignore_ascii_case(s)) {
        return Err("暂不支持的协议".into());
    }
    if scheme.eq_ignore_ascii_case("ss") { return parse_ss(uri); }
    if scheme.eq_ignore_ascii_case("vmess") { return parse_vmess(uri); }
    let p = split_uri(uri)?;
    match scheme.to_ascii_lowercase().as_str() {
        "tuic" => parse_tuic(&p),
        "snell" => parse_snell(&p),
        "anytls" => parse_anytls(&p),
        "vless" => parse_vless(&p),
        "trojan" => parse_trojan(&p),
        "hysteria2" | "hy2" => parse_hysteria2(&p),
        _ => Err("暂不支持的协议".into()),
    }
}

/// 订阅正文 → 原始链接列表(自动识别 base64)
pub fn extract_uris(body: &str) -> Vec<String> {
    if body.len() > MAX_SUBSCRIPTION_BYTES {
        return Vec::new();
    }
    let mut text = body.trim().to_string();
    if !text.contains("://") {
        if let Some(raw) = b64_decode(&text) {
            if let Ok(decoded) = String::from_utf8(raw) {
                text = decoded;
            }
        }
    }
    let mut uris = Vec::new();
    for line in text.lines().map(str::trim).filter(|line| line.contains("://")) {
        if line.len() > MAX_URI_BYTES || uris.len() >= MAX_SUBSCRIPTION_ENTRIES {
            return Vec::new();
        }
        uris.push(line.to_string());
    }
    uris
}

/// 订阅正文 → 节点列表(支持 base64 编码与明文,按行)
pub fn parse_text(body: &str) -> Vec<Node> {
    extract_uris(body).iter().filter_map(|line| parse_uri(line).ok()).collect()
}

/// 订阅正文 → 只保留本客户端能解析的节点链接
pub fn supported_uris(body: &str) -> Vec<String> {
    extract_uris(body)
        .into_iter()
        .filter(|u| parse_uri(u).is_ok())
        .collect()
}

/// 订阅正文 → 夹带的 otter:// 链接(mihomo 不认识,交给 otter-client 二级内核)
pub fn otter_uris(body: &str) -> Vec<String> {
    extract_uris(body)
        .into_iter()
        .filter(|u| u.to_ascii_lowercase().starts_with("otter://"))
        .collect()
}

/// 订阅正文是 Clash 配置(YAML)时,取出 proxies 列表(字段原样保留,交给内核解释)
pub fn clash_proxies(body: &str) -> Vec<Value> {
    if body.len() > MAX_SUBSCRIPTION_BYTES {
        return Vec::new();
    }
    let direct = clash_proxies_of(body);
    if !direct.is_empty() {
        return direct;
    }
    // 有些机场把整份 Clash 配置 base64 之后再返回
    match b64_decode(body.trim()) {
        Some(bytes) => match String::from_utf8(bytes) {
            Ok(text) => clash_proxies_of(&text),
            Err(_) => Vec::new(),
        },
        None => Vec::new(),
    }
}

fn clash_proxies_of(body: &str) -> Vec<Value> {
    let Ok(value) = serde_yaml::from_str::<Value>(body) else {
        return Vec::new();
    };
    let Some(map) = value.as_mapping() else {
        return Vec::new();
    };
    match map.get(&s("proxies")) {
        Some(Value::Sequence(seq)) if seq.len() <= MAX_SUBSCRIPTION_ENTRIES => {
            seq.iter().filter(|v| v.is_mapping()).cloned().collect()
        }
        _ => Vec::new(),
    }
}

/// Explain formats which cannot supply inline nodes; never include subscription secrets.
pub fn empty_subscription_hint(body: &str) -> &'static str {
    if body.len() <= MAX_SUBSCRIPTION_BYTES {
        let decoded = b64_decode(body.trim()).and_then(|bytes| String::from_utf8(bytes).ok());
        for text in [Some(body), decoded.as_deref()].into_iter().flatten() {
            if let Ok(value) = serde_yaml::from_str::<Value>(text) {
                if value.get("proxy-providers").and_then(Value::as_mapping).map(|providers| !providers.is_empty()).unwrap_or(false) {
                    return "这份 Clash 配置只有 proxy-providers，节点需由内核加载 provider；OTTO 当前导入需要内联 proxies，请改用含 proxies 的 Clash 订阅或 URI 节点订阅";
                }
                if value.get("outbounds").is_some() {
                    return "这份是 sing-box 格式，请在订阅服务中切换为 Clash 格式后重新导入";
                }
            }
        }
        if body.trim_start().starts_with('{') { return "返回的是 JSON，不是节点列表；请确认链接是订阅地址（带 token）"; }
    }
    "订阅里没有有效节点；支持 SS/VMess/Hysteria2(hy2)/TUIC/Snell/AnyTLS/VLESS/Trojan/otter 或 Clash proxies，请检查分享格式或改用 Clash 订阅"
}

fn unique_name(raw: &str, seen: &mut HashSet<String>, next: &mut HashMap<String, usize>) -> String {
    if seen.insert(raw.to_string()) {
        return raw.to_string();
    }
    let suffix = next.entry(raw.to_string()).or_insert(2);
    loop {
        let candidate = format!("{} {}", raw, suffix);
        *suffix += 1;
        if seen.insert(candidate.clone()) {
            return candidate;
        }
    }
}

/// 同一订阅里重名节点加序号,避免 mihomo 报错;重复名称只查找一次各序号。
pub fn dedupe(nodes: &mut [Node]) {
    let mut seen = HashSet::new();
    let mut next = HashMap::new();
    for node in nodes {
        node.name = unique_name(&node.name, &mut seen, &mut next);
    }
}

/// 启动、停机预览与预选共用相同输入及最终命名路径。
pub fn profile_inputs(profile: &crate::model::Profile) -> Result<(Vec<Node>, Vec<Value>, Vec<String>), String> {
    let mut nodes = Vec::new();
    for (index, uri) in profile.nodes.iter().enumerate() {
        nodes.push(parse_uri(uri).map_err(|e| format!("第 {} 个节点无效: {e}", index + 1))?);
    }
    dedupe(&mut nodes);
    let clash = profile.clash_yaml.as_deref().map(clash_proxies).unwrap_or_default();
    let mut seen = HashSet::new();
    let links: Vec<String> = profile.otter_links.iter().map(|link| link.trim()).filter(|link| !link.is_empty())
        .filter(|link| seen.insert((*link).to_string())).map(str::to_string).collect();
    if nodes.is_empty() && clash.is_empty() && links.is_empty() {
        if let Some(body) = profile.clash_yaml.as_deref() { return Err(empty_subscription_hint(body).into()); }
    }
    Ok((nodes, clash, links))
}

/// otter:// 链接的 #片段 就是订阅给出的节点名(例如 KR-DANDAN-www.apple.com)。
/// 这里解码百分号转义并去掉控制字符;没有片段时回退到序号名。
pub fn otter_display_name(link: &str, index: usize) -> String {
    fn hex_value(byte: u8) -> Option<u8> {
        match byte {
            b'0'..=b'9' => Some(byte - b'0'),
            b'a'..=b'f' => Some(byte - b'a' + 10),
            b'A'..=b'F' => Some(byte - b'A' + 10),
            _ => None,
        }
    }
    fn decode(text: &str) -> String {
        let bytes = text.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'%' && i + 2 < bytes.len() {
                if let (Some(high), Some(low)) = (hex_value(bytes[i + 1]), hex_value(bytes[i + 2])) {
                    out.push(high * 16 + low);
                    i += 3;
                    continue;
                }
            }
            out.push(bytes[i]);
            i += 1;
        }
        String::from_utf8_lossy(&out).to_string()
    }
    let decoded = link.split_once('#').map(|(_, fragment)| decode(fragment)).unwrap_or_default();
    let cleaned: String = decoded.chars().filter(|c| !c.is_control()).collect();
    let cleaned = cleaned.trim();
    if cleaned.is_empty() {
        return if index == 0 { "Otter".to_string() } else { format!("Otter {}", index + 1) };
    }
    // 订阅把 SNI(如 www.apple.com) 拼在片段末尾,那只是 TLS server_name,不是节点名。
    // 节点名取前面的主机名并加 -otter 后缀,与订阅里 mihomo 节点的命名方式保持一致。
    let host = strip_sni_suffix(cleaned);
    if host.ends_with("-otter") { return host.chars().take(64).collect(); }
    format!("{host}-otter").chars().take(64).collect()
}

/// 去掉片段末尾的 `<主机名>.<域名>` 段;片段本身不含点号时原样返回。
fn strip_sni_suffix(name: &str) -> &str {
    match name.rsplit_once('-') {
        Some((head, tail)) if !head.is_empty() && tail.contains('.') => head,
        _ => name,
    }
}

pub fn preview_otter(links: &[String]) -> Vec<(String, u16)> {
    links.iter().enumerate().map(|(index, link)| (otter_display_name(link, index), 1080)).collect()
}

pub fn preview_nodes(settings: &Settings, profile: &crate::model::Profile) -> Result<Vec<crate::model::ProxyNode>, String> {
    let (nodes, clash, links) = profile_inputs(profile)?;
    if nodes.is_empty() && clash.is_empty() && links.is_empty() { return Ok(Vec::new()); }
    // 直接使用启动配置的最终成员列表，包含重名/保留名处理、Otter 和 DIRECT。
    let text = build_config_checked(settings, &nodes, &clash, &preview_otter(&links), None)?;
    let config: Value = serde_yaml::from_str(&text).map_err(|_| "读取节点预览失败")?;
    let members = config["proxy-groups"].as_sequence()
        .and_then(|groups| groups.iter().find(|group| group["name"].as_str() == Some("节点选择")))
        .and_then(|group| group["proxies"].as_sequence()).ok_or("节点选择组不存在")?;
    let selected = members.first().and_then(Value::as_str).unwrap_or("");
    let entries = config["proxies"].as_sequence().ok_or("节点列表无效")?;
    let kinds: HashMap<&str, &str> = entries.iter().filter_map(|entry| {
        Some((entry["name"].as_str()?, entry["type"].as_str()?))
    }).collect();
    Ok(members.iter().filter_map(|member| member.as_str()).map(|name| crate::model::ProxyNode {
        name: name.into(), group: "节点选择".into(), delay: None, selected: name == selected, selectable: true,
        kind: match name { "自动选择" => "URLTest", "DIRECT" => "Direct", _ => kinds.get(name).copied().unwrap_or("Clash") }.into(),
    }).collect())
}

/// 仅返回候选设置；调用方负责版本、持久化和运行会话事务。
pub fn selection_candidate(settings: &Settings, profiles: &[crate::model::Profile], group: &str, name: &str) -> Result<Settings, String> {
    if group != "节点选择" { return Err("该代理组由内核自动选择，请在「节点选择」组预选节点".into()); }
    let profile = profiles.iter().find(|profile| profile.id == settings.active_profile).ok_or("请先在订阅页启用一份含节点的配置")?;
    if !preview_nodes(settings, profile)?.iter().any(|node| node.name == name) { return Err("所选节点已不在当前配置中，请刷新后重试".into()); }
    let mut candidate = settings.clone();
    candidate.proxy_selections.insert(profile.id, name.to_string());
    Ok(candidate)
}

/// 桌面 TUN 模式下 Otter 二级内核的旁路信息,防止 otter-client 出站回环进入 TUN。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OtterBypass {
    pub process_names: Vec<String>,
    pub domains: Vec<String>,
    pub ipv4s: Vec<std::net::Ipv4Addr>,
    pub ipv6s: Vec<std::net::Ipv6Addr>,
}

fn is_bypassable_ipv4(ip: std::net::Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    !ip.is_loopback() && !ip.is_unspecified() && !(a == 198 && (b == 18 || b == 19))
}

fn is_bypassable_ipv6(ip: std::net::Ipv6Addr) -> bool {
    !ip.is_loopback() && !ip.is_unspecified()
}

fn valid_bypass_domain(host: &str) -> Option<String> {
    let host = host.trim();
    if host.is_empty()
        || host.parse::<std::net::IpAddr>().is_ok()
        || host.starts_with('.')
        || host.ends_with('.')
        || host.split('.').any(|label| label.is_empty())
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.' || b == b'_')
    {
        return None;
    }
    Some(host.to_ascii_lowercase())
}

fn push_bypass_ip(
    ip: std::net::IpAddr,
    ipv4s: &mut Vec<std::net::Ipv4Addr>,
    ipv6s: &mut Vec<std::net::Ipv6Addr>,
    seen_v4: &mut HashSet<std::net::Ipv4Addr>,
    seen_v6: &mut HashSet<std::net::Ipv6Addr>,
) {
    match ip {
        std::net::IpAddr::V4(v4) => {
            if is_bypassable_ipv4(v4) && seen_v4.insert(v4) {
                ipv4s.push(v4);
            }
        }
        std::net::IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                if is_bypassable_ipv4(v4) && seen_v4.insert(v4) {
                    ipv4s.push(v4);
                }
            } else if is_bypassable_ipv6(v6) && seen_v6.insert(v6) {
                ipv6s.push(v6);
            }
        }
    }
}

impl OtterBypass {
    pub fn from_hosts_with_resolver(
        hosts: &[String],
        process_names: Vec<String>,
        resolve: impl Fn(&str) -> Vec<std::net::IpAddr>,
    ) -> Self {
        let mut domains = Vec::new();
        let mut ipv4s = Vec::new();
        let mut ipv6s = Vec::new();
        let mut seen_domains = HashSet::new();
        let mut seen_v4 = HashSet::new();
        let mut seen_v6 = HashSet::new();
        for host in hosts {
            let trimmed = host.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Ok(ip) = trimmed.parse::<std::net::IpAddr>() {
                push_bypass_ip(ip, &mut ipv4s, &mut ipv6s, &mut seen_v4, &mut seen_v6);
            } else if let Some(domain) = valid_bypass_domain(trimmed) {
                if seen_domains.insert(domain.clone()) {
                    for ip in resolve(&domain) {
                        push_bypass_ip(ip, &mut ipv4s, &mut ipv6s, &mut seen_v4, &mut seen_v6);
                    }
                    domains.push(domain);
                }
            }
        }
        Self { process_names, domains, ipv4s, ipv6s }
    }

    /// 在启动 mihomo(TUN 尚未接管系统路由)之前,尽力解析 Otter 域名服务器得到真实 IP。
    /// 离线或 DNS 超时不会导致启动失败,最长阻塞 2 秒。
    pub fn resolve(hosts: &[String], process_names: Vec<String>) -> Self {
        use std::net::ToSocketAddrs;
        let mut unique_domains = Vec::new();
        let mut seen_domains = HashSet::new();
        for host in hosts {
            if let Some(domain) = valid_bypass_domain(host) {
                if seen_domains.insert(domain.clone()) {
                    unique_domains.push(domain);
                }
            }
        }
        let mut resolved_map: HashMap<String, Vec<std::net::IpAddr>> = HashMap::new();
        if !unique_domains.is_empty() {
            let (tx, rx) = std::sync::mpsc::channel();
            for domain in &unique_domains {
                let tx = tx.clone();
                let d = domain.clone();
                std::thread::spawn(move || {
                    let ips = (d.as_str(), 443u16)
                        .to_socket_addrs()
                        .map(|iter| iter.map(|addr| addr.ip()).collect::<Vec<_>>())
                        .unwrap_or_default();
                    let _ = tx.send((d, ips));
                });
            }
            drop(tx);
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
            for _ in 0..unique_domains.len() {
                let Some(remaining) = deadline.checked_duration_since(std::time::Instant::now()) else {
                    break;
                };
                match rx.recv_timeout(remaining) {
                    Ok((domain, ips)) => {
                        resolved_map.insert(domain, ips);
                    }
                    Err(_) => break,
                }
            }
        }
        Self::from_hosts_with_resolver(hosts, process_names, |domain| {
            resolved_map.get(domain).cloned().unwrap_or_default()
        })
    }
}

/// 按与 `render_config` 完全一致的保留名/去重顺序,计算每条 `otter_links` 最终渲染出的代理节点名。
pub fn resolved_otter_names(nodes: &[Node], clash: &[Value], otter_links: &[String]) -> Vec<String> {
    let mut seen: HashSet<String> = ["自动选择", "节点选择", "DIRECT", "REJECT", "GLOBAL"]
        .into_iter()
        .map(str::to_string)
        .collect();
    let mut next = HashMap::new();
    for n in nodes {
        unique_name(&n.name, &mut seen, &mut next);
    }
    for p in clash {
        if let Some(m) = p.as_mapping() {
            let raw = m.get(&s("name")).and_then(|v| v.as_str()).unwrap_or("节点");
            unique_name(raw, &mut seen, &mut next);
        }
    }
    otter_links
        .iter()
        .enumerate()
        .map(|(index, link)| {
            let raw = otter_display_name(link, index);
            unique_name(&raw, &mut seen, &mut next)
        })
        .collect()
}

/// Android 只能激活单条 Otter 句柄:按最终去重节点名定位当前选中的 Otter 链接索引(未命中则回退 0)。
pub fn select_android_otter_index(
    nodes: &[Node],
    clash: &[Value],
    otter_links: &[String],
    selected: Option<&str>,
) -> usize {
    let names = resolved_otter_names(nodes, clash, otter_links);
    selected
        .and_then(|target| names.iter().position(|name| name == target))
        .unwrap_or(0)
}

/// 若 `proxy_name` 对应配置中的某个 Otter 节点,返回其原始 `otter://` 链接。
pub fn otter_link_for_proxy_name(
    nodes: &[Node],
    clash: &[Value],
    otter_links: &[String],
    proxy_name: &str,
) -> Option<String> {
    let names = resolved_otter_names(nodes, clash, otter_links);
    names
        .iter()
        .position(|name| name == proxy_name)
        .and_then(|idx| otter_links.get(idx).cloned())
}

/// 生成完整 config.yaml
///
/// `otter` 里每项 (名称, 本地端口) 追加一条指向 otter-client 的 socks5 出站,
/// 让 otter 节点与常规协议共用同一套分组/规则。
pub fn build_config(settings: &Settings, nodes: &[Node], otter: &[(String, u16)]) -> String {
    build_config_full(settings, nodes, &[], otter, None)
}

/// `clash` 是 Clash 格式订阅(?format=clash)里 proxies 列表的条目,原样并入生成的配置,
/// 这样 vmess/hysteria2/ss 等本客户端不解析的协议也能交给内核处理。
/// `tun_fd` 有值表示虚拟网卡接口由外部(Android VpnService)建好,内核直接用这个 fd
pub fn build_config_full(
    settings: &Settings,
    nodes: &[Node],
    clash: &[Value],
    otter: &[(String, u16)],
    tun_fd: Option<i32>,
) -> String {
    render_config(settings, nodes, clash, otter, tun_fd, &OtterBypass::default()).unwrap_or_default()
}

fn validate_config_inputs(
    nodes: &[Node],
    clash: &[Value],
    otter: &[(String, u16)],
) -> Result<(), String> {
    let count = nodes.len().saturating_add(clash.len()).saturating_add(otter.len());
    if count == 0 {
        return Err("没有可用代理出口,请检查当前配置及 Otter 是否已就绪".into());
    }
    if count > MAX_SUBSCRIPTION_ENTRIES {
        return Err("代理出口数量超过 10000 上限".into());
    }
    if nodes.iter().any(|node| node_kind(node).trim().is_empty()) {
        return Err("节点缺少协议类型".into());
    }
    if clash.iter().any(|value| {
        value.as_mapping().and_then(|map| map.get(&s("type"))).and_then(Value::as_str)
            .map_or(true, |kind| kind.trim().is_empty())
    }) {
        return Err("Clash 节点必须是包含 type 的映射".into());
    }
    if otter.iter().any(|(_, port)| *port == 0) {
        return Err("Otter SOCKS 出口端口无效".into());
    }
    Ok(())
}

/// 内核启动/重载使用此入口:没有出口时返回错误,不把代理请求隐式改为直连。
/// Clash 节点只检查结构和 type,保留协议扩展字段,完整协议验证仍由内核负责。
pub fn build_config_checked(
    settings: &Settings,
    nodes: &[Node],
    clash: &[Value],
    otter: &[(String, u16)],
    tun_fd: Option<i32>,
) -> Result<String, String> {
    build_config_checked_with_bypass(settings, nodes, clash, otter, tun_fd, &OtterBypass::default())
}

pub fn build_config_checked_with_bypass(
    settings: &Settings,
    nodes: &[Node],
    clash: &[Value],
    otter: &[(String, u16)],
    tun_fd: Option<i32>,
    bypass: &OtterBypass,
) -> Result<String, String> {
    validate_config_inputs(nodes, clash, otter)?;
    render_config(settings, nodes, clash, otter, tun_fd, bypass)
}

fn render_config(
    settings: &Settings,
    nodes: &[Node],
    clash: &[Value],
    otter: &[(String, u16)],
    tun_fd: Option<i32>,
    bypass: &OtterBypass,
) -> Result<String, String> {
    let mut root = Mapping::new();
    let put = |m: &mut Mapping, k: &str, v: Value| {
        m.insert(s(k), v);
    };
    put(&mut root, "mixed-port", Value::Number(settings.mixed_port.into()));
    put(&mut root, "allow-lan", Value::Bool(settings.allow_lan));
    put(&mut root, "bind-address", s(if settings.allow_lan { "*" } else { "127.0.0.1" }));
    put(&mut root, "mode", s(&settings.mode));
    put(&mut root, "log-level", s(&settings.log_level));
    put(&mut root, "ipv6", Value::Bool(settings.ipv6));
    put(
        &mut root,
        "external-controller",
        s(&format!("127.0.0.1:{}", settings.ctl_port)),
    );
    put(&mut root, "secret", s(&settings.ctl_secret));
    // 非 root Android 的 SELinux 禁止内核扫描 /proc/net/tcp 查进程 UID，tun_fd 模式下必须关闭。
    put(&mut root, "find-process-mode", s(if tun_fd.is_some() { "off" } else { "strict" }));
    put(&mut root, "unified-delay", Value::Bool(true));
    put(&mut root, "tcp-concurrent", Value::Bool(true));

    if settings.tun {
        // TUN 模式下开启 SNI/Host 嗅探并覆盖目标域名：即使 DNS 被缓存、走 DoH 或 Windows SMHNR 泄漏，
        // 也能把 TLS/HTTP/QUIC 原始 IP 连接还原为域名发给上游（含 Otter SOCKS5）。
        let mut sniffer = Mapping::new();
        sniffer.insert(s("enable"), Value::Bool(true));
        sniffer.insert(s("parse-pure-ip"), Value::Bool(true));
        sniffer.insert(s("override-destination"), Value::Bool(true));
        let mut sniff = Mapping::new();
        let mut http_sniff = Mapping::new();
        http_sniff.insert(s("ports"), Value::Sequence(vec![Value::Number(80.into()), s("8080-8880")]));
        http_sniff.insert(s("override-destination"), Value::Bool(true));
        sniff.insert(s("HTTP"), Value::Mapping(http_sniff));
        let mut tls_sniff = Mapping::new();
        tls_sniff.insert(s("ports"), Value::Sequence(vec![Value::Number(443.into()), Value::Number(8443.into())]));
        sniff.insert(s("TLS"), Value::Mapping(tls_sniff));
        let mut quic_sniff = Mapping::new();
        quic_sniff.insert(s("ports"), Value::Sequence(vec![Value::Number(443.into()), Value::Number(8443.into())]));
        sniff.insert(s("QUIC"), Value::Mapping(quic_sniff));
        sniffer.insert(s("sniff"), Value::Mapping(sniff));
        put(&mut root, "sniffer", Value::Mapping(sniffer));
    }

    let mut profile = Mapping::new();
    // App-owned per-profile choice must win over an old core cache.
    profile.insert(s("store-selected"), Value::Bool(false));
    profile.insert(s("store-fake-ip"), Value::Bool(true));
    put(&mut root, "profile", Value::Mapping(profile));

    let mut bypass_domains: Vec<String> = Vec::new();
    let mut seen_domains = HashSet::new();
    for raw in &bypass.domains {
        if let Some(domain) = valid_bypass_domain(raw) {
            if seen_domains.insert(domain.clone()) {
                bypass_domains.push(domain);
            }
        }
    }
    let mut bypass_ipv4s: Vec<std::net::Ipv4Addr> = Vec::new();
    let mut seen_v4 = HashSet::new();
    for &ip in &bypass.ipv4s {
        if is_bypassable_ipv4(ip) && seen_v4.insert(ip) {
            bypass_ipv4s.push(ip);
        }
    }
    let mut bypass_ipv6s: Vec<std::net::Ipv6Addr> = Vec::new();
    let mut seen_v6 = HashSet::new();
    for &ip in &bypass.ipv6s {
        if let Some(v4) = ip.to_ipv4_mapped() {
            if is_bypassable_ipv4(v4) && seen_v4.insert(v4) {
                bypass_ipv4s.push(v4);
            }
        } else if is_bypassable_ipv6(ip) && seen_v6.insert(ip) {
            bypass_ipv6s.push(ip);
        }
    }

    let mut dns = Mapping::new();
    dns.insert(s("enable"), Value::Bool(true));
    dns.insert(s("ipv6"), Value::Bool(settings.ipv6));
    dns.insert(s("enhanced-mode"), s("fake-ip"));
    dns.insert(s("fake-ip-range"), s("198.18.0.1/16"));
    if settings.tun || !bypass_domains.is_empty() {
        const BASE_FAKE_IP_FILTER: &[&str] = &[
            "*.lan",
            "*.local",
            "localhost.ptlogin2.qq.com",
            "+.msftconnecttest.com",
            "+.msftncsi.com",
            "dns.msftncsi.com",
            "time.*.com",
            "ntp.*.com",
        ];
        let mut fake_ip_filter: Vec<Value> = BASE_FAKE_IP_FILTER.iter().map(|d| s(d)).collect();
        for domain in &bypass_domains {
            if !BASE_FAKE_IP_FILTER.iter().any(|base| base.eq_ignore_ascii_case(domain)) {
                fake_ip_filter.push(s(domain));
            }
        }
        dns.insert(s("fake-ip-filter"), Value::Sequence(fake_ip_filter));
    }
    dns.insert(
        s("default-nameserver"),
        Value::Sequence(vec![s("223.5.5.5"), s("1.1.1.1")]),
    );
    dns.insert(
        s("proxy-server-nameserver"),
        Value::Sequence(vec![
            s("223.5.5.5"),
            s("119.29.29.29"),
            s("https://doh.pub/dns-query"),
        ]),
    );
    dns.insert(
        s("nameserver"),
        Value::Sequence(vec![s("https://doh.pub/dns-query"), s("https://dns.alidns.com/dns-query")]),
    );
    dns.insert(
        s("fallback"),
        Value::Sequence(vec![s("https://1.1.1.1/dns-query"), s("https://dns.google/dns-query")]),
    );
    // GeoIP filtering defaults to true in mihomo, even when DNS is disabled.
    // Explicit CIDR filtering keeps fallback useful without requiring Country.mmdb.
    let mut fallback_filter = Mapping::new();
    fallback_filter.insert(s("geoip"), Value::Bool(false));
    fallback_filter.insert(s("ipcidr"), Value::Sequence(vec![s("240.0.0.0/4"), s("0.0.0.0/32")]));
    dns.insert(s("fallback-filter"), Value::Mapping(fallback_filter));
    put(&mut root, "dns", Value::Mapping(dns));

    if settings.tun {
        let mut tun = Mapping::new();
        tun.insert(s("enable"), Value::Bool(true));
        // gVisor 用户态协议栈在非 root Android VpnService 与 Windows（防火墙/Hyper-V/WSL 共存）下
        // 均稳定接管 TCP+UDP，避免 mixed/system 栈的内核回弹丢包。
        tun.insert(s("stack"), s("gvisor"));
        tun.insert(s("dns-hijack"), Value::Sequence(vec![s("any:53"), s("tcp://any:53")]));
        match tun_fd {
            // 接口已由 VpnService 建好:地址/路由/MTU 都在系统侧,内核只接管 fd
            Some(fd) => {
                tun.insert(s("file-descriptor"), Value::from(fd as i64));
                tun.insert(s("auto-route"), Value::Bool(false));
                tun.insert(s("auto-detect-interface"), Value::Bool(false));
            }
            None => {
                tun.insert(s("device"), s("OTTO"));
                tun.insert(s("auto-route"), Value::Bool(true));
                tun.insert(s("auto-detect-interface"), Value::Bool(true));
                tun.insert(s("endpoint-independent-nat"), Value::Bool(true));
                // 桌面 TUN 始终排除环回/局域网/组播与 Otter 上游服务器 IP，防止全局/规则模式下局部流量与 Otter 回环。
                const BASE_ROUTE_EXCLUDE: &[&str] = &[
                    "127.0.0.0/8",
                    "10.0.0.0/8",
                    "172.16.0.0/12",
                    "192.168.0.0/16",
                    "169.254.0.0/16",
                    "100.64.0.0/10",
                    "224.0.0.0/4",
                    "255.255.255.255/32",
                    "::1/128",
                    "fc00::/7",
                    "fe80::/10",
                ];
                let mut route_exclude: Vec<Value> = BASE_ROUTE_EXCLUDE.iter().map(|cidr| s(cidr)).collect();
                for ip in &bypass_ipv4s {
                    route_exclude.push(s(&format!("{ip}/32")));
                }
                for ip in &bypass_ipv6s {
                    route_exclude.push(s(&format!("{ip}/128")));
                }
                tun.insert(s("route-exclude-address"), Value::Sequence(route_exclude));
            }
        }
        put(&mut root, "tun", Value::Mapping(tun));
    }

    let mut proxies: Vec<Value> = Vec::new();
    let mut names: Vec<Value> = Vec::new();
    // 节点、生成的代理组和 mihomo 内置项共用命名空间,先占用保留名。
    let mut seen: HashSet<String> = ["自动选择", "节点选择", "DIRECT", "REJECT", "GLOBAL"]
        .into_iter().map(str::to_string).collect();
    let mut next = HashMap::new();
    for n in nodes {
        let mut body = n.body.clone();
        let name = unique_name(&n.name, &mut seen, &mut next);
        body.insert(s("name"), s(&name));
        names.push(s(&name));
        proxies.push(Value::Mapping(body));
    }
    // Clash 订阅来的节点原样并入(名称冲突时加序号,避免内核报错)
    for p in clash {
        let mut item = p.clone();
        if let Some(m) = item.as_mapping_mut() {
            let raw = m
                .get(&s("name"))
                .and_then(|v| v.as_str())
                .unwrap_or("节点")
                .to_string();
            let candidate = unique_name(&raw, &mut seen, &mut next);
            m.insert(s("name"), s(&candidate));
            names.push(s(&candidate));
        }
        proxies.push(item);
    }
    for (name, port) in otter {
        let name = unique_name(name, &mut seen, &mut next);
        let mut ot = Mapping::new();
        ot.insert(s("name"), s(&name));
        ot.insert(s("type"), s("socks5"));
        ot.insert(s("server"), s("127.0.0.1"));
        ot.insert(s("port"), Value::Number((*port).into()));
        ot.insert(s("udp"), Value::Bool(true));
        names.push(s(&name));
        proxies.push(Value::Mapping(ot));
    }
    put(&mut root, "proxies", Value::Sequence(proxies));

    let mut groups: Vec<Value> = Vec::new();
    if !names.is_empty() {
        let mut auto = Mapping::new();
        auto.insert(s("name"), s("自动选择"));
        auto.insert(s("type"), s("url-test"));
        auto.insert(s("url"), s(&settings.test_url));
        auto.insert(s("interval"), Value::Number(300.into()));
        auto.insert(s("tolerance"), Value::Number(50.into()));
        auto.insert(s("proxies"), Value::Sequence(names.clone()));
        groups.push(Value::Mapping(auto));

        let mut sel = Mapping::new();
        sel.insert(s("name"), s("节点选择"));
        sel.insert(s("type"), s("select"));
        let mut members = vec![s("自动选择")];
        members.extend(names.clone());
        members.push(s("DIRECT"));
        if let Some(chosen) = settings.proxy_selections.get(&settings.active_profile) {
            if let Some(index) = members.iter().position(|member| member.as_str() == Some(chosen.as_str())) {
                let member = members.remove(index);
                members.insert(0, member);
            }
        }
        sel.insert(s("proxies"), Value::Sequence(members));
        groups.push(Value::Mapping(sel));
    } else {
        let mut sel = Mapping::new();
        sel.insert(s("name"), s("节点选择"));
        sel.insert(s("type"), s("select"));
        sel.insert(s("proxies"), Value::Sequence(vec![s("REJECT")]));
        groups.push(Value::Mapping(sel));
    }
    // mihomo otherwise creates GLOBAL with DIRECT as its first member. Route
    // global mode through the same selector used by the app and rule mode.
    let mut global = Mapping::new();
    global.insert(s("name"), s("GLOBAL"));
    global.insert(s("type"), s("select"));
    global.insert(s("proxies"), Value::Sequence(vec![s("节点选择")]));
    groups.push(Value::Mapping(global));
    put(&mut root, "proxy-groups", Value::Sequence(groups));

    // Otter 二级内核直连旁路规则置于最前,防止在规则模式下被默认策略捕获回环。
    let mut rules: Vec<Value> = Vec::new();
    let mut proc_names: Vec<String> = Vec::new();
    let mut push_proc = |raw: &str| {
        let name = raw.trim();
        if name.is_empty() || name.contains(',') || name.chars().any(char::is_control) {
            return;
        }
        let dup = if cfg!(windows) {
            proc_names.iter().any(|existing| existing.eq_ignore_ascii_case(name))
        } else {
            proc_names.iter().any(|existing| existing == name)
        };
        if !dup {
            proc_names.push(name.to_string());
        }
    };
    if !otter.is_empty() && tun_fd.is_none() {
        #[cfg(windows)]
        push_proc("otter-client.exe");
        #[cfg(all(not(windows), not(target_os = "android")))]
        push_proc("otter-client");
    }
    for proc_name in &bypass.process_names {
        push_proc(proc_name);
    }
    for proc_name in proc_names {
        rules.push(s(&format!("PROCESS-NAME,{proc_name},DIRECT")));
    }
    for domain in &bypass_domains {
        rules.push(s(&format!("DOMAIN,{domain},DIRECT")));
    }
    for ip in &bypass_ipv4s {
        rules.push(s(&format!("IP-CIDR,{ip}/32,DIRECT,no-resolve")));
    }
    for ip in &bypass_ipv6s {
        rules.push(s(&format!("IP-CIDR6,{ip}/128,DIRECT,no-resolve")));
    }
    // Private ranges do not require a GeoIP database or a first-run download.
    rules.extend([
        s("IP-CIDR,127.0.0.0/8,DIRECT,no-resolve"),
        s("IP-CIDR,10.0.0.0/8,DIRECT,no-resolve"),
        s("IP-CIDR,172.16.0.0/12,DIRECT,no-resolve"),
        s("IP-CIDR,192.168.0.0/16,DIRECT,no-resolve"),
        s("IP-CIDR,169.254.0.0/16,DIRECT,no-resolve"),
        s("IP-CIDR,100.64.0.0/10,DIRECT,no-resolve"),
        s("IP-CIDR6,::1/128,DIRECT,no-resolve"),
        s("IP-CIDR6,fc00::/7,DIRECT,no-resolve"),
        s("IP-CIDR6,fe80::/10,DIRECT,no-resolve"),
        s("MATCH,节点选择"),
    ]);
    put(&mut root, "rules", Value::Sequence(rules));

    let mut head = String::from("# 由 OTTO 生成,请勿手工编辑\n");
    head.push_str(&serde_yaml::to_string(&root).map_err(|_| "生成代理配置失败")?);
    Ok(head)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Settings;

    #[test]
    fn otter_node_names_come_from_the_uri_fragment() {
        let link = format!("otter://AAAA?x=1#KR%2DDANDAN%2Dwww.apple.com");
        assert_eq!(otter_display_name(&link, 0), "KR-DANDAN-otter");
        assert_eq!(otter_display_name("otter://AAAA#JP-TKY", 3), "JP-TKY-otter");
        // 已经带 -otter 后缀的片段不重复追加
        assert_eq!(otter_display_name("otter://AAAA#SG-HZ-otter", 1), "SG-HZ-otter");
        // 没有片段或片段为空时退回序号名,保持旧界面习惯。
        assert_eq!(otter_display_name("otter://AAAA", 0), "Otter");
        assert_eq!(otter_display_name("otter://AAAA#", 4), "Otter 5");
        // 片段里的控制字符被剔除,超长名字截断。
        assert_eq!(otter_display_name("otter://A#SG%0AHZ", 0), "SGHZ-otter");
        let long = format!("otter://A#{}", "x".repeat(80));
        assert_eq!(otter_display_name(&long, 0).chars().count(), 64);
    }

    const VLESS: &str = "vless://11111111-2222-3333-4444-555555555555@vl.example.com:443?encryption=none&security=reality&sni=www.microsoft.com&fp=chrome&pbk=PUBKEY123&sid=abcd&type=ws&path=%2Fws%3Fed%3D2048&host=cdn.example.com&flow=xtls-rprx-vision#VLESS-REALITY-WS";
    const TUIC: &str = "tuic://11111111-2222-3333-4444-555555555555:pa%40ss@tuic.example.com:443?congestion_control=bbr&udp_relay_mode=native&alpn=h3&sni=tuic.example.com&allow_insecure=1#TUIC-BBR";
    const SNELL: &str = "snell://PSK123456789@snell.example.com:8443?version=4&obfs=http&obfs-host=bing.com#SNELL-V4";
    const ANYTLS: &str = "anytls://pw-anytls@any.example.com:8443?sni=any.example.com&fp=chrome&insecure=1#ANYTLS";

    fn node(uri: &str) -> Node {
        parse_uri(uri).unwrap_or_else(|e| panic!("解析失败 {uri}: {e}"))
    }

    fn body_json(n: &Node) -> serde_json::Value {
        serde_json::to_value(&n.body).unwrap()
    }

    #[test]
    fn extract_otter_links() {
        let base = [VLESS, TUIC, "otter://AAAA?x=1#n1", ANYTLS].join("\n");
        let enc = crate::proxy::b64_encode(base.as_bytes());
        let body = format!("{enc}\n");
        assert_eq!(otter_uris(&body), vec!["otter://AAAA?x=1#n1".to_string()]);
        assert_eq!(supported_uris(&body).len(), 3);
        // 明文订阅同样能识别
        assert_eq!(otter_uris("otter://a\notter://b\n").len(), 2);
    }

    #[test]
    fn common_uri_protocols_import_from_plain_and_base64_subscriptions() {
        let ss = format!("ss://{}@ss.example.com:8388#SS", b64_encode(b"aes-128-gcm:secret"));
        let vmess = format!("vmess://{}", b64_encode(br#"{"v":"2","ps":"VMess","add":"vm.example.com","port":"443","id":"uuid","aid":"0","scy":"auto","net":"ws","path":"/websocket","host":"cdn.example.com","tls":"tls","sni":"tls.example.com","alpn":"h2,http/1.1","fp":"chrome"}"#));
        let hy2 = "hy2://pa%3Ass@[2001:db8::1]:443?sni=hy.example.com&insecure=1&obfs=salamander&obfs-password=mask#HY2";
        let body = [ss.as_str(), vmess.as_str(), hy2].join("\n");
        for subscription in [&body, &b64_encode(body.as_bytes())] {
            let uris = supported_uris(subscription);
            assert_eq!(uris.len(), 3, "common protocols must not silently disappear");
            let nodes = parse_text(subscription);
            assert_eq!(nodes.iter().map(node_kind).collect::<Vec<_>>(), ["ss", "vmess", "hysteria2"]);
            let config: Value = serde_yaml::from_str(&build_config_checked(&Settings::default(), &nodes, &[], &[], None).unwrap()).unwrap();
            assert_eq!(config["proxies"].as_sequence().unwrap().len(), 3);
        }
        let value = body_json(&node(&vmess));
        assert_eq!(value["uuid"], "uuid");
        assert_eq!(value["alterId"], 0);
        assert_eq!(value["tls"], true);
        assert_eq!(value["servername"], "tls.example.com");
        assert_eq!(value["ws-opts"]["path"], "/websocket");
        assert_eq!(value["ws-opts"]["headers"]["Host"], "cdn.example.com");
        let value = body_json(&node(hy2));
        assert_eq!(value["password"], "pa:ss");
        assert_eq!(value["server"], "2001:db8::1");
        assert_eq!(value["obfs-password"], "mask");
        assert_eq!(value["skip-cert-verify"], true);
        assert_eq!(node_kind(&node(&hy2.replace("hy2://", "hysteria2://"))), "hysteria2");
    }

    #[test]
    fn shadowsocks_share_variants_and_plugins_preserve_credentials() {
        let auth = b64_encode("aes-256-gcm:密码:p%word@raw".as_bytes()).trim_end_matches('=').replace('+', "-").replace('/', "_");
        let sip002 = format!("SS://{auth}@[2001:db8::2]:8388/?plugin=obfs-local%3Bobfs%3Dhttp%3Bobfs-host%3Dcdn.example.com#%E4%B8%AD%E6%96%87");
        let n = node(&sip002);
        assert_eq!(n.name, "中文");
        let value = body_json(&n);
        assert_eq!(value["cipher"], "aes-256-gcm");
        assert_eq!(value["password"], "密码:p%word@raw");
        assert_eq!(value["plugin"], "obfs");
        assert_eq!(value["plugin-opts"]["mode"], "http");
        assert_eq!(value["plugin-opts"]["host"], "cdn.example.com");
        let legacy = format!("ss://{}#legacy", b64_encode(b"aes-128-gcm:pass:word@ss.example.com:8388"));
        assert_eq!(body_json(&node(&legacy))["password"], "pass:word");
        let plain = node("ss://aes-128-gcm:pass%40word@example.com:443#plain");
        assert_eq!(body_json(&plain)["password"], "pass@word");
        let plugin = body_json(&node("ss://aes-128-gcm:password@example.com:443?plugin=v2ray-plugin%3Bmode%3Dwebsocket%3Btls%3Bhost%3Dcdn.example.com"));
        assert_eq!(plugin["plugin-opts"]["tls"], true);
        assert_eq!(plugin["plugin-opts"]["mode"], "websocket");
    }

    #[test]
    fn vmess_transport_variants_and_pretty_json_are_validated() {
        for (network, key) in [("grpc", "grpc-opts"), ("h2", "h2-opts"), ("http", "h2-opts"), ("tcp", "")] {
            let json = serde_json::json!({"add":"2001:db8::3","port":443,"id":"uuid","aid":0,"net":network,"path":"service","host":"cdn.example.com"});
            let uri = format!("vmess://{}#custom", b64_encode(serde_json::to_string_pretty(&json).unwrap().as_bytes()));
            let n = node(&uri);
            let value = body_json(&n);
            assert_eq!(n.name, "custom");
            assert_eq!(value["server"], "2001:db8::3");
            if !key.is_empty() { assert!(value.get(key).is_some()); }
        }
        for json in [
            serde_json::json!({"add":"host","port":0,"id":"uuid"}),
            serde_json::json!({"add":"host","port":443,"id":"uuid","net":"kcp"}),
            serde_json::json!({"add":"host","port":443,"id":"uuid","type":"http"}),
            serde_json::json!({"add":"host","port":443,"id":"uuid","ps":"bad\nname"}),
            serde_json::json!({"add":"host?injected=1","port":443,"id":"uuid"}),
        ] {
            assert!(parse_uri(&format!("vmess://{}", b64_encode(json.to_string().as_bytes()))).is_err());
        }
        for uri in ["ss://abc@example.com:8388", "ss://aes-128-gcm:@host:443", "vmess://AAAA", "hy2://@host:443", "hy2://secret@host:443?obfs=salamander", "hy2://secret@host:443?obfs=unknown"] {
            let error = parse_uri(uri).unwrap_err();
            assert!(!error.contains("secret"));
        }
    }

    #[test]
    fn parse_vless_reality_ws() {
        let n = node(VLESS);
        assert_eq!(n.name, "VLESS-REALITY-WS");
        let v = body_json(&n);
        assert_eq!(v["type"], "vless");
        assert_eq!(v["server"], "vl.example.com");
        assert_eq!(v["port"], 443);
        assert_eq!(v["uuid"], "11111111-2222-3333-4444-555555555555");
        assert_eq!(v["tls"], true);
        assert_eq!(v["servername"], "www.microsoft.com");
        assert_eq!(v["flow"], "xtls-rprx-vision");
        assert_eq!(v["client-fingerprint"], "chrome");
        assert_eq!(v["reality-opts"]["public-key"], "PUBKEY123");
        assert_eq!(v["reality-opts"]["short-id"], "abcd");
        assert_eq!(v["network"], "ws");
        assert_eq!(v["ws-opts"]["path"], "/ws?ed=2048");
        assert_eq!(v["ws-opts"]["headers"]["Host"], "cdn.example.com");
    }

    #[test]
    fn parse_tuic() {
        let n = node(TUIC);
        let v = body_json(&n);
        assert_eq!(v["type"], "tuic");
        assert_eq!(v["server"], "tuic.example.com");
        assert_eq!(v["uuid"], "11111111-2222-3333-4444-555555555555");
        assert_eq!(v["password"], "pa@ss");
        assert_eq!(v["congestion-controller"], "bbr");
        assert_eq!(v["udp-relay-mode"], "native");
        assert_eq!(v["alpn"][0], "h3");
        assert_eq!(v["sni"], "tuic.example.com");
        assert_eq!(v["skip-cert-verify"], true);
    }

    #[test]
    fn parse_snell() {
        let n = node(SNELL);
        let v = body_json(&n);
        assert_eq!(v["type"], "snell");
        assert_eq!(v["server"], "snell.example.com");
        assert_eq!(v["port"], 8443);
        assert_eq!(v["psk"], "PSK123456789");
        assert_eq!(v["version"], 4);
        assert_eq!(v["obfs-opts"]["mode"], "http");
        assert_eq!(v["obfs-opts"]["host"], "bing.com");
    }

    const CLASH: &str = r#"
mixed-port: 7890
proxies:
  - name: "HK 01"
    type: vless
    server: hk.example.com
    port: 443
    uuid: 11111111-1111-1111-1111-111111111111
    tls: true
    network: ws
    ws-opts:
      path: /ws
  - name: "JP 02"
    type: hysteria2
    server: jp.example.com
    port: 8443
    password: pw
  - name: "HK 01"
    type: trojan
    server: us.example.com
    port: 443
    password: pw2
proxy-groups:
  - name: 自定义组
    type: select
    proxies: ["HK 01"]
rules:
  - MATCH,DIRECT
"#;

    #[test]
    fn clash_subscription_supported() {
        // Clash 格式订阅(?format=clash):proxies 原样并入,协议由内核解释
        let clash = clash_proxies(CLASH);
        assert_eq!(clash.len(), 3);
        let settings = Settings { ctl_secret: "testsecret".into(), ..Default::default() };
        let text = build_config_full(&settings, &[], &clash, &[("Otter".to_string(), 17800)], None);
        let val: serde_yaml::Value = serde_yaml::from_str(&text).expect("生成的 YAML 必须可解析");
        let proxies = val["proxies"].as_sequence().expect("proxies 应为数组");
        assert_eq!(proxies.len(), 4, "3 个 Clash 节点 + 1 个 otter 出站");
        let types: Vec<String> = proxies
            .iter()
            .map(|p| p["type"].as_str().unwrap_or("").to_string())
            .collect();
        assert_eq!(types, vec!["vless", "hysteria2", "trojan", "socks5"]);
        // 字段原样保留
        assert_eq!(proxies[0]["ws-opts"]["path"].as_str().unwrap(), "/ws");
        assert_eq!(proxies[1]["password"].as_str().unwrap(), "pw");
        // 重名节点自动加序号
        assert_eq!(proxies[2]["name"].as_str().unwrap(), "HK 01 2");
        let names: Vec<&str> = proxies.iter().map(|p| p["name"].as_str().unwrap()).collect();
        assert_eq!(names, vec!["HK 01", "JP 02", "HK 01 2", "Otter"]);
        // 全部进两个分组
        let groups = val["proxy-groups"].as_sequence().unwrap();
        for g in groups.iter().filter(|group| group["name"].as_str() != Some("GLOBAL")) {
            let list: Vec<&str> = g["proxies"].as_sequence().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
            assert!(list.contains(&"HK 01 2"));
            assert!(list.contains(&"Otter"));
        }
    }

    #[test]
    fn parse_anytls() {
        let n = node(ANYTLS);
        let v = body_json(&n);
        assert_eq!(v["type"], "anytls");
        assert_eq!(v["password"], "pw-anytls");
        assert_eq!(v["sni"], "any.example.com");
        assert_eq!(v["client-fingerprint"], "chrome");
        assert_eq!(v["skip-cert-verify"], true);
    }

    #[test]
    fn config_has_all_nodes_and_groups() {
        let mut nodes = vec![node(VLESS), node(TUIC), node(SNELL), node(ANYTLS)];
        dedupe(&mut nodes);
        let settings = Settings { ctl_secret: "testsecret".into(), ..Default::default() };
        let text = build_config(&settings, &nodes, &[("Otter".to_string(), 17800)]);

        let val: serde_yaml::Value = serde_yaml::from_str(&text).expect("生成的 YAML 必须可解析");
        let proxies = val["proxies"].as_sequence().expect("proxies 应为数组");
        assert_eq!(proxies.len(), 5, "4 个协议节点 + 1 个 otter socks5 出站");
        let types: Vec<String> = proxies
            .iter()
            .map(|p| p["type"].as_str().unwrap_or("").to_string())
            .collect();
        assert_eq!(types, vec!["vless", "tuic", "snell", "anytls", "socks5"]);
        // otter 出站指向本地二级内核端口
        assert_eq!(proxies[4]["name"].as_str().unwrap(), "Otter");
        assert_eq!(proxies[4]["server"].as_str().unwrap(), "127.0.0.1");
        assert_eq!(proxies[4]["port"].as_u64().unwrap(), 17800);
        let groups = val["proxy-groups"].as_sequence().unwrap();
        assert_eq!(groups.len(), 3);
        assert_eq!(groups[2]["name"].as_str(), Some("GLOBAL"));
        assert_eq!(groups[2]["proxies"], Value::Sequence(vec![s("节点选择")]));
        assert_eq!(groups[0]["name"].as_str().unwrap(), "自动选择");
        assert_eq!(groups[1]["name"].as_str().unwrap(), "节点选择");
        let sel: Vec<String> = groups[1]["proxies"]
            .as_sequence()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        assert!(sel.contains(&"Otter".to_string()), "Otter 应进「节点选择」组: {sel:?}");
        assert_eq!(val["external-controller"].as_str().unwrap(), "127.0.0.1:9090");
        assert_eq!(val["mixed-port"].as_u64().unwrap(), 7890);

    }


    #[test]
    fn malformed_percent_fields_return_errors() {
        for malformed in ["%", "%A", "%GG", "%中", "%😀", "%FF", "%C3%28", "%00", "%0A"] {
            for uri in [
                format!("vless://id@example.com:443#{malformed}"),
                format!("vless://id@example.com:443?path={malformed}"),
                format!("vless://id@example.com:443?{malformed}=value"),
                format!("vless://{malformed}@example.com:443"),
            ] {
                assert!(parse_uri(&uri).is_err(), "畸形编码必须返回错误: {uri}");
                assert!(supported_uris(&uri).is_empty());
            }
        }
        assert_eq!(parse_uri("unsupported://id@example.com:443#%中").unwrap_err(), "暂不支持的协议");
        assert!(parse_uri("missing-scheme").is_err());
    }

    #[test]
    fn strict_percent_bytes_and_unicode_never_panic() {
        // 穷举每个双字节百分号序列,直接核对严格 UTF-8 和控制字符策略。
        for first in 0..=u8::MAX {
            for second in 0..=u8::MAX {
                let encoded = format!("%{first:02X}%{second:02X}");
                let expected = String::from_utf8(vec![first, second]);
                match expected {
                    Ok(text) if !text.chars().any(char::is_control) => assert_eq!(pct(&encoded).unwrap(), text),
                    _ => assert!(pct(&encoded).is_err()),
                }
            }
        }
        // 固定种子生成 Unicode 字段,普通测试和 panic=abort 探针都可直接调用解析器。
        let mut seed = 0x19A2_B3C4_u32;
        for _ in 0..4096 {
            let mut field = String::from("%");
            for _ in 0..12 {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                field.push(char::from_u32(seed % 0x11_0000).unwrap_or('中'));
            }
            for prefix in ["vless://id@example.com:443#", "vless://id@example.com:443?path=", "unsupported://"] {
                let _ = parse_uri(&format!("{prefix}{field}"));
            }
        }
    }

    #[test]
    fn unicode_ipv6_and_encoded_delimiters_stay_compatible() {
        let n = node("VLESS://id@[2001:db8::1]:443/?TyPe=ws&PaTh=%2Fws%3Fed%3D2048+raw&HoSt=CDN.Example#%E4%B8%AD%E6%96%87😀");
        let value = body_json(&n);
        assert_eq!(n.name, "中文😀");
        assert_eq!(value["server"], "2001:db8::1");
        assert_eq!(value["ws-opts"]["path"], "/ws?ed=2048+raw");
        assert_eq!(value["ws-opts"]["headers"]["Host"], "CDN.Example");
        assert_eq!(body_json(&node("trojan://pa%40ss%3Aword@example.com:443#literal+plus"))["password"], "pa@ss:word");
        assert_eq!(pct("%252F").unwrap(), "%2F");
        for authority in ["[2001:db8::1]443", "[2001:db8::1]::443", "[invalid]:443", "2001:db8::1:443", "host:+443", "host:0", "host:65536", "host:443/path"] {
            assert!(parse_uri(&format!("vless://id@{authority}")).is_err(), "无效 authority: {authority}");
        }
    }

    #[test]
    fn query_key_case_and_insecure_aliases_are_preserved() {
        for key in ["serviceName", "servicename", "SERVICENAME", "ServiceName", "service%4Eame"] {
            let value = body_json(&node(&format!("vless://id@example.com:443?TYPE=grpc&{key}=Svc%2FName+中文")));
            assert_eq!(value["grpc-opts"]["grpc-service-name"], "Svc/Name+中文");
        }
        for scheme in ["tuic", "anytls", "vless", "trojan"] {
            for alias in ["allowInsecure", "ALLOWINSECURE", "allow_insecure", "insecure"] {
                let value = body_json(&node(&format!("{scheme}://id@example.com:443?{alias}=TrUe")));
                assert_eq!(value["skip-cert-verify"], true, "{scheme} / {alias}");
                let value = body_json(&node(&format!("{scheme}://id@example.com:443?{alias}=false")));
                assert!(value.get("skip-cert-verify").is_none());
            }
        }
    }

    #[test]
    fn subscription_base64_is_strict_and_roundtrips() {
        for len in 0..=256 {
            let bytes: Vec<u8> = (0..len).map(|i| i as u8).collect();
            let encoded = b64_encode(&bytes);
            assert_eq!(b64_decode(&encoded).unwrap(), bytes);
            let urlsafe = encoded.trim_end_matches('=').replace('+', "-").replace('/', "_");
            assert_eq!(b64_decode(&format!(" \n{urlsafe}\t\r")).unwrap(), bytes);
        }
        for invalid in ["A", "A=", "A===", "AA=", "AB==", "AA=A", "====", "AAA=extra", "AA$A", "中"] {
            assert!(b64_decode(invalid).is_none(), "无效 base64: {invalid}");
        }
        let bytes = b64_encode(&[0xff, 0xfe]);
        assert!(extract_uris(&bytes).is_empty());
        assert!(clash_proxies(&bytes).is_empty());
    }

    #[test]
    fn parser_budgets_reject_whole_oversized_inputs() {
        let prefix = "vless://id@example.com:443#";
        let at_limit = format!("{prefix}{}", "x".repeat(MAX_URI_BYTES - prefix.len()));
        assert!(parse_uri(&at_limit).is_ok());
        assert!(parse_uri(&format!("{at_limit}x")).is_err());
        assert!(extract_uris(&format!("{VLESS}\n{at_limit}x")).is_empty());
        let max_params = format!("vless://id@example.com:443?{}", vec!["key=value"; MAX_QUERY_PARAMS].join("&"));
        assert!(parse_uri(&max_params).is_ok());
        assert!(parse_uri(&format!("{max_params}&extra=value")).is_err());
        let oversized = "x".repeat(MAX_SUBSCRIPTION_BYTES + 1);
        assert!(extract_uris(&oversized).is_empty());
        assert!(clash_proxies(&oversized).is_empty());
        assert!(b64_decode(&oversized).is_none());
        let entries = vec!["vless://id@example.com:443"; MAX_SUBSCRIPTION_ENTRIES].join("\n");
        assert_eq!(extract_uris(&entries).len(), MAX_SUBSCRIPTION_ENTRIES);
        assert!(extract_uris(&format!("{entries}\nvless://id@example.com:443")).is_empty());
        let yaml = format!("proxies:\n{}", "- {type: direct}\n".repeat(MAX_SUBSCRIPTION_ENTRIES + 1));
        assert!(clash_proxies(&yaml).is_empty());
    }

    #[test]
    fn checked_config_requires_an_available_exit() {
        let settings = Settings::default();
        assert!(build_config_checked(&settings, &[], &[], &[], None).is_err());
        let mut active = settings.clone();
        active.active_profile = 42;
        assert!(build_config_checked(&active, &[], &[], &[], None).is_err());
        let text = build_config_full(&active, &[], &[], &[], None);
        let config: Value = serde_yaml::from_str(&text).unwrap();
        assert_eq!(config["proxy-groups"][0]["proxies"], Value::Sequence(vec![s("REJECT")]));
        assert_eq!(config["rules"].as_sequence().unwrap().last().and_then(Value::as_str), Some("MATCH,节点选择"));
        assert!(build_config_checked(&settings, &[], &[Value::Null], &[], None).is_err());
        assert!(build_config_checked(&settings, &[], &[Value::Mapping(Mapping::new())], &[], None).is_err());
        assert!(build_config_checked(&settings, &[], &[], &[("Otter".into(), 0)], None).is_err());
        assert!(build_config_checked(&settings, &[node(VLESS)], &[], &[], None).is_ok());
        assert!(build_config_checked(&settings, &[], &clash_proxies(CLASH), &[], None).is_ok());
        assert!(build_config_checked(&settings, &[], &[], &[("Otter".into(), 17800)], None).is_ok());
        assert!(build_config_checked(&settings, &vec![node(VLESS); MAX_SUBSCRIPTION_ENTRIES + 1], &[], &[], None).is_err());
    }

    #[test]
    fn checked_config_retains_clash_extensions_and_tun_descriptor() {
        let original = clash_proxies(CLASH);
        assert_eq!(clash_proxies(&b64_encode(CLASH.as_bytes())), original);
        let settings = Settings { tun: true, ..Settings::default() };
        let text = build_config_checked(&settings, &[], &original, &[], Some(57)).unwrap();
        let config: Value = serde_yaml::from_str(&text).unwrap();
        for (index, original) in original.iter().enumerate() {
            let mut expected = original.clone();
            expected.as_mapping_mut().unwrap().remove(&s("name"));
            let mut actual = config["proxies"][index].clone();
            actual.as_mapping_mut().unwrap().remove(&s("name"));
            assert_eq!(actual, expected, "Clash 字段必须完整保留");
        }
        assert_eq!(config["find-process-mode"].as_str(), Some("off"));
        assert_eq!(config["sniffer"]["enable"].as_bool(), Some(true));
        assert_eq!(config["sniffer"]["override-destination"].as_bool(), Some(true));
        assert_eq!(config["tun"]["stack"].as_str(), Some("gvisor"));
        assert_eq!(config["tun"]["file-descriptor"].as_i64(), Some(57));
        assert_eq!(config["tun"]["auto-route"].as_bool(), Some(false));
        assert_eq!(config["tun"]["auto-detect-interface"].as_bool(), Some(false));
        let android_hijack: Vec<&str> = config["tun"]["dns-hijack"]
            .as_sequence()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(android_hijack, vec!["any:53", "tcp://any:53"]);
    }

    #[test]
    fn duplicate_names_are_unique_across_all_exit_sources() {
        let mut nodes = vec![node(VLESS); MAX_SUBSCRIPTION_ENTRIES];
        dedupe(&mut nodes);
        assert_eq!(nodes.last().unwrap().name, format!("VLESS-REALITY-WS {}", MAX_SUBSCRIPTION_ENTRIES));
        let mut uri = node(VLESS);
        uri.name = "HK 01".into();
        let text = build_config_checked(&Settings::default(), &[uri], &clash_proxies(CLASH), &[("HK 01".into(), 17800)], None).unwrap();
        let config: Value = serde_yaml::from_str(&text).unwrap();
        let proxies = config["proxies"].as_sequence().unwrap();
        let names: HashSet<&str> = proxies.iter().map(|p| p["name"].as_str().unwrap()).collect();
        assert_eq!(names.len(), proxies.len());
        assert!(names.contains("HK 01 4"));
    }

    #[test]
    fn generated_names_avoid_reserved_proxies_and_groups() {
        let reserved = ["自动选择", "节点选择", "DIRECT", "REJECT", "GLOBAL"];
        let nodes: Vec<Node> = reserved.iter().flat_map(|name| [
            node(&format!("vless://id@example.com:443#{name}%202")),
            node(&format!("vless://id@example.com:443#{name}")),
        ]).collect();
        let body = format!("proxies:\n{}", reserved.iter().map(|name| {
            format!("  - {{name: '{name}', type: trojan, server: clash.example.com, port: 443, password: pw}}\n")
        }).collect::<String>());
        let clash = clash_proxies(&body);
        assert_eq!(clash.len(), reserved.len());
        let otter: Vec<(String, u16)> = reserved.iter().enumerate()
            .map(|(index, name)| (name.to_string(), 17800 + index as u16)).collect();
        let text = build_config_checked(&Settings::default(), &nodes, &clash, &otter, None).unwrap();
        let config: Value = serde_yaml::from_str(&text).unwrap();
        let proxies = config["proxies"].as_sequence().unwrap();
        let names: Vec<&str> = proxies.iter().map(|proxy| proxy["name"].as_str().unwrap()).collect();
        assert_eq!(names.len(), reserved.len() * 4);
        assert_eq!(names.iter().copied().collect::<HashSet<_>>().len(), names.len());
        assert!(names.iter().all(|name| !reserved.contains(name)));
        for (index, name) in reserved.iter().enumerate() {
            assert_eq!(names[index * 2], format!("{name} 2"));
            assert_eq!(names[index * 2 + 1], format!("{name} 3"));
            assert_eq!(names[nodes.len() + index], format!("{name} 4"));
            assert_eq!(names[nodes.len() + clash.len() + index], format!("{name} 5"));
        }
        let groups = config["proxy-groups"].as_sequence().unwrap();
        assert_eq!(groups.len(), 3);
        assert_eq!(groups[0]["name"].as_str(), Some("自动选择"));
        assert_eq!(groups[1]["name"].as_str(), Some("节点选择"));
        let auto: Vec<&str> = groups[0]["proxies"].as_sequence().unwrap().iter()
            .map(|member| member.as_str().unwrap()).collect();
        assert_eq!(auto, names);
        let selected: Vec<&str> = groups[1]["proxies"].as_sequence().unwrap().iter()
            .map(|member| member.as_str().unwrap()).collect();
        let mut expected = vec!["自动选择"];
        expected.extend(names);
        expected.push("DIRECT");
        assert_eq!(selected, expected);
    }

    #[test]
    fn subscription_text_and_base64() {
        // 明文多协议 + 一条认证格式无效的 ss 链接
        let body = format!("{VLESS}\n{TUIC}\n{SNELL}\n{ANYTLS}\nss://abc@x.com:8388#SS\n");
        let nodes = parse_text(&body);
        assert_eq!(nodes.len(), 4, "无效 ss 认证应被跳过");
        assert_eq!(supported_uris(&body).len(), 4, "ss 不应进入订阅节点");
        // base64 订阅("vless://123\" 的 base64)
        let raw = b64_decode("dmxlc3M6Ly8xMjM=").expect("base64 解码失败");
        assert_eq!(String::from_utf8(raw).unwrap(), "vless://123");
    }

    #[test]
    fn desktop_tun_config_emits_otter_bypass_and_excludes_loopback_or_fake_ip() {
        let bypass = OtterBypass::from_hosts_with_resolver(
            &[
                "203.0.113.10".into(),
                "127.0.0.1".into(),
                "0.0.0.0".into(),
                "198.18.0.5".into(),
                "2001:db8::10".into(),
                "::1".into(),
                "::".into(),
                "otter.example.com".into(),
                "otter.example.com".into(),
            ],
            vec!["otter-client.exe".into(), "custom-otter.exe".into()],
            |domain| {
                assert_eq!(domain, "otter.example.com");
                vec![
                    "198.51.100.20".parse().unwrap(),
                    "198.18.0.99".parse().unwrap(),
                    "127.0.0.1".parse().unwrap(),
                    "2001:db8::20".parse().unwrap(),
                ]
            },
        );
        let settings = Settings {
            tun: true,
            mode: "global".into(),
            ctl_secret: "0123456789abcdef".into(),
            ..Settings::default()
        };
        let text = build_config_checked_with_bypass(
            &settings,
            &[],
            &[],
            &[("KR-otter".into(), 17800)],
            None,
            &bypass,
        )
        .unwrap();
        let cfg: Value = serde_yaml::from_str(&text).unwrap();

        assert_eq!(cfg["find-process-mode"].as_str(), Some("strict"));
        assert_eq!(cfg["sniffer"]["enable"].as_bool(), Some(true));
        assert_eq!(cfg["sniffer"]["parse-pure-ip"].as_bool(), Some(true));
        assert_eq!(cfg["sniffer"]["override-destination"].as_bool(), Some(true));
        assert_eq!(cfg["tun"]["stack"].as_str(), Some("gvisor"));
        assert_eq!(cfg["tun"]["device"].as_str(), Some("OTTO"));
        assert_eq!(cfg["tun"]["endpoint-independent-nat"].as_bool(), Some(true));

        let hijack: Vec<&str> = cfg["tun"]["dns-hijack"]
            .as_sequence()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(hijack, vec!["any:53", "tcp://any:53"]);

        let exclude: Vec<&str> = cfg["tun"]["route-exclude-address"]
            .as_sequence()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        for expected in [
            "127.0.0.0/8",
            "10.0.0.0/8",
            "172.16.0.0/12",
            "192.168.0.0/16",
            "::1/128",
            "fc00::/7",
            "fe80::/10",
            "203.0.113.10/32",
            "198.51.100.20/32",
            "2001:db8::10/128",
            "2001:db8::20/128",
        ] {
            assert!(exclude.contains(&expected), "missing route-exclude-address {expected}");
        }
        assert!(!exclude.contains(&"198.18.0.5/32"));
        assert!(!exclude.contains(&"198.18.0.99/32"));
        assert!(!exclude.contains(&"127.0.0.1/32"));
        assert!(!exclude.contains(&"0.0.0.0/32"));

        let filter: Vec<&str> = cfg["dns"]["fake-ip-filter"]
            .as_sequence()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert!(filter.contains(&"*.lan"));
        assert!(filter.contains(&"*.local"));
        assert!(filter.contains(&"+.msftconnecttest.com"));
        assert!(filter.contains(&"otter.example.com"));

        let rules: Vec<&str> = cfg["rules"]
            .as_sequence()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert!(rules.contains(&"PROCESS-NAME,otter-client.exe,DIRECT"));
        assert!(rules.contains(&"PROCESS-NAME,custom-otter.exe,DIRECT"));
        assert!(rules.contains(&"DOMAIN,otter.example.com,DIRECT"));
        assert!(rules.contains(&"IP-CIDR,203.0.113.10/32,DIRECT,no-resolve"));
        assert!(rules.contains(&"IP-CIDR,198.51.100.20/32,DIRECT,no-resolve"));
        assert!(rules.contains(&"IP-CIDR6,2001:db8::10/128,DIRECT,no-resolve"));
        assert!(rules.contains(&"IP-CIDR6,2001:db8::20/128,DIRECT,no-resolve"));
        assert_eq!(rules.last().copied(), Some("MATCH,节点选择"));
        let match_pos = rules.iter().position(|r| *r == "MATCH,节点选择").unwrap();
        let proc_pos = rules.iter().position(|r| *r == "PROCESS-NAME,otter-client.exe,DIRECT").unwrap();
        assert!(proc_pos < match_pos);
    }

    #[test]
    fn resolved_otter_names_and_android_selection_match_post_dedupe_names() {
        let mut uri = node(VLESS);
        uri.name = "Otter".into();
        let links = vec![
            "otter://first".to_string(),
            "otter://second".to_string(),
            "otter://dup1#HK-node".to_string(),
            "otter://dup2#HK-node".to_string(),
        ];
        let names = resolved_otter_names(&[uri.clone()], &[], &links);
        assert_eq!(names, vec!["Otter 2", "Otter 2 2", "HK-node-otter", "HK-node-otter 2"]);
        assert_eq!(select_android_otter_index(&[uri.clone()], &[], &links, Some("Otter 2 2")), 1);
        assert_eq!(select_android_otter_index(&[uri.clone()], &[], &links, Some("HK-node-otter 2")), 3);
        assert_eq!(select_android_otter_index(&[uri.clone()], &[], &links, Some("自动选择")), 0);
        assert_eq!(
            otter_link_for_proxy_name(&[uri.clone()], &[], &links, "HK-node-otter 2").as_deref(),
            Some("otter://dup2#HK-node")
        );
        assert_eq!(otter_link_for_proxy_name(&[uri], &[], &links, "自动选择"), None);
    }

    #[test]
    fn vless_http_and_trojan_transport_fields_are_preserved() {
        let vless_h2 = body_json(&node(
            "vless://11111111-2222-3333-4444-555555555555@example.com:443?type=http&security=tls&host=cdn.example.com&path=%2Fh2#VHTTP"
        ));
        assert_eq!(vless_h2["network"], "h2");
        assert_eq!(vless_h2["h2-opts"]["path"], "/h2");
        assert_eq!(vless_h2["h2-opts"]["host"][0], "cdn.example.com");

        let trojan_ws = body_json(&node(
            "trojan://secret@example.com:443?type=ws&host=ws.example.com&path=%2Fws&alpn=h2,http/1.1&fp=chrome#TWS"
        ));
        assert_eq!(trojan_ws["network"], "ws");
        assert_eq!(trojan_ws["ws-opts"]["path"], "/ws");
        assert_eq!(trojan_ws["ws-opts"]["headers"]["Host"], "ws.example.com");
        assert_eq!(trojan_ws["alpn"][0], "h2");
        assert_eq!(trojan_ws["client-fingerprint"], "chrome");

        let trojan_grpc = body_json(&node(
            "trojan://secret@example.com:443?type=grpc&serviceName=my-svc#TGRPC"
        ));
        assert_eq!(trojan_grpc["network"], "grpc");
        assert_eq!(trojan_grpc["grpc-opts"]["grpc-service-name"], "my-svc");
    }
}

