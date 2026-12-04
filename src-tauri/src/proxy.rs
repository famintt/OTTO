//! 节点链接解析(tuic / snell / anytls / vless + 常见协议)与 mihomo 配置生成

use serde_yaml::{Mapping, Value};

use crate::model::Settings;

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

fn pct(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(b) = u8::from_str_radix(&input[i + 1..i + 3], 16) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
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
        Some((a, b)) => (a, pct(b)),
        None => (rest, String::new()),
    };
    let (main, query) = match before_frag.split_once('?') {
        Some((a, b)) => (a, b),
        None => (before_frag, ""),
    };
    let (userinfo, hostport) = match main.rsplit_once('@') {
        Some((a, b)) => (pct(a), b.to_string()),
        None => (String::new(), main.to_string()),
    };
    // host 可能是 [ipv6]:port
    let (host, port) = if let Some(inner) = hostport.strip_prefix('[') {
        let (h, p) = inner.split_once(']').ok_or("IPv6 地址缺少 ]")?;
        (h.to_string(), p.trim_start_matches(':').parse::<u16>().unwrap_or(0))
    } else {
        match hostport.rsplit_once(':') {
            Some((h, p)) => (h.to_string(), p.parse::<u16>().map_err(|_| "端口无效")?),
            None => (hostport.clone(), 0),
        }
    };
    if host.is_empty() || port == 0 {
        return Err("地址或端口无效".into());
    }
    let query = query
        .split('&')
        .filter(|kv| !kv.is_empty())
        .map(|kv| match kv.split_once('=') {
            Some((k, v)) => (k.to_ascii_lowercase(), pct(v)),
            None => (kv.to_ascii_lowercase(), String::new()),
        })
        .collect();
    Ok(Parts { userinfo, host, port, query, frag })
}

fn get<'a>(q: &'a [(String, String)], key: &str) -> Option<&'a str> {
    q.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str()).filter(|v| !v.is_empty())
}

