pub mod common;
pub mod lamp;
pub mod motion_sensor;
pub mod smart_plug;
pub mod tuya_smoke;

use crate::ezsp::EzspHost;
use crate::log_ts;
use crate::utils::is_ash_debug;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::Sender;
use std::thread;
use std::time::Duration;

static ZCL_CMD_SEQ: AtomicU8 = AtomicU8::new(1);

pub fn next_zcl_seq() -> u8 {
    let s = ZCL_CMD_SEQ.fetch_add(1, Ordering::Relaxed);
    if s == 0 { 1 } else { s }
}

#[derive(Clone, Copy)]
pub enum DiscoveryTask {
    ActiveEp(u16),
    SimpleDesc(u16, u8),
    EnrollDevice {
        node_id: u16,
        ep: u8,
        has_basic: bool,
        has_battery: bool,
        has_ias: bool,
    },
    ZoneEnrollReply(u16, u8, u8),
    TimeReply(u16, u8, u8),
    ZclDefaultResp(u16, u8, u16, u8, u8),
    MatchDescReply(u16, u8),
}

pub struct ZclPacketCtx<'a> {
    pub sender: u16,
    pub src_ep: u8,
    pub cluster_id: u16,
    pub zcl_data: &'a [u8],
    pub dev_topic_prefix: &'a str,
    pub pending_zdo: &'a mut Vec<DiscoveryTask>,
    pub mqtt_tx: &'a Sender<(String, String)>,
}

/// Диспетчер исходящих MQTT-команд -> базовые и профильные модули
pub fn dispatch_mqtt_command(host: &mut EzspHost, node_id: u16, payload: &str) {
    let seq = next_zcl_seq();
    let upper = payload.to_uppercase();

    // 1. Базовые команды (ON / OFF / TOGGLE для любых ламп, розеток и реле)
    common::handle_mqtt_on_off(host, node_id, seq, &upper);

    // 2. Команды ламп (яркость и цветовая температура)
    lamp::handle_mqtt_command(host, node_id, payload);

    // 3. Команды умной розетки (запрос напряжения, тока и мощности)
    smart_plug::handle_mqtt_command(host, node_id, &upper);
}

/// Диспетчер входящих ZCL-пакетов от устройств
pub fn dispatch_incoming_zcl(mut ctx: ZclPacketCtx<'_>) {
    match ctx.cluster_id {
        0x0000 => common::handle_basic_cluster(&ctx),
        0x000A => common::handle_time_cluster(&mut ctx),
        0x0500 => motion_sensor::handle_ias_cluster(&mut ctx),
        0x0B04 => smart_plug::handle_electrical_cluster(&ctx),
        0xEF00 => tuya_smoke::handle_tuya_cluster(&ctx),
        _ => {}
    }

    common::maybe_send_default_response(&mut ctx);
}


pub fn execute_discovery_task(host: &mut EzspHost, task: DiscoveryTask) {
    match task {
        DiscoveryTask::ActiveEp(node_id) => {
            let seq = next_zcl_seq();
            let mut payload = vec![seq];
            payload.extend_from_slice(&node_id.to_le_bytes());
            log_ts!("[DISCOVERY] Запрашиваем активные эндпоинты у 0x{:04X}...", node_id);
            host.send_zdo_request(node_id, 0x0005, &payload);
            thread::sleep(Duration::from_millis(40));
        }
        DiscoveryTask::SimpleDesc(node_id, ep) => {
            let seq = next_zcl_seq();
            let mut payload = vec![seq];
            payload.extend_from_slice(&node_id.to_le_bytes());
            payload.push(ep);
            host.send_zdo_request(node_id, 0x0004, &payload);
            thread::sleep(Duration::from_millis(40));
        }
        DiscoveryTask::EnrollDevice { node_id, ep, has_basic, has_battery, has_ias } => {
            common::enroll_base_device(host, node_id, ep, has_basic, has_battery);
            if has_ias {
                motion_sensor::enroll_ias_zone(host, node_id, ep);
            }
        }
        DiscoveryTask::ZoneEnrollReply(node_id, ep, rx_seq) => {
            motion_sensor::send_zone_enroll_reply(host, node_id, ep, rx_seq);
        }
        DiscoveryTask::ZclDefaultResp(node_id, ep, cluster_id, rx_seq, cmd_id) => {
            host.send_zcl_unicast(node_id, ep, cluster_id, &[0x10, rx_seq, 0x0B, cmd_id, 0x00]);
        }
        DiscoveryTask::TimeReply(node_id, ep, rx_seq) => {
            common::send_time_response(host, node_id, ep, rx_seq);
        }
        DiscoveryTask::MatchDescReply(node_id, rx_seq) => {
            host.send_zdo_request(node_id, 0x8006, &[rx_seq, 0x00, 0x00, 0x00, 0x01, 0x01]);
        }
    }
}

