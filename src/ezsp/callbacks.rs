use super::parse_ezsp_v8_frame;
use crate::devices::{self, DiscoveryTask, ZclPacketCtx};
use crate::log_ts;
use crate::utils::{format_eui64_hex, is_ash_debug, pulse_led};
use std::collections::HashMap;
use std::sync::mpsc::Sender;

pub fn handle_async_callback(
    payload: &[u8],
    pending_zdo: &mut Vec<DiscoveryTask>,
    nodes_by_eui: &mut HashMap<[u8; 8], u16>,
    eui_by_node: &mut HashMap<u16, [u8; 8]>,
    mqtt_tx: &Sender<(String, String)>,
) {
    let Some((frame_id, params)) = parse_ezsp_v8_frame(payload) else {
        return;
    };

    match frame_id {
        0x0019 => {
            let status = params.first().copied().unwrap_or(0);
            log_ts!(
                "[Событие сети] stackStatusHandler: 0x{:02X} (0x90 = NETWORK_UP)",
                status
            );
            if status == 0x90 {
                pulse_led("led0:green");
            }
        }
        0x0023 => {
            if params.len() >= 12 {
                let joining = params.get(1).copied().unwrap_or(0);
                let node_id = u16::from_le_bytes([
                    params.get(2).copied().unwrap_or(0),
                    params.get(3).copied().unwrap_or(0),
                ]);
                let eui = params.get(4..12).unwrap_or(&[]);
                log_ts!(
                    "[CHILD JOIN={}] NodeID=0x{:04X}, MAC={:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}",
                    joining, node_id,
                    eui.get(7).copied().unwrap_or(0), eui.get(6).copied().unwrap_or(0),
                    eui.get(5).copied().unwrap_or(0), eui.get(4).copied().unwrap_or(0),
                    eui.get(3).copied().unwrap_or(0), eui.get(2).copied().unwrap_or(0),
                    eui.get(1).copied().unwrap_or(0), eui.first().copied().unwrap_or(0)
                );
                pulse_led("led0:blue");
                if eui.len() == 8 {
                    let mut mac = [0u8; 8];
                    mac.copy_from_slice(eui);
                    if joining == 1 {
                        nodes_by_eui.insert(mac, node_id);
                        eui_by_node.insert(node_id, mac);
                    } else {
                        nodes_by_eui.remove(&mac);
                        eui_by_node.remove(&node_id);
                    }
                }
            }
        }
        0x0024 => {
            if params.len() >= 12 {
                let node_id = u16::from_le_bytes([
                    params.first().copied().unwrap_or(0),
                    params.get(1).copied().unwrap_or(0),
                ]);
                let eui = params.get(2..10).unwrap_or(&[]);
                let status = params.get(10).copied().unwrap_or(0);
                let decision = params.get(11).copied().unwrap_or(0);
                log_ts!(
                    "[TRUST CENTER] NodeID=0x{:04X}, MAC={:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}, status=0x{:02X}, decision=0x{:02X}",
                    node_id,
                    eui.get(7).copied().unwrap_or(0), eui.get(6).copied().unwrap_or(0),
                    eui.get(5).copied().unwrap_or(0), eui.get(4).copied().unwrap_or(0),
                    eui.get(3).copied().unwrap_or(0), eui.get(2).copied().unwrap_or(0),
                    eui.get(1).copied().unwrap_or(0), eui.first().copied().unwrap_or(0),
                    status, decision
                );
                pulse_led("led0:blue");

                // decision: 0x00 = EMBER_USE_PRECONFIGURED_KEY (новое устройство),
                //           0x03 = EMBER_NO_ACTION (переподключение знакомого устройства)
                // status:   0x00 = STANDARD_SECURITY_SECURED_REJOIN, 0x01 = UNSECURED_JOIN
                if (status == 0x00 || status == 0x01) && (decision == 0x00 || decision == 0x03) {
                    if eui.len() == 8 {
                        let mut mac = [0u8; 8];
                        mac.copy_from_slice(eui);
                        pending_zdo.push(DiscoveryTask::AddTransientKey(mac));
                    }
                    let _ = mqtt_tx.send((
                        "zigbee/bridge/event".to_string(),
                        r#"{"type":"device_joined"}"#.to_string(),
                    ));
                }
            }
        }

        0x0045 => {
            if params.len() >= 19 {
                let cluster_id = u16::from_le_bytes([
                    params.get(3).copied().unwrap_or(0),
                    params.get(4).copied().unwrap_or(0),
                ]);
                let src_ep = params.get(5).copied().unwrap_or(0);
                let lqi = params.get(12).copied().unwrap_or(0);
                let rssi = params.get(13).copied().unwrap_or(0) as i8;
                let sender = u16::from_le_bytes([
                    params.get(14).copied().unwrap_or(0),
                    params.get(15).copied().unwrap_or(0),
                ]);
                let msg_len = params.get(18).copied().unwrap_or(0) as usize;
                let zcl_data = params.get(19..19 + msg_len).unwrap_or(&[]);

                if src_ep == 0 {
                    devices::parse_zdo_and_discovery(
                        sender,
                        cluster_id,
                        zcl_data,
                        pending_zdo,
                        nodes_by_eui,
                        eui_by_node,
                        mqtt_tx,
                    );
                } else {
                    if is_ash_debug() {
                        log_ts!(
                            "[ZCL ПАКЕТ] От 0x{:04X} (EP={}, Cluster=0x{:04X}, LQI={}, RSSI={} dBm) -> {:02X?}",
                            sender, src_ep, cluster_id, lqi, rssi, zcl_data
                        );
                    }
                    pulse_led("led0:green");

                    let Some(mac_bytes) = eui_by_node.get(&sender) else {
                        if !pending_zdo
                            .iter()
                            .any(|t| matches!(t, DiscoveryTask::IeeeAddrReq(n) if *n == sender))
                        {
                            pending_zdo.push(DiscoveryTask::IeeeAddrReq(sender));
                        }
                        return;
                    };

                    let dev_topic_prefix = format_eui64_hex(mac_bytes);

                    let ctx = ZclPacketCtx {
                        sender,
                        src_ep,
                        cluster_id,
                        zcl_data,
                        dev_topic_prefix: &dev_topic_prefix,
                        pending_zdo,
                        mqtt_tx,
                    };
                    devices::dispatch_incoming_zcl(ctx);
                    if !pending_zdo
                        .iter()
                        .any(|t| matches!(t, DiscoveryTask::WakeupBind(n) if *n == sender))
                    {
                        pending_zdo.push(DiscoveryTask::WakeupBind(sender));
                    }
                }
            }
        }
        0x009B => {
            if params.len() >= 9 {
                let status = params.get(8).copied().unwrap_or(0);
                let eui = params.get(0..8).unwrap_or(&[]);
                log_ts!(
                    "[KEY 0x{:02X}] {:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}",
                    status,
                    eui.get(7).unwrap_or(&0),
                    eui.get(6).unwrap_or(&0),
                    eui.get(5).unwrap_or(&0),
                    eui.get(4).unwrap_or(&0),
                    eui.get(3).unwrap_or(&0),
                    eui.get(2).unwrap_or(&0),
                    eui.get(1).unwrap_or(&0),
                    eui.first().unwrap_or(&0)
                );
                if status == 0x34 {
                    let _ = std::process::Command::new("mosquitto_pub")
                        .args([
                            "-t",
                            "zigbee/bridge/event",
                            "-m",
                            r#"{"type":"device_joined"}"#,
                        ])
                        .spawn();
                }
            }
        }
        _ => {}
    }
}