fn truthy(q: &[(String, String)], key: &str) -> bool {
    matches!(get(q, key), Some(v) if v == "1" || v.eq_ignore_ascii_case("true"))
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
    if truthy(&p.query, "allow_insecure") || truthy(&p.query, "insecure") || truthy(&p.query, "allowInsecure") {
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
    if truthy(&p.query, "insecure") || truthy(&p.query, "allowInsecure") || truthy(&p.query, "allow_insecure") {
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
    if truthy(&p.query, "allowInsecure") || truthy(&p.query, "insecure") {
        m.insert(s("skip-cert-verify"), Value::Bool(true));
    }

    let net = get(&p.query, "type").unwrap_or("tcp");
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
        "h2" | "http" => {
            let mut o = Mapping::new();
            o.insert(s("path"), s(get(&p.query, "path").unwrap_or("/")));
            if let Some(h) = get(&p.query, "host") {
                let mut hd = Mapping::new();
                hd.insert(s("Host"), s(h));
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
    if truthy(&p.query, "allowInsecure") || truthy(&p.query, "insecure") {
        m.insert(s("skip-cert-verify"), Value::Bool(true));
    }
    let net = get(&p.query, "type").unwrap_or("tcp");
    if net == "ws" {
        m.insert(s("network"), s("ws"));
        let mut o = Mapping::new();
        o.insert(s("path"), s(get(&p.query, "path").unwrap_or("/")));
        m.insert(s("ws-opts"), Value::Mapping(o));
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
    const STD: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    const URL: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let table: &[u8] = if input.contains('-') || input.contains('_') { URL } else { STD };
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf: u32 = 0;
    let mut bits = 0;
    for c in input.bytes() {
        if c == b'=' || c == b'\n' || c == b'\r' || c == b' ' {
            continue;
        }
        let val = table.iter().position(|&x| x == c)? as u32;
        buf = (buf << 6) | val;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
        }
    }
    Some(out)
}

/// 单个链接 → 节点
pub fn parse_uri(uri: &str) -> Result<Node, String> {
    let uri = uri.trim();
    let scheme = uri.split("://").next().unwrap_or("").to_ascii_lowercase();
    let p = split_uri(uri)?;
    match scheme.as_str() {
        "tuic" => parse_tuic(&p),
        "snell" => parse_snell(&p),
        "anytls" => parse_anytls(&p),
        "vless" => parse_vless(&p),
        "trojan" => parse_trojan(&p),
        other => Err(format!("暂不支持的协议: {other}")),
    }
}

/// 订阅正文 → 原始链接列表(自动识别 base64)
pub fn extract_uris(body: &str) -> Vec<String> {
    let mut text = body.trim().to_string();
    if !text.contains("://") {
        if let Some(raw) = b64_decode(&text) {
            if let Ok(decoded) = String::from_utf8(raw) {
                text = decoded;
            }
        }
    }
    text.lines()
        .map(|l| l.trim().to_string())
        .filter(|l| {
            let l = l.to_ascii_lowercase();
            l.contains("://")
        })
        .collect()
}

/// 订阅正文 → 节点列表(支持 base64 编码与明文,按行)
pub fn parse_text(body: &str) -> Vec<Node> {
    let mut text = body.trim().to_string();
    if !text.contains("://") {
        if let Some(raw) = b64_decode(&text) {
            if let Ok(decoded) = String::from_utf8(raw) {
                text = decoded;
            }
        }
    }
    let mut out = Vec::new();
    for line in text.lines() {
        let l = line.trim();
        if !l.contains("://") {
            continue;
        }
        match parse_uri(l) {
            Ok(n) => out.push(n),
            Err(e) => eprintln!("跳过节点: {l:.40} -> {e}"),
        }
    }
    out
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
        Some(Value::Sequence(seq)) => seq.iter().filter(|v| v.is_mapping()).cloned().collect(),
        _ => Vec::new(),
    }
}

/// 同一订阅里重名节点加序号,避免 mihomo 报错
pub fn dedupe(nodes: &mut [Node]) {
    let mut seen: Vec<String> = Vec::new();
    for n in nodes.iter_mut() {
        let mut candidate = n.name.clone();
        let mut i = 2;
        while seen.contains(&candidate) {
            candidate = format!("{} {}", n.name, i);
            i += 1;
        }
        seen.push(candidate.clone());
        n.name = candidate;
    }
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
    put(&mut root, "find-process-mode", s("strict"));
    put(&mut root, "unified-delay", Value::Bool(true));
    put(&mut root, "tcp-concurrent", Value::Bool(true));

    let mut profile = Mapping::new();
    profile.insert(s("store-selected"), Value::Bool(true));
    profile.insert(s("store-fake-ip"), Value::Bool(true));
    put(&mut root, "profile", Value::Mapping(profile));

    let mut dns = Mapping::new();
    dns.insert(s("enable"), Value::Bool(true));
    dns.insert(s("ipv6"), Value::Bool(settings.ipv6));
    dns.insert(s("enhanced-mode"), s("fake-ip"));
    dns.insert(s("fake-ip-range"), s("198.18.0.1/16"));
    dns.insert(
        s("default-nameserver"),
        Value::Sequence(vec![s("223.5.5.5"), s("1.1.1.1")]),
    );
    dns.insert(
        s("nameserver"),
        Value::Sequence(vec![s("https://doh.pub/dns-query"), s("https://dns.alidns.com/dns-query")]),
    );
    dns.insert(
        s("fallback"),
        Value::Sequence(vec![s("https://1.1.1.1/dns-query"), s("https://dns.google/dns-query")]),
    );
    put(&mut root, "dns", Value::Mapping(dns));

    if settings.tun {
        let mut tun = Mapping::new();
        tun.insert(s("enable"), Value::Bool(true));
        tun.insert(s("stack"), s("mixed"));
        tun.insert(s("dns-hijack"), Value::Sequence(vec![s("any:53")]));
        match tun_fd {
            // 接口已由 VpnService 建好:地址/路由/MTU 都在系统侧,内核只接管 fd
            Some(fd) => {
                tun.insert(s("file-descriptor"), Value::from(fd as i64));
                tun.insert(s("auto-route"), Value::Bool(false));
                tun.insert(s("auto-detect-interface"), Value::Bool(false));
            }
            None => {
                tun.insert(s("auto-route"), Value::Bool(true));
                tun.insert(s("auto-detect-interface"), Value::Bool(true));
            }
        }
        put(&mut root, "tun", Value::Mapping(tun));
    }

    let mut proxies: Vec<Value> = Vec::new();
    let mut names: Vec<Value> = Vec::new();
    for n in nodes {
        let mut body = n.body.clone();
        body.insert(s("name"), s(&n.name));
        names.push(s(&n.name));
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
            let mut candidate = raw.clone();
            let mut i = 2;
            while names.iter().any(|v| v.as_str() == Some(candidate.as_str())) {
                candidate = format!("{} {}", raw, i);
                i += 1;
            }
            m.insert(s("name"), s(&candidate));
            names.push(s(&candidate));
        }
        proxies.push(item);
    }
    for (name, port) in otter {
        let mut ot = Mapping::new();
        ot.insert(s("name"), s(name));
        ot.insert(s("type"), s("socks5"));
        ot.insert(s("server"), s("127.0.0.1"));
        ot.insert(s("port"), Value::Number((*port).into()));
        ot.insert(s("udp"), Value::Bool(true));
        names.push(s(name));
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
        sel.insert(s("proxies"), Value::Sequence(members));
        groups.push(Value::Mapping(sel));
    } else {
        let mut sel = Mapping::new();
        sel.insert(s("name"), s("节点选择"));
        sel.insert(s("type"), s("select"));
        sel.insert(s("proxies"), Value::Sequence(vec![s("DIRECT")]));
        groups.push(Value::Mapping(sel));
    }
    put(&mut root, "proxy-groups", Value::Sequence(groups));

    let rules = vec![
        s("GEOIP,LAN,DIRECT,no-resolve"),
        s("GEOIP,PRIVATE,DIRECT,no-resolve"),
        s("MATCH,节点选择"),
    ];
    put(&mut root, "rules", Value::Sequence(rules));

    let mut head = String::from("# 由 OTTO 生成,请勿手工编辑\n");
    head.push_str(&serde_yaml::to_string(&root).unwrap_or_default());
    head
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Settings;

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
        for g in groups {
            let list: Vec<&str> = g["proxies"].as_sequence().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
            assert!(list.contains(&"HK 01 2"));
            assert!(list.contains(&"Otter"));
        }
        if let Some(dir) = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent() {
            let _ = std::fs::create_dir_all(dir.join(".logs"));
            let _ = std::fs::write(dir.join(".logs/test-clash.yaml"), &text);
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
        assert_eq!(groups.len(), 2);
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

        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.logs");
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join("test-config.yaml"), &text);
    }

    #[test]
    fn subscription_text_and_base64() {
        // 明文多协议 + 一条不支持的 ss 链接
        let body = format!("{VLESS}\n{TUIC}\n{SNELL}\n{ANYTLS}\nss://abc@x.com:8388#SS\n");
        let nodes = parse_text(&body);
        assert_eq!(nodes.len(), 4, "ss 应被跳过");
        assert_eq!(supported_uris(&body).len(), 4, "ss 不应进入订阅节点");
        // base64 订阅("vless://123\" 的 base64)
        let raw = b64_decode("dmxlc3M6Ly8xMjM=").expect("base64 解码失败");
        assert_eq!(String::from_utf8(raw).unwrap(), "vless://123");
    }
}

