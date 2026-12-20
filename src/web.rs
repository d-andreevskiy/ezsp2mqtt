use rumqttc::{Client, Event, Incoming, MqttOptions, QoS};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::process::Command;
use std::sync::{Arc, RwLock};
use std::thread;
use std::time::Duration;
use tiny_http::{Header, Method, Response, Server};

/*const HTML_INDEX: &str = include_str!("../web/index.html");
const CSS_STYLE: &str = include_str!("../web/style.css");
const JS_APP: &str = include_str!("../web/app.js");*/

const HTML_INDEX: &str = include_str!("../web-svelte/dist/index.html");
const CSS_STYLE: &str = include_str!("../web-svelte/dist/style.css");
const JS_APP: &str = include_str!("../web-svelte/dist/app.js");

#[derive(Serialize, Deserialize, Clone, Default)]
struct ChannelState {
    #[serde(skip_serializing_if = "Option::is_none")]
    state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    brightness: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color_temp: Option<u16>,
}

#[derive(Serialize, Deserialize, Clone, Default)]
struct DeviceInfo {
    mac: String,
    nwk: String,
    vendor: String,
    model: String,
    #[serde(rename = "type")]
    dev_type: String,
    lqi: u8,
    #[serde(default)]
    ep: u8,
    #[serde(default)]
    endpoints: Vec<u8>,
    #[serde(default)]
    channels: HashMap<u8, ChannelState>,
    #[serde(skip_serializing_if = "Option::is_none")]
    occupancy: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    battery: Option<u8>,
    #[serde(default)]
    pub color_temp_eps: Vec<u8>,
    pub action: Option<String>,
}

#[derive(Serialize, Deserialize, Clone)]
struct MeshLinkInfo {
    from: String,
    to: String,
    mac: String,
    kind: String,
    lqi: u8,
}

#[derive(Serialize, Clone)]
struct EthStatus {
    link: String,
    ip: String,
    gw: String,
    mode: String,
}

#[derive(Serialize, Clone)]
struct LteStatus {
    model: String,
    tech: String,
    operator: String,
    signal: String,
    ip: String,
    apn: String,
}

#[derive(Serialize, Clone)]
struct NetworkStatus {
    eth: EthStatus,
    lte: LteStatus,
}

#[derive(Serialize, Clone)]
struct GatewayState {
    permit_join: u32,
    devices: Vec<DeviceInfo>,
    links: Vec<MeshLinkInfo>,
    network: NetworkStatus,
    bindings: Value,
}

struct SharedState {
    permit_join: u32,
    devices: HashMap<String, DeviceInfo>,
    links: Vec<MeshLinkInfo>,
    apn: String,
    bindings: Value,
}

#[derive(Deserialize)]
struct CmdReq {
    mac: String,
    payload: Value,
}

#[derive(Deserialize)]
struct JoinReq {
    seconds: u32,
}

#[derive(Deserialize)]
struct NetReq {
    #[serde(rename = "type")]
    net_type: String,
    mode: Option<String>,
    ip: Option<String>,
    gw: Option<String>,
    dns: Option<String>,
    apn: Option<String>,
}

#[derive(Deserialize)]
struct BindReq {
    from: String,
    from_ep: u8,
    to: String,
    to_ep: u8,
    cluster: u16,
    bind: bool,
}

#[derive(Deserialize)]
struct InterviewReq {
    nwk: String, // приходит в формате "0x56DB"
}

#[derive(serde::Deserialize)]
struct ReadBindingsReq {
    nwk: String, // укажите нужный тип: String, u16, u64 и т.д.
}

