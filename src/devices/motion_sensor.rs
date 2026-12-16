use crate::devices::{DiscoveryTask, ZclPacketCtx};
use crate::ezsp::EzspHost;
use crate::log_ts;
use std::thread;
use std::time::Duration;
use std::collections::HashSet;
use std::sync::Mutex;
use std::sync::OnceLock;

fn enrolled_sensors() -> &'static Mutex<HashSet<u16>> {
    static SET: OnceLock<Mutex<HashSet<u16>>> = OnceLock::new();
    SET.get_or_init(|| Mutex::new(HashSet::new()))
}

pub fn mark_sensor_active(node_id: u16) {
    if let Ok(mut set) = enrolled_sensors().lock() {
        set.insert(node_id);
    }
}

pub fn is_sensor_active(node_id: u16) -> bool {
    enrolled_sensors()
        .lock()
        .map(|set| set.contains(&node_id))
        .unwrap_or(false)
}
pub fn enroll_ias_zone(host: &mut EzspHost, node_id: u16, ep: u8) {
    let mut write_cie = vec![0x00, 0x02, 0x02, 0x10, 0x00, 0xF0];
    write_cie.extend_from_slice(&host.coord_eui64);
    host.send_zcl_unicast(node_id, ep, 0x0500, &write_cie);
    thread::sleep(Duration::from_millis(40));

    let read_ias = [0x00, 0x05, 0x00, 0x00, 0x00, 0x01, 0x00, 0x02, 0x00];
    host.send_zcl_unicast(node_id, ep, 0x0500, &read_ias);
    thread::sleep(Duration::from_millis(40));

    if let Some(&eui) = host.eui_by_node.get(&node_id) {
        let mut payload = Vec::with_capacity(22);
        payload.push(0x01);
        payload.extend_from_slice(&eui);
        payload.push(ep);
        payload.extend_from_slice(&0x0500u16.to_le_bytes());
        payload.push(0x03);
        payload.extend_from_slice(&host.coord_eui64);
        payload.push(0x01);

        log_ts!("[BIND] Привязываем Cluster 0x0500 устройства 0x{:04X} к координатору...", node_id);
        host.send_zdo_request(node_id, 0x0021, &payload);
    }

    let cfg_rep_bat = [0x00, 0x06, 0x06, 0x00, 0x21, 0x00, 0x20, 0x10, 0x0E, 0x60, 0x54, 0x01];
    host.send_zcl_unicast(node_id, ep, 0x0001, &cfg_rep_bat);
    thread::sleep(Duration::from_millis(40));

    let cfg_rep_ias = [0x00, 0x07, 0x06, 0x00, 0x02, 0x00, 0x19, 0x00, 0x00, 0x10, 0x0E];
    host.send_zcl_unicast(node_id, ep, 0x0500, &cfg_rep_ias);
    thread::sleep(Duration::from_millis(40));

    // Принудительный Zone Enroll Response для ревизий Tuya (_TZ3000_zk2xi5uz),
    // которые не отправляют Zone Enroll Request самостоятельно
    host.send_zcl_unicast(node_id, ep, 0x0500, &[0x01, 0x09, 0x00, 0x00, 0x00]);

    mark_sensor_active(node_id);

    log_ts!("[ENROLL] IAS Zone + Battery + Bind для 0x{:04X} выполнены.", node_id);
}

pub fn send_zone_enroll_reply(host: &mut EzspHost, node_id: u16, ep: u8, rx_seq: u8) {
    log_ts!("[ENROLL] Отвечаем на Zone Enroll Request (seq=0x{:02X}) для 0x{:04X}", rx_seq, node_id);
    host.send_zcl_unicast(node_id, ep, 0x0500, &[0x01, rx_seq, 0x00, 0x00, 0x00]);
}

