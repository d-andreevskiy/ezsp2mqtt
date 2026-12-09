use rumqttc::{Client, Event, Incoming, MqttOptions, QoS};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

const MQTT_HOST: &str = "127.0.0.1";
const MQTT_PORT: u16 = 1883;

pub enum MqttCommand {
    DeviceSet { target: String, payload: String },
    PermitJoin(u8),
}

pub fn start_mqtt_worker() -> (Sender<(String, String)>, Receiver<MqttCommand>) {
    let (pub_tx, pub_rx) = mpsc::channel::<(String, String)>();
    let (cmd_tx, cmd_rx) = mpsc::channel::<MqttCommand>();

    thread::spawn(move || loop {
        let mut mqttoptions = MqttOptions::new("rk3328-zigbee-gw", MQTT_HOST, MQTT_PORT);
        mqttoptions.set_keep_alive(Duration::from_secs(10));

        let (client, mut connection) = Client::new(mqttoptions, 32);
        let _ = client.subscribe("zigbee/+/set", QoS::AtMostOnce);
        let _ = client.subscribe("zigbee/bridge/permit_join", QoS::AtMostOnce);
        let _ = client.publish("zigbee/bridge/state", QoS::AtLeastOnce, true, "online");

        for notification in connection.iter() {
            while let Ok((topic, payload)) = pub_rx.try_recv() {
                let retain = topic == "zigbee/bridge/devices" || topic == "zigbee/bridge/map";
                let _ = client.publish(topic, QoS::AtMostOnce, retain, payload);
            }

            match notification {
                Ok(Event::Incoming(Incoming::Publish(p))) => {
                    let text = String::from_utf8_lossy(&p.payload).to_string();
                    if p.topic == "zigbee/bridge/permit_join" {
                        let secs = text.trim().parse::<u8>().unwrap_or(180);
                        let _ = cmd_tx.send(MqttCommand::PermitJoin(secs));
                    } else if let Some(rest) = p.topic.strip_prefix("zigbee/") {
                        if let Some(target) = rest.strip_suffix("/set") {
                            let _ = cmd_tx.send(MqttCommand::DeviceSet {
                                target: target.to_string(),
                                payload: text,
                            });
                        }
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