fn read_eth_status() -> EthStatus {
    let oper = fs::read_to_string("/sys/class/net/eth0/operstate")
        .unwrap_or_else(|_| "down".into())
        .trim()
        .to_uppercase();

    let ip = Command::new("ip")
        .args(["-4", "-o", "addr", "show", "eth0"])
        .output()
        .ok()
        .and_then(|o| {
            String::from_utf8_lossy(&o.stdout)
                .split_whitespace()
                .nth(3)
                .map(|s| s.to_string())
        })
        .unwrap_or_else(|| "Не назначен".into());

    let gw = Command::new("ip")
        .args(["route", "show", "default"])
        .output()
        .ok()
        .and_then(|o| {
            String::from_utf8_lossy(&o.stdout)
                .split_whitespace()
                .nth(2)
                .map(|s| s.to_string())
        })
        .unwrap_or_else(|| "—".into());

    let iface_cfg = fs::read_to_string("/etc/network/interfaces").unwrap_or_default();
    let mode = if iface_cfg.contains("iface eth0 inet static") {
        "static".into()
    } else {
        "dhcp".into()
    };

    EthStatus {
        link: oper,
        ip,
        gw,
        mode,
    }
}

fn read_lte_status(apn: &str) -> LteStatus {
    let has_usb_modem = Command::new("lsusb")
        .output()
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .to_lowercase()
                .contains("2c7c")
        })
        .unwrap_or(false);

    let wwan_ip = Command::new("ip")
        .args(["-4", "-o", "addr", "show", "wwan0"])
        .output()
        .ok()
        .and_then(|o| {
            String::from_utf8_lossy(&o.stdout)
                .split_whitespace()
                .nth(3)
                .map(|s| s.to_string())
        });

    if !has_usb_modem && wwan_ip.is_none() {
        return LteStatus {
            model: "Модем не обнаружен / нет SIM".into(),
            tech: "—".into(),
            operator: "Нет SIM-карты".into(),
            signal: "—".into(),
            ip: "DOWN".into(),
            apn: apn.into(),
        };
    }

    LteStatus {
        model: "Quectel LTE (DSGW-210)".into(),
        tech: if wwan_ip.is_some() {
            "LTE"
        } else {
            "Поиск сети / Нет SIM"
        }
        .into(),
        operator: if wwan_ip.is_some() {
            "Подключено"
        } else {
            "Нет SIM-карты"
        }
        .into(),
        signal: "Готов к работе".into(),
        ip: wwan_ip.unwrap_or_else(|| "Не назначен".into()),
        apn: apn.into(),
    }
}

fn make_resp(body: String, content_type: &str, code: u16) -> Response<std::io::Cursor<Vec<u8>>> {
    Response::from_string(body)
        .with_status_code(code)
        .with_header(Header::from_bytes("Content-Type", content_type).unwrap())
        .with_header(Header::from_bytes("Connection", "close").unwrap())
}

