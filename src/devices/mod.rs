pub mod common;
// pub mod lamp;
pub mod dimmer;
pub mod motion_sensor;
pub mod smart_plug;
pub mod tuya_smoke;

use crate::ezsp::EzspHost;
use crate::format_eui64_hex;
use crate::log_ts;
use crate::utils::is_ash_debug;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::Sender;
use std::thread;
use std::time::Duration;

use std::sync::{Mutex, OnceLock};

#[derive(Clone, Debug)]
pub struct MeshLink {
    pub from: u16,
    pub to: u16,
    pub to_mac: [u8; 8],
    pub dev_type: u8, // 0=Coord, 1=Router, 2=EndDevice
    // pub relationship: u8, // 0=Parent, 1=Child, 2=Sibling
    pub lqi: u8,
}

static ZCL_CMD_SEQ: AtomicU8 = AtomicU8::new(1);

pub fn next_zcl_seq() -> u8 {
    let s = ZCL_CMD_SEQ.fetch_add(1, Ordering::Relaxed);
    if s == 0 {
        1
    } else {
        s
    }
}

#[derive(Clone)]
pub enum DiscoveryTask {
    ActiveEp(u16),
    SimpleDesc(u16, u8),
    RefreshBridge,
    EnrollDevice {
        node_id: u16,
        ep: u8,
        has_basic: bool,
        has_battery: bool,
        has_ias: bool,
        has_occupancy: bool,
        has_onoff: bool,
        has_level: bool,
    },
    ZoneEnrollReply(u16, u8, u8),
    TimeReply(u16, u8, u8),
    ZclDefaultResp(u16, u8, u16, u8, u8),
    MatchDescReply(u16, u8),
    SetEndpoints(u16, Vec<u8>),
    WakeupBind(u16),
    ClearPendingBind(u16),
    ReadBindings(u16, u8),
    AddTransientKey([u8; 8]),
    IeeeAddrReq(u16),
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

fn mesh_links() -> &'static Mutex<Vec<MeshLink>> {
    static LINKS: OnceLock<Mutex<Vec<MeshLink>>> = OnceLock::new();
    LINKS.get_or_init(|| Mutex::new(Vec::new()))
}

pub fn add_mesh_link(
    from: u16,
    to: u16,
    to_mac: [u8; 8],
    dev_type: u8,
    _relationship: u8,
    lqi: u8,
) {
    if to == 0xFFFF || to_mac == [0u8; 8] || to_mac == [0xFF; 8] {
        return;
    }
    if let Ok(mut list) = mesh_links().lock() {
        let prev_lqi = list
            .iter()
            .find(|x| x.from == from && x.to == to)
            .map(|x| x.lqi)
            .unwrap_or(0);
        let final_lqi = if lqi == 0 && prev_lqi > 0 {
            prev_lqi
        } else {
            lqi
        };

        list.retain(|x| !(x.from == from && x.to == to));
        list.push(MeshLink {
            from,
            to,
            to_mac,
            dev_type,
            // relationship,
            lqi: final_lqi,
        });
    }
}

pub fn clear_mesh_links() {
    if let Ok(mut list) = mesh_links().lock() {
        list.clear();
    }
}

pub fn print_mesh_topology() {
    let links = mesh_links().lock().map(|l| l.clone()).unwrap_or_default();
    log_ts!("=== ТОПОЛОГИЯ ZIGBEE MESH-СЕТИ ===");
    log_ts!("[0x0000] Координатор (RK3328)");

    let direct: Vec<MeshLink> = links
        .iter()
        .filter(|l| l.from == 0x0000 && l.to != 0x0000)
        .cloned()
        .collect();

    let direct_ids: std::collections::HashSet<u16> = direct.iter().map(|l| l.to).collect();

    for l in &direct {
        let kind = if l.dev_type == 1 { "Router" } else { "Sensor" };
        log_ts!(
            "  ├─ [0x{:04X}] {} ({}) — LQI: {}",
            l.to,
            kind,
            crate::utils::format_eui64_hex(&l.to_mac),
            l.lqi
        );

        // Показываем все узлы, подключённые через этот роутер (и не висящие напрямую на координаторе)
        for sub in links
            .iter()
            .filter(|s| s.from == l.to && s.to != 0x0000 && !direct_ids.contains(&s.to))
        {
            let sub_kind = if sub.dev_type == 1 {
                "Router"
            } else {
                "Sensor"
            };
            log_ts!(
                "  │    └─ [0x{:04X}] {} ({}) — LQI: {}",
                sub.to,
                sub_kind,
                crate::utils::format_eui64_hex(&sub.to_mac),
                sub.lqi
            );
        }
    }
}