pub fn handle_ias_cluster(ctx: &mut ZclPacketCtx<'_>) {
    if ctx.zcl_data.len() < 3 {
        return;
    }
    let fctrl = ctx.zcl_data.first().copied().unwrap_or(0);
    let rx_seq = ctx.zcl_data.get(1).copied().unwrap_or(0);
    let cmd = ctx.zcl_data.get(2).copied().unwrap_or(0);

    // 1. Cluster-specific: Zone Enroll Request (0x01) или Zone Status Change Notification (0x00)
    if (fctrl & 0x03) == 0x01 {
        if cmd == 0x01 {
            ctx.pending_zdo
                .push(DiscoveryTask::ZoneEnrollReply(ctx.sender, ctx.src_ep, rx_seq));
        } else if cmd == 0x00 && ctx.zcl_data.len() >= 5 {
            let status = u16::from_le_bytes([
                ctx.zcl_data.get(3).copied().unwrap_or(0),
                ctx.zcl_data.get(4).copied().unwrap_or(0),
            ]);
            publish_motion(ctx, (status & 0x0001) != 0);
        }
    }
    // 2. Global Report Attributes (cmd = 0x0A) для ZoneStatus (0x0002)
    else if (fctrl & 0x03) == 0x00 && cmd == 0x0A && ctx.zcl_data.len() >= 8 {
        let attr_id = u16::from_le_bytes([
            ctx.zcl_data.get(3).copied().unwrap_or(0),
            ctx.zcl_data.get(4).copied().unwrap_or(0),
        ]);
        if attr_id == 0x0002 {
            let status = u16::from_le_bytes([
                ctx.zcl_data.get(6).copied().unwrap_or(0),
                ctx.zcl_data.get(7).copied().unwrap_or(0),
            ]);
            publish_motion(ctx, (status & 0x0001) != 0);
        }
    }
}

fn publish_motion(ctx: &ZclPacketCtx<'_>, motion: bool) {
    log_ts!(
        ">>> [ДАТЧИК 0x{:04X} ({})] {}",
        ctx.sender,
        ctx.dev_topic_prefix,
        if motion { "ДВИЖЕНИЕ!" } else { "нет движения" }
    );
    let _ = ctx.mqtt_tx.send((
        format!("zigbee/{}/occupancy", ctx.dev_topic_prefix),
        if motion { "true".to_string() } else { "false".to_string() },
    ));
}


pub fn enroll_occupancy(host: &mut EzspHost, node_id: u16, ep: u8) {
    if let Some(&eui) = host.eui_by_node.get(&node_id) {
        let mut payload = Vec::with_capacity(22);
        payload.push(0x01);
        payload.extend_from_slice(&eui);
        payload.push(ep);
        payload.extend_from_slice(&0x0406u16.to_le_bytes());
        payload.push(0x03);
        payload.extend_from_slice(&host.coord_eui64);
        payload.push(0x01);

        log_ts!("[BIND] Привязываем Cluster 0x0406 (Occupancy) устройства 0x{:04X}...", node_id);
        host.send_zdo_request(node_id, 0x0021, &payload);
    }

    // Configure Reporting: Cluster 0x0406, Attr 0x0000 (Occupancy), DataType 0x18 (Bitmap8), min=0, max=3600
    let cfg_rep_occ = [0x00, 0x08, 0x06, 0x00, 0x00, 0x18, 0x00, 0x00, 0x10, 0x0E];
    host.send_zcl_unicast(node_id, ep, 0x0406, &cfg_rep_occ);
    thread::sleep(Duration::from_millis(40));

    // Батарейка (0x0001)
    let cfg_rep_bat = [0x00, 0x06, 0x06, 0x00, 0x21, 0x00, 0x20, 0x10, 0x0E, 0x60, 0x54, 0x01];
    host.send_zcl_unicast(node_id, ep, 0x0001, &cfg_rep_bat);

    mark_sensor_active(node_id);
    log_ts!("[ENROLL] Occupancy (0x0406) + Battery для 0x{:04X} выполнены.", node_id);
}

pub fn handle_occupancy_cluster(ctx: &ZclPacketCtx<'_>) {
    if ctx.zcl_data.len() < 7 {
        return;
    }
    let fctrl = ctx.zcl_data[0];
    let cmd = ctx.zcl_data[2];

    // Global Report Attributes (0x0A) или Read Attributes Response (0x01)
    if (fctrl & 0x03) == 0x00 && (cmd == 0x0A || cmd == 0x01) {
        let attr_id = u16::from_le_bytes([ctx.zcl_data[3], ctx.zcl_data[4]]);
        if attr_id == 0x0000 {
            let val = if cmd == 0x01 {
                // В Read Attributes Response есть байт статуса (data[5]), тип (data[6]), значение (data[7])
                ctx.zcl_data.get(7).copied().unwrap_or(0)
            } else {
                // В Report Attributes: тип (data[5] == 0x18), значение (data[6])
                ctx.zcl_data.get(6).copied().unwrap_or(0)
            };
            publish_motion(ctx, (val & 0x01) != 0);
        }
    }
}