fn main() {
    let state = Arc::new(RwLock::new(SharedState {
        permit_join: 0,
        devices: HashMap::new(),
        links: Vec::new(),
        apn: "internet".into(),
        bindings: serde_json::json!({"nwk": "", "total": 0, "items": []}),
    }));

    let sse_clients: Arc<std::sync::Mutex<Vec<std::sync::mpsc::Sender<String>>>> =
        Arc::new(std::sync::Mutex::new(Vec::new()));

    let notify_ui = {
        let clients = Arc::clone(&sse_clients);
        move |event_name: &str| {
            if let Ok(mut list) = clients.lock() {
                list.retain(|tx| tx.send(event_name.to_string()).is_ok());
            }
        }
    };

    // Подписка на локальный брокер Mosquitto с авто-реконнектом
    let mqtt_holder: Arc<std::sync::Mutex<Option<Client>>> = Arc::new(std::sync::Mutex::new(None));
    let mqtt_holder_bg = Arc::clone(&mqtt_holder);

    let state_mqtt = Arc::clone(&state);
    let sse_clients_mqtt = Arc::clone(&sse_clients);

    thread::spawn(move || loop {
        let mut mqttoptions = MqttOptions::new("rk3328-web", "127.0.0.1", 1883);
        mqttoptions.set_keep_alive(Duration::from_secs(10));
        let (client, mut connection) = Client::new(mqttoptions, 256);

        if let Ok(mut guard) = mqtt_holder_bg.lock() {
            *guard = Some(client.clone());
        }

        'mqtt_loop: for notification in connection.iter() {
            match notification {
                Ok(Event::Incoming(Incoming::ConnAck(_))) => {
                    let _ = client.subscribe("zigbee/#", QoS::AtMostOnce);
                }
                Ok(Event::Incoming(Incoming::Publish(p))) => {
                    let Ok(payload) = String::from_utf8(p.payload.to_vec()) else {
                        continue;
                    };
                    let parts: Vec<&str> = p.topic.split('/').collect();

                    'msg: {
                        let Ok(mut st) = state_mqtt.write() else {
                            break 'msg;
                        };

                        // 1. Обновление реестра устройств (не затирая накопленные состояния каналов)
                        if p.topic == "zigbee/bridge/devices" {
                            if let Ok(list) = serde_json::from_str::<Vec<DeviceInfo>>(&payload) {
                                for mut dev in list {
                                    if dev.endpoints.is_empty() {
                                        dev.endpoints = vec![if dev.ep > 0 { dev.ep } else { 1 }];
                                    }
                                    let key = dev.mac.to_lowercase();
                                    if key.len() < 16 {
                                        continue 'mqtt_loop;
                                    }
                                    st.devices
                                        .entry(key)
                                        .and_modify(|existing| {
                                            existing.vendor = dev.vendor.clone();
                                            existing.model = dev.model.clone();
                                            if existing.dev_type != "sensor"
                                                || dev.dev_type == "sensor"
                                            {
                                                existing.dev_type = dev.dev_type.clone();
                                            }
                                            existing.nwk = dev.nwk.clone();
                                            existing.lqi = dev.lqi;
                                            existing.ep = dev.ep;
                                            if !dev.endpoints.is_empty() {
                                                for ep in &dev.endpoints {
                                                    if !existing.endpoints.contains(ep) {
                                                        existing.endpoints.push(*ep);
                                                    }
                                                }
                                                existing.endpoints.sort_unstable();
                                            }
                                            if !dev.color_temp_eps.is_empty() {
                                                existing.color_temp_eps =
                                                    dev.color_temp_eps.clone();
                                            }
                                        })
                                        .or_insert(dev);
                                }
                            }
                            break 'msg;
                        }

                        if p.topic == "zigbee/bridge/map" {
                            if let Ok(links) = serde_json::from_str::<Vec<MeshLinkInfo>>(&payload) {
                                st.links = links;
                            }
                            break 'msg;
                        }

                        if p.topic == "zigbee/bridge/bindings" {
                            if let Ok(v) = serde_json::from_str::<Value>(&payload) {
                                let start = v["start"].as_u64().unwrap_or(0);
                                if start > 0 && st.bindings["nwk"] == v["nwk"] {
                                    if let (Some(old_items), Some(new_items)) =
                                        (st.bindings["items"].as_array_mut(), v["items"].as_array())
                                    {
                                        for item in new_items {
                                            if !old_items.contains(item) {
                                                old_items.push(item.clone());
                                            }
                                        }
                                        break 'msg;
                                    }
                                }
                                st.bindings = v;
                            }
                            break 'msg;
                        }
                        if p.topic == "zigbee/bridge/event" && payload.contains("device_joined") {
                            st.permit_join = 0;
                            break 'msg;
                        }

                        // 2. Обновления состояний устройств: zigbee/<mac> или zigbee/<mac>/<metric>
                        if (parts.len() == 2 || parts.len() == 3)
                            && parts[0] == "zigbee"
                            && parts[1] != "bridge"
                        {
                            let mac = parts[1].to_lowercase();
                            let metric = parts.get(2).copied().unwrap_or("state");
                            if metric == "set" {
                                continue 'mqtt_loop;
                            }

                            let dev = st.devices.entry(mac.clone()).or_insert_with(|| DeviceInfo {
                                mac: mac.clone(),
                                nwk: "—".into(),
                                vendor: "Zigbee".into(),
                                model: "Устройство".into(),
                                dev_type: if metric == "occupancy" {
                                    "sensor".into()
                                } else {
                                    "dimmer".into()
                                },
                                lqi: 255,
                                ep: 1,
                                endpoints: vec![1],
                                ..Default::default()
                            });

                            match metric {
                                "occupancy" => {
                                    dev.dev_type = "sensor".into();
                                    dev.occupancy = Some(payload.trim() == "true");
                                }
                                "battery" => {
                                    if let Ok(b) = payload.trim().parse::<u8>() {
                                        dev.battery = Some(b);
                                    }
                                }
                                "action" => {
                                    dev.dev_type = "button".into();
                                    dev.action = Some(payload.trim().to_string());
                                }
                                "state" => {
                                    if let Ok(v) = serde_json::from_str::<Value>(&payload) {
                                        let ep =
                                            v["endpoint"].as_u64().map(|e| e as u8).unwrap_or(1);
                                        if !dev.endpoints.contains(&ep) {
                                            dev.endpoints.push(ep);
                                            dev.endpoints.sort_unstable();
                                        }
                                        let ch = dev.channels.entry(ep).or_default();
                                        if let Some(s) = v["state"].as_str() {
                                            ch.state = Some(s.to_uppercase());
                                        }
                                        if let Some(b) = v["brightness"].as_u64() {
                                            ch.brightness = Some(b as u8);
                                        }
                                        if let Some(ct) = v["color_temp"].as_u64() {
                                            ch.color_temp = Some(ct as u16);
                                        }
                                    } else {
                                        let ch = dev.channels.entry(1).or_default();
                                        ch.state = Some(payload.trim().to_uppercase());
                                    }
                                }
                                _ => {}
                            }
                        }
                    } // <-- Здесь RwLock гарантированно отпущен

                    if let Ok(mut list) = sse_clients_mqtt.lock() {
                        list.retain(|tx| tx.send("update".to_string()).is_ok());
                    }
                }
                Err(_) => {
                    thread::sleep(Duration::from_secs(2));
                    break;
                }
                _ => {}
            }
        }
    });

    let server = Server::http("0.0.0.0:8080").expect("Не удалось открыть порт 8080");
    println!("[WEB] Интерфейс RK3328 запущен на 0.0.0.0:8080");

    let pub_mqtt = |topic: &str, payload: String| {
        if let Some(c) = mqtt_holder.lock().ok().and_then(|g| g.clone()) {
            let _ = c.publish(topic, QoS::AtMostOnce, false, payload);
        }
    };

    for mut req in server.incoming_requests() {
        let method = req.method().clone();
        let url = req.url().to_string();
        let resp = match (method, url.as_str()) {
            (Method::Get, "/") | (Method::Get, "/index.html") => {
                make_resp(HTML_INDEX.into(), "text/html; charset=utf-8", 200)
            }
            (Method::Get, "/style.css") => {
                make_resp(CSS_STYLE.into(), "text/css; charset=utf-8", 200)
            }
            (Method::Get, "/app.js") => {
                make_resp(JS_APP.into(), "application/javascript; charset=utf-8", 200)
            }
            (Method::Get, "/api/state") => {
                let (permit_join, mut devs, links, apn, bindings) = {
                    let st = state.read().unwrap();
                    let devs: Vec<DeviceInfo> = st.devices.values().cloned().collect();
                    (
                        st.permit_join,
                        devs,
                        st.links.clone(),
                        st.apn.clone(),
                        st.bindings.clone(),
                    )
                };

                devs.sort_by(|a, b| a.mac.cmp(&b.mac));
                let full = GatewayState {
                    permit_join,
                    devices: devs,
                    links,
                    network: NetworkStatus {
                        eth: read_eth_status(),
                        lte: read_lte_status(&apn),
                    },
                    bindings,
                };
                make_resp(
                    serde_json::to_string(&full).unwrap_or_default(),
                    "application/json",
                    200,
                )
            }
            (Method::Get, "/api/events") => {
                let (tx, rx) = std::sync::mpsc::channel::<String>();
                if let Ok(mut list) = sse_clients.lock() {
                    list.push(tx);
                }
                thread::spawn(move || {
                    use std::io::Write;
                    let mut w = req.into_writer();
                    let headers = concat!(
                        "HTTP/1.1 200 OK\r\n",
                        "Content-Type: text/event-stream\r\n",
                        "Cache-Control: no-cache\r\n",
                        "Connection: keep-alive\r\n\r\n",
                        ": connected\n\n"
                    );
                    if w.write_all(headers.as_bytes()).is_err() || w.flush().is_err() {
                        return;
                    }
                    loop {
                        let msg = match rx.recv_timeout(Duration::from_secs(15)) {
                            Ok(ev) => format!("data: {}\n\n", ev),
                            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                                ": ping\n\n".to_string()
                            }
                            Err(_) => break,
                        };
                        if w.write_all(msg.as_bytes()).is_err() || w.flush().is_err() {
                            break;
                        }
                    }
                });
                continue;
            }

            (Method::Post, "/api/zigbee/cmd") => {
                let mut body = String::new();
                let _ = req.as_reader().read_to_string(&mut body);
                if let Ok(cmd) = serde_json::from_str::<CmdReq>(&body) {
                    let mac_key = cmd.mac.to_lowercase();
                    let ep = cmd.payload["endpoint"]
                        .as_u64()
                        .map(|e| e as u8)
                        .unwrap_or(1);
                    if let Ok(mut st) = state.write() {
                        if let Some(dev) = st.devices.get_mut(&mac_key) {
                            let ch = dev.channels.entry(ep).or_default();
                            if let Some(s) = cmd.payload["state"].as_str() {
                                ch.state = Some(s.to_uppercase());
                            }
                            if let Some(b) = cmd.payload["brightness"].as_u64() {
                                ch.brightness = Some(b as u8);
                                ch.state = Some(if b > 0 { "ON".into() } else { "OFF".into() });
                            }
                            if let Some(ct) = cmd.payload["color_temp"].as_u64() {
                                ch.color_temp = Some(ct as u16);
                            }
                        }
                    }
                    let topic = format!("zigbee/{}/set", mac_key);
                    pub_mqtt(&topic, cmd.payload.to_string());
                    notify_ui("update");
                    make_resp(r#"{"status":"ok"}"#.into(), "application/json", 200)
                } else {
                    make_resp(r#"{"error":"bad json"}"#.into(), "application/json", 400)
                }
            }
            (Method::Post, "/api/zigbee/permit_join") => {
                let mut body = String::new();
                let _ = req.as_reader().read_to_string(&mut body);
                if let Ok(j) = serde_json::from_str::<JoinReq>(&body) {
                    state.write().unwrap().permit_join = j.seconds;
                    pub_mqtt("zigbee/bridge/permit_join", j.seconds.to_string());
                    make_resp(r#"{"status":"ok"}"#.into(), "application/json", 200)
                } else {
                    make_resp(r#"{"error":"bad json"}"#.into(), "application/json", 400)
                }
            }
            (Method::Post, "/api/network") => {
                let mut body = String::new();
                let _ = req.as_reader().read_to_string(&mut body);
                if let Ok(net) = serde_json::from_str::<NetReq>(&body) {
                    if net.net_type == "lte" {
                        if let Some(apn) = net.apn {
                            state.write().unwrap().apn = apn;
                        }
                    } else if net.net_type == "eth" {
                        let mode = net.mode.unwrap_or_else(|| "dhcp".into());
                        let cfg = if mode == "static" {
                            format!(
                            "auto lo\niface lo inet loopback\n\nauto eth0\niface eth0 inet static\n    address {}\n    gateway {}\n",
                            net.ip.unwrap_or_else(|| "10.0.0.1/24".into()),
                            net.gw.unwrap_or_else(|| "10.0.0.254".into())
                            )
                        } else {
                            "auto lo\niface lo inet loopback\n\nauto eth0\niface eth0 inet dhcp\n"
                                .into()
                        };
                        let _ = fs::write("/etc/network/interfaces", cfg);
                        if let Some(dns) = net.dns {
                            let _ = fs::write("/etc/resolv.conf", format!("nameserver {}\n", dns));
                        }
                        thread::spawn(|| {
                            let _ = Command::new("sh")
                                .args(["-c", "ifdown eth0; ifup eth0"])
                                .status();
                        });
                    }
                    make_resp(r#"{"status":"applied"}"#.into(), "application/json", 200)
                } else {
                    make_resp(r#"{"error":"bad json"}"#.into(), "application/json", 400)
                }
            }
            (Method::Post, "/api/zigbee/bind") => {
                let mut body = String::new();
                let _ = req.as_reader().read_to_string(&mut body);
                if let Ok(b) = serde_json::from_str::<BindReq>(&body) {
                    let topic = if b.bind {
                        "zigbee/bridge/bind"
                    } else {
                        "zigbee/bridge/unbind"
                    };
                    let msg = format!(
                        r#"{{"from":"{}","from_ep":{},"to":"{}","to_ep":{},"cluster":{}}}"#,
                        b.from, b.from_ep, b.to, b.to_ep, b.cluster
                    );
                    pub_mqtt(topic, msg);
                    make_resp(r#"{"status":"queued"}"#.into(), "application/json", 200)
                } else {
                    make_resp(r#"{"error":"bad json"}"#.into(), "application/json", 400)
                }
            }
            (Method::Post, "/api/zigbee/interview") => {
                let mut body = String::new();
                let _ = req.as_reader().read_to_string(&mut body);
                if let Ok(req_data) = serde_json::from_str::<InterviewReq>(&body) {
                    pub_mqtt("zigbee/bridge/interview", req_data.nwk);
                    make_resp(r#"{"status":"ok"}"#.into(), "application/json", 200)
                } else {
                    make_resp(r#"{"error":"bad json"}"#.into(), "application/json", 400)
                }
            }
            (Method::Post, "/api/zigbee/remove") => {
                let mut body = String::new();
                let _ = req.as_reader().read_to_string(&mut body);
                if let Ok(v) = serde_json::from_str::<Value>(&body) {
                    let mac = v["mac"].as_str().unwrap_or("").to_lowercase();
                    let nwk = v["nwk"].as_str().unwrap_or("").to_string();

                    if let Ok(mut st) = state.write() {
                        st.devices.remove(&mac);
                        st.links
                            .retain(|l| l.to.to_lowercase() != nwk.to_lowercase());
                    }

                    let msg = format!(r#"{{"mac":"{}","nwk":"{}"}}"#, mac, nwk);
                    pub_mqtt("zigbee/bridge/remove", msg);
                    notify_ui("update");
                    make_resp(r#"{"status":"removed"}"#.into(), "application/json", 200)
                } else {
                    make_resp(r#"{"error":"bad json"}"#.into(), "application/json", 400)
                }
            }

            (Method::Post, "/api/zigbee/read_bindings") => {
                let mut body = String::new();
                let _ = req.as_reader().read_to_string(&mut body);
                if let Ok(req_data) = serde_json::from_str::<ReadBindingsReq>(&body) {
                    pub_mqtt("zigbee/bridge/read_bindings", req_data.nwk);
                    make_resp(r#"{"status":"ok"}"#.into(), "application/json", 200)
                } else {
                    make_resp(r#"{"error":"bad json"}"#.into(), "application/json", 400)
                }
            }
            (Method::Post, "/api/zigbee/reset") => {
                pub_mqtt("zigbee/bridge/reset", "1".to_string());
                if let Ok(mut st) = state.write() {
                    st.devices.clear();
                    st.links.clear();
                    st.bindings = serde_json::json!({"nwk": "", "total": 0, "items": []});
                }
                notify_ui("update");
                Response::from_string(r#"{"ok":true}"#).with_header(
                    tiny_http::Header::from_bytes(&b"Content-Type"[..], &b"application/json"[..])
                        .unwrap(),
                )
            }

            _ => make_resp("Not Found".into(), "text/plain", 404),
        };
        let _ = req.respond(resp);
    }
}