pub fn publish_bridge_state(host: &EzspHost) {
    let links = mesh_links().lock().map(|l| l.clone()).unwrap_or_default();

    // 1. Формируем JSON-карту связей для zigbee/bridge/map
    let map_items: Vec<String> = links
        .iter()
        .map(|l| {
            let kind = if l.dev_type == 1 { "Router" } else { "Sensor" };
            format!(
                r#"{{"from":"0x{:04X}","to":"0x{:04X}","mac":"{}","kind":"{}","lqi":{}}}"#,
                l.from,
                l.to,
                crate::utils::format_eui64_hex(&l.to_mac),
                kind,
                l.lqi
            )
        })
        .collect();
    let map_json = format!("[{}]", map_items.join(","));

    // 2. Объединяем устройства из NVRAM/таблиц и из графа Mesh-связей
    let mut all_devs = host.nodes_by_eui.clone();
    for l in &links {
        if l.to != 0x0000 && l.to != 0xFFFF && l.to_mac != [0u8; 8] {
            all_devs.entry(l.to_mac).or_insert(l.to);
        }
    }

    // 3. Формируем JSON-список всех устройств с учётом справочника quirks.yaml
    let mut dev_items = Vec::new();
    for (mac, nwk) in all_devs {
        if nwk == 0xFFFF || nwk == 0x0000 {
            continue;
        }
        let mac_hex = crate::utils::format_eui64_hex(&mac);
        let link_info = links.iter().find(|l| l.to == nwk);
        let lqi = link_info.map(|l| l.lqi).unwrap_or(255);
        let is_sensor = link_info.map(|l| l.dev_type == 2).unwrap_or(false);

        let (vendor, model_name, dev_type, forced_eps) =
            crate::quirks::resolve_device(&mac_hex, is_sensor);

        let eps = forced_eps.unwrap_or_else(|| {
            host.eps_by_node
                .get(&nwk)
                .cloned()
                .unwrap_or_else(|| vec![host.device_ep(nwk)])
        });
        let ct_eps = crate::quirks::get_color_temp_eps(&mac_hex);
        dev_items.push(format!(
            r#"{{"mac":"{}","nwk":"0x{:04X}","vendor":"{}","model":"{}","type":"{}","lqi":{},"ep":{},"endpoints":{:?},"color_temp_eps":{:?}}}"#,
            mac_hex,
            nwk,
            vendor,
            model_name,
            dev_type,
            lqi,
            eps.first().copied().unwrap_or(1),
            eps,
            ct_eps
        ));
    }
    let devs_json = format!("[{}]", dev_items.join(","));

    let _ = host
        .mqtt_tx
        .send(("zigbee/bridge/devices".to_string(), devs_json));
    let _ = host
        .mqtt_tx
        .send(("zigbee/bridge/map".to_string(), map_json));
}

pub fn forget_device(mac: Option<[u8; 8]>, nwk: Option<u16>) {
    if let Ok(mut links) = mesh_links().lock() {
        links.retain(|l| {
            let match_mac = mac.map(|m| l.to_mac == m).unwrap_or(false);
            let match_nwk = nwk.map(|id| l.to == id || l.from == id).unwrap_or(false);
            !(match_mac || match_nwk)
        });
    }
}

