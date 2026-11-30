use crate::devices::{DiscoveryTask, ZclPacketCtx};
use crate::ezsp::EzspHost;
use crate::log_ts;
use std::thread;
use std::time::Duration;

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

    log_ts!("[ENROLL] IAS Zone + Battery + Bind для 0x{:04X} выполнены.", node_id);
}

pub fn send_zone_enroll_reply(host: &mut EzspHost, node_id: u16, ep: u8, rx_seq: u8) {
    log_ts!("[ENROLL] Отвечаем на Zone Enroll Request (seq=0x{:02X}) для 0x{:04X}", rx_seq, node_id);
    host.send_zcl_unicast(node_id, ep, 0x0500, &[0x01, rx_seq, 0x00, 0x00, 0x00]);
}

pub fn handle_ias_cluster(ctx: &mut ZclPacketCtx<'_>) {
    if ctx.zcl_data.len() < 3 { return; }
    let fctrl = ctx.zcl_data.first().copied().unwrap_or(0);
    let rx_seq = ctx.zcl_data.get(1).copied().unwrap_or(0);
    let cmd = ctx.zcl_data.get(2).copied().unwrap_or(0);

    if (fctrl & 0x03) == 0x01 {
        if cmd == 0x01 {
            ctx.pending_zdo.push(DiscoveryTask::ZoneEnrollReply(ctx.sender, ctx.src_ep, rx_seq));
        } else if cmd == 0x00 && ctx.zcl_data.len() >= 5 {
            let status = u16::from_le_bytes([
                ctx.zcl_data.get(3).copied().unwrap_or(0),
                ctx.zcl_data.get(4).copied().unwrap_or(0),
            ]);
            let motion = (status & 0x0001) != 0;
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
    }
}