pub fn parse_zdo_and_discovery(
    sender: u16,
    cluster_id: u16,
    zcl_data: &[u8],
    pending_zdo: &mut Vec<DiscoveryTask>,
    nodes_by_eui: &mut HashMap<[u8; 8], u16>,
    eui_by_node: &mut HashMap<u16, [u8; 8]>,
) {
    let b = |slice: &[u8], idx: usize| -> u8 { slice.get(idx).copied().unwrap_or(0) };

    match cluster_id {
        0x0013 if zcl_data.len() >= 11 => {
            let nwk = u16::from_le_bytes([b(zcl_data, 1), b(zcl_data, 2)]);
            let mac = [
                b(zcl_data, 3), b(zcl_data, 4), b(zcl_data, 5), b(zcl_data, 6),
                b(zcl_data, 7), b(zcl_data, 8), b(zcl_data, 9), b(zcl_data, 10),
            ];
            nodes_by_eui.insert(mac, nwk);
            eui_by_node.insert(nwk, mac);
            log_ts!(
                "[ANNOUNCE] Устройство 0x{:04X} (MAC {:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}) в сети!",
                nwk, b(zcl_data, 10), b(zcl_data, 9), b(zcl_data, 8), b(zcl_data, 7),
                b(zcl_data, 6), b(zcl_data, 5), b(zcl_data, 4), b(zcl_data, 3)
            );
            pending_zdo.push(DiscoveryTask::ActiveEp(nwk));
        }
        0x0006 if zcl_data.len() >= 1 => {
            let rx_seq = b(zcl_data, 0);
            log_ts!("[ZDO] Получен Match_Desc_req (seq=0x{:02X}) от 0x{:04X} -> отвечаем EP=1", rx_seq, sender);
            pending_zdo.push(DiscoveryTask::MatchDescReply(sender, rx_seq));
        }
        0x8005 if zcl_data.len() >= 5 => {
            let status = b(zcl_data, 1);
            let nwk = u16::from_le_bytes([b(zcl_data, 2), b(zcl_data, 3)]);
            let ep_count = b(zcl_data, 4) as usize;
            if status == 0x00 && zcl_data.len() >= 5 + ep_count {
                let eps = zcl_data.get(5..5 + ep_count).unwrap_or(&[]);
                log_ts!("[ENDPOINTS] Устройство 0x{:04X} имеет эндпоинты: {:?}", nwk, eps);
                for &ep in eps {
                    pending_zdo.push(DiscoveryTask::SimpleDesc(nwk, ep));
                }
            }
        }
        0x8004 if zcl_data.len() >= 12 => {
            let status = b(zcl_data, 1);
            let nwk = u16::from_le_bytes([b(zcl_data, 2), b(zcl_data, 3)]);
            let desc_len = b(zcl_data, 4) as usize;
            if status == 0x00 && desc_len >= 8 && zcl_data.len() >= 5 + desc_len {
                let d = zcl_data.get(5..5 + desc_len).unwrap_or(&[]);
                let ep = b(d, 0);
                let profile_id = u16::from_le_bytes([b(d, 1), b(d, 2)]);
                let device_id = u16::from_le_bytes([b(d, 3), b(d, 4)]);
                let in_cnt = b(d, 6) as usize;

                let mut pos = 7;
                let mut in_clusters = Vec::new();
                for _ in 0..in_cnt {
                    if pos + 2 <= d.len() {
                        in_clusters.push(format!("0x{:04X}", u16::from_le_bytes([b(d, pos), b(d, pos + 1)])));
                        pos += 2;
                    }
                }

                let mut out_clusters = Vec::new();
                if pos < d.len() {
                    let out_cnt = b(d, pos) as usize;
                    pos += 1;
                    for _ in 0..out_cnt {
                        if pos + 2 <= d.len() {
                            out_clusters.push(format!("0x{:04X}", u16::from_le_bytes([b(d, pos), b(d, pos + 1)])));
                            pos += 2;
                        }
                    }
                }

                log_ts!(
                    "  └─ [EP {}] Profile=0x{:04X}, DeviceID=0x{:04X}\n     InClusters : [{}]\n     OutClusters: [{}]",
                    ep, profile_id, device_id, in_clusters.join(", "), out_clusters.join(", ")
                );

                let has_basic = in_clusters.iter().any(|c| c == "0x0000");
                let has_battery = in_clusters.iter().any(|c| c == "0x0001");
                let has_ias = in_clusters.iter().any(|c| c == "0x0500");

                if has_basic || has_battery || has_ias {
                    pending_zdo.push(DiscoveryTask::EnrollDevice {
                        node_id: nwk, ep, has_basic, has_battery, has_ias,
                    });
                }
            }
        }
        _ => {
            if is_ash_debug() {
                log_ts!("[ZDO 0x{:04X}] от 0x{:04X} -> {:02X?}", cluster_id, sender, zcl_data);
            }
        }
    }
}