/// Диспетчер входящих ZCL-пакетов от устройств
pub fn dispatch_incoming_zcl(mut ctx: ZclPacketCtx<'_>) {
    let sender = ctx.sender;
    // let src_ep = ctx.src_ep;

    match ctx.cluster_id {
        0x0000 => {
            common::handle_basic_cluster(&ctx);
            if !ctx
                .pending_zdo
                .iter()
                .any(|t| matches!(t, DiscoveryTask::RefreshBridge))
            {
                ctx.pending_zdo.push(DiscoveryTask::RefreshBridge);
            }
        }
        0x0001 => {
            common::handle_basic_cluster(&ctx);
            let cmd = ctx.zcl_data.get(2).copied().unwrap_or(0);
            if cmd == 0x0A && !motion_sensor::is_sensor_active(sender) {
                motion_sensor::mark_sensor_active(sender);
                ctx.pending_zdo.push(DiscoveryTask::ActiveEp(sender));
            }
        }

        0x0006 | 0x0008 | 0x0300 => dimmer::handle_dimmer_cluster(&ctx),
        0x000A => common::handle_time_cluster(&mut ctx),
        0x0406 => motion_sensor::handle_occupancy_cluster(&mut ctx),
        0x0500 => motion_sensor::handle_ias_cluster(&mut ctx),
        0x0B04 => smart_plug::handle_electrical_cluster(&ctx),
        0xEF00 => tuya_smoke::handle_tuya_cluster(&ctx),
        _ => {}
    }

    common::maybe_send_default_response(&mut ctx);
}

