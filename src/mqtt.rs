use crate::ezsp::PendingBind;
use crate::log_ts;
use rumqttc::{Client, Event, Incoming, MqttOptions, QoS};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

const MQTT_HOST: &str = "127.0.0.1";
const MQTT_PORT: u16 = 1883;

pub enum MqttCommand {
    DeviceSet { target: String, payload: String },
    PermitJoin(u8),
    Bind(PendingBind),
    Interview(u16),
    ReadBindings(u16),
    SyncDevices(Vec<([u8; 8], u16)>),
    RemoveDevice { mac: String, nwk: String },
    FactoryReset {},
}

pub fn start_mqtt_worker() -> (Sender<(String, String)>, Receiver<MqttCommand>) {
    let (pub_tx, pub_rx) = mpsc::channel::<(String, String)>();
    let (cmd_tx, cmd_rx) = mpsc::channel::<MqttCommand>();

    thread::spawn(move || loop {
        let mut mqttoptions = MqttOptions::new("rk3328-zigbee-gw", MQTT_HOST, MQTT_PORT);
        mqttoptions.set_keep_alive(Duration::from_secs(10));

        let (client, mut connection) = Client::new(mqttoptions, 256);

        for notification in connection.iter() {
            while let Ok((topic, payload)) = pub_rx.try_recv() {
                let retain = topic == "zigbee/bridge/devices" || topic == "zigbee/bridge/map";
                let _ = client.publish(topic, QoS::AtMostOnce, retain, payload);
            }

            match notification {
                Ok(Event::Incoming(Incoming::ConnAck(_))) => {
                    let _ = client.subscribe("zigbee/bridge/#", QoS::AtMostOnce);
                    let _ = client.subscribe("zigbee/+/set", QoS::AtMostOnce);
                    let _ = client.publish("zigbee/bridge/state", QoS::AtLeastOnce, true, "online");
                }
                Ok(Event::Incoming(Incoming::Publish(p))) => {
                    let text = String::from_utf8_lossy(&p.payload).to_string();

                    if p.topic == "zigbee/bridge/devices" {
                        if let Ok(arr) = serde_json::from_str::<Vec<serde_json::Value>>(&text) {
                            let mut list = Vec::new();
                            for item in arr {
                                if let (Some(mac_s), Some(nwk_s)) =
                                    (item["mac"].as_str(), item["nwk"].as_str())
                                {
                                    let m_clean = mac_s
                                        .trim()
                                        .trim_start_matches("0x")
                                        .trim_start_matches("0X");
                                    let n_clean = nwk_s
                                        .trim()
                                        .trim_start_matches("0x")
                                        .trim_start_matches("0X");
                                    if let (Ok(m_val), Ok(nwk)) = (
                                        u64::from_str_radix(m_clean, 16),
                                        u16::from_str_radix(n_clean, 16),
                                    ) {
                                        if nwk != 0 && nwk != 0xFFFF {
                                            let mut le = m_val.to_be_bytes();
                                            le.reverse();
                                            list.push((le, nwk));
                                        }
                                    }
                                }
                            }
                            if !list.is_empty() {
                                let _ = cmd_tx.send(MqttCommand::SyncDevices(list));
                            }
                        }
                        continue;
                    }

                    if p.topic == "zigbee/bridge/permit_join" {
                        let secs = serde_json::from_str::<serde_json::Value>(&text)
                            .ok()
                            .and_then(|v| v["seconds"].as_u64())
                            .map(|n| n as u8)
                            .unwrap_or_else(|| text.trim().parse::<u8>().unwrap_or(180));
                        let _ = cmd_tx.send(MqttCommand::PermitJoin(secs));
                        continue;
                    }

                    if p.topic == "zigbee/bridge/bind" || p.topic == "zigbee/bridge/unbind" {
                        let bind = p.topic == "zigbee/bridge/bind";
                        if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&p.payload) {
                            let from_str = v["from"].as_str().unwrap_or("");
                            let to_str = v["to"].as_str().unwrap_or("");
                            let from_ep = v["from_ep"].as_u64().unwrap_or(1) as u8;
                            let to_ep = v["to_ep"].as_u64().unwrap_or(1) as u8;
                            let cluster_id = v["cluster"].as_u64().unwrap_or(0x0006) as u16;

                            if let (Some(src_mac), Some(dst_mac)) = (
                                crate::utils::parse_eui64_hex(from_str),
                                crate::utils::parse_eui64_hex(to_str),
                            ) {
                                let _ = cmd_tx.send(MqttCommand::Bind(crate::ezsp::PendingBind {
                                    src_mac,
                                    src_ep: from_ep,
                                    cluster_id,
                                    dst_mac,
                                    dst_ep: to_ep,
                                    bind,
                                    last_sent: None,
                                }));
                            } else {
                                log_ts!(
                                    "[BIND] Неверный формат MAC-адресов: {}",
                                    String::from_utf8_lossy(&p.payload).to_string()
                                );
                            }
                        }
                        continue;
                    } else if let Some(rest) = p.topic.strip_prefix("zigbee/") {
                        if let Some(target) = rest.strip_suffix("/set") {
                            let _ = cmd_tx.send(MqttCommand::DeviceSet {
                                target: target.to_string(),
                                payload: text,
                            });
                            continue;
                        }
                    }

                    if p.topic == "zigbee/bridge/interview" {
                        let clean = text
                            .trim()
                            .trim_start_matches("0x")
                            .trim_start_matches("0X");
                        if let Ok(nwk) = u16::from_str_radix(clean, 16) {
                            let _ = cmd_tx.send(MqttCommand::Interview(nwk));
                        }
                        continue;
                    }

                    if p.topic == "zigbee/bridge/read_bindings" {
                        let clean = text
                            .trim()
                            .trim_start_matches("0x")
                            .trim_start_matches("0X");
                        if let Ok(nwk) = u16::from_str_radix(clean, 16) {
                            let _ = cmd_tx.send(MqttCommand::ReadBindings(nwk));
                        }
                        continue;
                    }

                    if p.topic == "zigbee/bridge/remove" {
                        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
                            let mac = v["mac"].as_str().unwrap_or("").to_string();
                            let nwk = v["nwk"].as_str().unwrap_or("").to_string();
                            let _ = cmd_tx.send(MqttCommand::RemoveDevice { mac, nwk });
                        }
                        continue;
                    }

                    if p.topic == "zigbee/bridge/reset" {
                        let _ = cmd_tx.send (MqttCommand::FactoryReset {} );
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

    (pub_tx, cmd_rx)
}