pub fn execute_discovery_task(host: &mut EzspHost, task: DiscoveryTask) {
    match task {
        DiscoveryTask::IeeeAddrReq(nwk) => {
            let mut payload = Vec::with_capacity(4);
            payload.extend_from_slice(&nwk.to_le_bytes());
            payload.push(0x00); // Single device response
            payload.push(0x00); // startIndex = 0
            log_ts!(
                "[ZDO] Неизвестный NodeID 0x{:04X} — запрашиваем IEEE_addr_req (0x0001)...",
                nwk
            );
            host.send_zdo_request(nwk, 0x0001, &payload);
        }

        DiscoveryTask::AddTransientKey(mac) => {
            let mut tlk = Vec::with_capacity(24);
            tlk.extend_from_slice(&mac);
            tlk.extend_from_slice(&crate::ezsp::setup::ZIGBEE_ALLIANCE_09_KEY);
            if let Some(d) = host.send_ezsp(0x00AF, &tlk) {
                log_ts!(
                    "[KEY] Персональный транзитный ключ для {} добавлен: 0x{:02X}",
                    format_eui64_hex(&mac),
                    d.first().copied().unwrap_or(0xFF)
                );
            }
        }
        DiscoveryTask::EnrollDevice {
            node_id,
            ep,
            has_basic,
            has_battery,
            has_ias,
            has_occupancy,
            has_onoff,
            has_level,
        } => {
            host.add_device_ep(node_id, ep);

            if let Some(&mac) = host.eui_by_node.get(&node_id) {
                let mac_hex = crate::utils::format_eui64_hex(&mac);
                let detected = if has_ias {
                    Some("sensor")
                } else if has_level {
                    Some("dimmer")
                } else if has_onoff {
                    Some("light")
                } else {
                    None
                };
                if let Some(t) = detected {
                    let eps = host
                        .eps_by_node
                        .get(&node_id)
                        .cloned()
                        .unwrap_or_else(|| vec![ep]);
                    crate::quirks::register_device_clusters(&mac_hex, t, &eps);
                }
            }

            common::enroll_base_device(host, node_id, ep, has_basic, has_battery, has_onoff);
            if has_ias {
                motion_sensor::enroll_ias_zone(host, node_id, ep);
            } else if has_occupancy {
                motion_sensor::enroll_occupancy(host, node_id, ep);
            }
            if has_onoff {
                host.send_zcl_unicast(node_id, ep, 0x0006, &[0x00, 0x01, 0x00, 0x00]);
            }
            if has_level {
                host.send_zcl_unicast(node_id, ep, 0x0008, &[0x00, 0x02, 0x00, 0x00]);
            }
            publish_bridge_state(host);
        }

        DiscoveryTask::RefreshBridge => {
            publish_bridge_state(host);
        }
        DiscoveryTask::ActiveEp(node_id) => {
            let seq = next_zcl_seq();
            let mut payload = vec![seq];
            payload.extend_from_slice(&node_id.to_le_bytes());
            log_ts!(
                "[DISCOVERY] Запрашиваем активные эндпоинты у 0x{:04X}...",
                node_id
            );
            host.send_zdo_request(node_id, 0x0005, &payload);
            thread::sleep(Duration::from_millis(40));
        }
        DiscoveryTask::ClearPendingBind(node_id) => {
            if let Some(&mac) = host.eui_by_node.get(&node_id) {
                host.pending_binds.retain(|t| t.src_mac != mac);
                log_ts!(
                    "[BIND QUEUE] Привязка для 0x{:04X} подтверждена, удалена из очереди",
                    node_id
                );
            }
        }
        DiscoveryTask::WakeupBind(node_id) => {
            host.flush_pending_binds_for_node(node_id);
        }
        DiscoveryTask::SimpleDesc(node_id, ep) => {
            let seq = next_zcl_seq();
            let mut payload = vec![seq];
            payload.extend_from_slice(&node_id.to_le_bytes());
            payload.push(ep);
            host.send_zdo_request(node_id, 0x0004, &payload);
            thread::sleep(Duration::from_millis(40));
        }
        DiscoveryTask::SetEndpoints(node_id, eps) => {
            for ep in eps {
                host.add_device_ep(node_id, ep);
            }
            publish_bridge_state(host);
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
        DiscoveryTask::ReadBindings(node_id, start_index) => {
            let seq = next_zcl_seq();
            log_ts!(
                "[ZDO 0x0033] Запрашиваем таблицу привязок 0x{:04X} (start={})...",
                node_id,
                start_index
            );
            host.send_zdo_request(node_id, 0x0033, &[seq, start_index]);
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
    mqtt_tx: &std::sync::mpsc::Sender<(String, String)>,
) {
    let b = |slice: &[u8], idx: usize| -> u8 { slice.get(idx).copied().unwrap_or(0) };

    match cluster_id {
        0x8000 | 0x8001 if zcl_data.len() >= 12 => {
            let status = b(zcl_data, 1);
            if status == 0x00 {
                let mac = [
                    b(zcl_data, 2),
                    b(zcl_data, 3),
                    b(zcl_data, 4),
                    b(zcl_data, 5),
                    b(zcl_data, 6),
                    b(zcl_data, 7),
                    b(zcl_data, 8),
                    b(zcl_data, 9),
                ];
                let nwk = u16::from_le_bytes([b(zcl_data, 10), b(zcl_data, 11)]);
                nodes_by_eui.insert(mac, nwk);
                eui_by_node.insert(nwk, mac);
                let mac_str = crate::utils::format_eui64_hex(&mac);
                crate::quirks::update_device_nwk(&mac_str, nwk);
                log_ts!(
                    "   └─ [ONLINE] Устройство MAC={} ответило -> NodeID=0x{:04X}",
                    mac_str,
                    nwk
                );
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
                        in_clusters.push(format!(
                            "0x{:04X}",
                            u16::from_le_bytes([b(d, pos), b(d, pos + 1)])
                        ));
                        pos += 2;
                    }
                }

                let mut out_clusters = Vec::new();
                if pos < d.len() {
                    let out_cnt = b(d, pos) as usize;
                    pos += 1;
                    for _ in 0..out_cnt {
                        if pos + 2 <= d.len() {
                            out_clusters.push(format!(
                                "0x{:04X}",
                                u16::from_le_bytes([b(d, pos), b(d, pos + 1)])
                            ));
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
                let has_occupancy = in_clusters.iter().any(|c| c == "0x0406");
                let has_onoff = in_clusters.iter().any(|c| c == "0x0006");
                let has_level = in_clusters.iter().any(|c| c == "0x0008");

                let has_color_temp = in_clusters.iter().any(|c| c == "0x0300");
                if let Some(mac) = eui_by_node.get(&nwk) {
                    let mac_str = format_eui64_hex(mac);
                    crate::quirks::register_endpoint_capabilities(&mac_str, ep, has_color_temp);
                    let has_color_temp = in_clusters.iter().any(|c| c == "0x0300");
                    if let Some(mac) = eui_by_node.get(&nwk) {
                        let mac_str = format_eui64_hex(mac);
                        crate::quirks::register_endpoint_capabilities(&mac_str, ep, has_color_temp);
                        pending_zdo.push(DiscoveryTask::RefreshBridge);
                    }
                }

                if has_basic || has_battery || has_ias || has_onoff {
                    pending_zdo.push(DiscoveryTask::EnrollDevice {
                        node_id: nwk,
                        ep,
                        has_basic,
                        has_battery,
                        has_ias,
                        has_occupancy,
                        has_onoff,
                        has_level,
                    });
                }
            }
        }
        0x8005 if zcl_data.len() >= 5 => {
            let status = b(zcl_data, 1);
            let nwk = u16::from_le_bytes([b(zcl_data, 2), b(zcl_data, 3)]);
            let ep_count = b(zcl_data, 4) as usize;
            if status == 0x00 && zcl_data.len() >= 5 + ep_count {
                let eps: Vec<u8> = zcl_data
                    .get(5..5 + ep_count)
                    .unwrap_or(&[])
                    .iter()
                    .copied()
                    .filter(|&e| e != 242 && e != 0)
                    .collect();
                log_ts!(
                    "[ENDPOINTS] Устройство 0x{:04X} имеет эндпоинты: {:?}",
                    nwk,
                    eps
                );
                pending_zdo.push(DiscoveryTask::SetEndpoints(nwk, eps.clone()));
                for &ep in &eps {
                    pending_zdo.push(DiscoveryTask::SimpleDesc(nwk, ep));
                }
            }
        }
        0x0006 if zcl_data.len() >= 1 => {
            let rx_seq = b(zcl_data, 0);
            log_ts!(
                "[ZDO] Получен Match_Desc_req (seq=0x{:02X}) от 0x{:04X} -> отвечаем EP=1",
                rx_seq,
                sender
            );
            pending_zdo.push(DiscoveryTask::MatchDescReply(sender, rx_seq));
        }
        0x0013 if zcl_data.len() >= 11 => {
            let nwk = u16::from_le_bytes([b(zcl_data, 1), b(zcl_data, 2)]);
            let mac = [
                b(zcl_data, 3),
                b(zcl_data, 4),
                b(zcl_data, 5),
                b(zcl_data, 6),
                b(zcl_data, 7),
                b(zcl_data, 8),
                b(zcl_data, 9),
                b(zcl_data, 10),
            ];
            nodes_by_eui.insert(mac, nwk);
            eui_by_node.insert(nwk, mac);
            crate::quirks::update_device_nwk(&crate::utils::format_eui64_hex(&mac), nwk);
            log_ts!(
                "[ANNOUNCE] Устройство 0x{:04X} (MAC {:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}) в сети!",
                nwk, b(zcl_data, 10), b(zcl_data, 9), b(zcl_data, 8), b(zcl_data, 7),
                b(zcl_data, 6), b(zcl_data, 5), b(zcl_data, 4), b(zcl_data, 3)
            );
            pending_zdo.push(DiscoveryTask::ActiveEp(nwk));
        }
        0x8021 | 0x8022 if zcl_data.len() >= 2 => {
            let status = b(zcl_data, 1);
            log_ts!(
                "[ZDO 0x{:04X}] от 0x{:04X} -> status=0x{:02X} ({})",
                cluster_id,
                sender,
                status,
                if status == 0x00 { "OK" } else { "ERR" }
            );
            if status == 0x00 {
                // Сигнализируем, что очередь для sender можно очистить
                pending_zdo.push(DiscoveryTask::ClearPendingBind(sender));
            }
        }
        // ZDO Mgmt_Lqi_rsp (0x8031) — список всех соседей роутера (2-й прыжок mesh-сети)
        0x8031 if zcl_data.len() >= 5 => {
            let status = b(zcl_data, 1);
            let list_count = b(zcl_data, 4) as usize;
            if status == 0x00 {
                let mut pos = 5;
                for _ in 0..list_count {
                    if pos + 22 <= zcl_data.len() {
                        let mut mac = [0u8; 8];
                        mac.copy_from_slice(&zcl_data[pos + 8..pos + 16]);
                        let nwk = u16::from_le_bytes([zcl_data[pos + 16], zcl_data[pos + 17]]);
                        let flags = zcl_data[pos + 18];
                        let dev_type = flags & 0x03;
                        let relationship = (flags >> 4) & 0x07;
                        let lqi = zcl_data[pos + 21];

                        if mac != [0u8; 8] && mac != [0xFF; 8] && nwk != 0xFFFF {
                            if nwk != 0x0000 {
                                nodes_by_eui.insert(mac, nwk);
                                eui_by_node.insert(nwk, mac);
                                crate::quirks::update_device_nwk(
                                    &crate::utils::format_eui64_hex(&mac),
                                    nwk,
                                );
                            }
                            add_mesh_link(sender, nwk, mac, dev_type, relationship, lqi);
                        }
                        pos += 22;
                    } else {
                        break;
                    }
                }
            }
        }
        0x8033 => {
            if zcl_data.len() >= 5 && zcl_data[1] == 0x00 {
                let total = zcl_data[2];
                let start = zcl_data[3];
                let count = zcl_data[4];
                let mut pos = 5;
                let mut items = Vec::new();

                for _ in 0..count {
                    if pos + 12 > zcl_data.len() {
                        break;
                    }
                    let mut src_mac = [0u8; 8];
                    src_mac.copy_from_slice(&zcl_data[pos..pos + 8]);
                    let src_ep = zcl_data[pos + 8];
                    let cluster = u16::from_le_bytes([zcl_data[pos + 9], zcl_data[pos + 10]]);
                    let dst_mode = zcl_data[pos + 11];
                    pos += 12;

                    if dst_mode == 0x03 && pos + 9 <= zcl_data.len() {
                        let mut dst_mac = [0u8; 8];
                        dst_mac.copy_from_slice(&zcl_data[pos..pos + 8]);
                        let dst_ep = zcl_data[pos + 8];
                        pos += 9;
                        items.push(format!(
                            r#"{{"from":"{}","from_ep":{},"cluster":{},"to":"{}","to_ep":{}}}"#,
                            crate::utils::format_eui64_hex(&src_mac),
                            src_ep,
                            cluster,
                            crate::utils::format_eui64_hex(&dst_mac),
                            dst_ep
                        ));
                    } else if dst_mode == 0x01 && pos + 2 <= zcl_data.len() {
                        pos += 2;
                    } else {
                        break;
                    }
                }

                let json = format!(
                    r#"{{"nwk":"0x{:04X}","total":{},"start":{},"items":[{}]}}"#,
                    sender,
                    total,
                    start,
                    items.join(",")
                );
                let next_start = start.saturating_add(count);
                if next_start < total && count > 0 {
                    let next_start = start.saturating_add(count);
                    if next_start < total
                        && count > 0
                        && !pending_zdo
                            .iter()
                            .any(|t| matches!(t, DiscoveryTask::ReadBindings(id, s) if *id == sender && *s == next_start))
                    {
                        pending_zdo.push(DiscoveryTask::ReadBindings(sender, next_start));
                    }

                    pending_zdo.push(DiscoveryTask::ReadBindings(sender, next_start));
                }

                log_ts!("[ZDO 0x8033] Таблица привязок 0x{:04X}: {}", sender, json);
                let _ = mqtt_tx.send(("zigbee/bridge/bindings".to_string(), json));
            }
        }

        _ => {
            if is_ash_debug() {
                log_ts!(
                    "[ZDO 0x{:04X}] от 0x{:04X} -> {:02X?}",
                    cluster_id,
                    sender,
                    zcl_data
                );
            }
        }
    }
}
