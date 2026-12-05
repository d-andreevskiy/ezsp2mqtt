use crate::devices::{DiscoveryTask, ZclPacketCtx};
use crate::ezsp::EzspHost;
use crate::log_ts;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Общая команда ON / OFF / TOGGLE (Cluster 0x0006) — работает для всех ламп, розеток и реле
pub fn handle_mqtt_on_off(host: &mut EzspHost, node_id: u16, seq: u8, upper_payload: &str) {
    let zcl_cmd = if upper_payload.contains("ON") && !upper_payload.contains("OFF") {
        Some(0x01u8)
    } else if upper_payload.contains("OFF") {
        Some(0x00u8)
    } else if upper_payload.contains("TOGGLE") {
        Some(0x02u8)
    } else {
        None
    };

    if let Some(c) = zcl_cmd {
        log_ts!("[MQTT CMD] Отправляем ZCL On/Off (cmd=0x{:02X}) на 0x{:04X}", c, node_id);
        let ep = host.device_ep(node_id);
        host.send_zcl_unicast(node_id, ep, 0x0006, &[0x01, seq, c]);
    }
}

/// Базовое рукопожатие (чтение вендора/модели, Tuya magic, батарейка)
pub fn enroll_base_device(
    host: &mut EzspHost,
    node_id: u16,
    ep: u8,
    has_basic: bool,
    has_battery: bool,
    has_onoff: bool,
) {
    log_ts!("[ENROLL] Базовое рукопожатие для 0x{:04X} (EP={})...", node_id, ep);

    if has_basic {
        let read_basic = [
            0x00, 0x01, 0x00, 0x04, 0x00, 0x00, 0x00, 0x01, 0x00, 0x05, 0x00, 0x07, 0x00, 0xFE, 0xFF,
        ];
        host.send_zcl_unicast(node_id, ep, 0x0000, &read_basic);
        thread::sleep(Duration::from_millis(40));

        let write_tuya_magic = [0x00, 0x08, 0x02, 0xDE, 0xFF, 0x20, 0x0D];
        host.send_zcl_unicast(node_id, ep, 0x0000, &write_tuya_magic);
        thread::sleep(Duration::from_millis(40));
    }

    if has_onoff {
        if let Some(&eui) = host.eui_by_node.get(&node_id) {
            let mut bind = Vec::with_capacity(22);
            bind.push(0x03);
            bind.extend_from_slice(&eui);
            bind.push(ep);
            bind.extend_from_slice(&0x0006u16.to_le_bytes());
            bind.push(0x03);
            bind.extend_from_slice(&host.coord_eui64);
            bind.push(0x01);
            log_ts!("[BIND] Привязываем Cluster 0x0006 устройства 0x{:04X} (EP={})...", node_id, ep);
            host.send_zdo_request(node_id, 0x0021, &bind);
        }
    }  

    if has_battery {
        let read_battery = [0x00, 0x04, 0x00, 0x20, 0x00, 0x21, 0x00];
        host.send_zcl_unicast(node_id, ep, 0x0001, &read_battery);
        thread::sleep(Duration::from_millis(40));
    }
}

/// Разбор ответа на Basic (0x0000): вывод Вендора (0x0004) и Модели (0x0005)
pub fn handle_basic_cluster(ctx: &ZclPacketCtx<'_>) {
    if ctx.zcl_data.len() < 4 { return; }
    let fctrl = ctx.zcl_data.first().copied().unwrap_or(0);
    let hdr_len = if (fctrl & 0x04) != 0 { 5 } else { 3 };
    if ctx.zcl_data.get(hdr_len - 1).copied() != Some(0x01) { return; }

    let mut pos = hdr_len;
    let mut vendor = String::new();
    let mut model = String::new();

    while pos + 3 <= ctx.zcl_data.len() {
        let attr_id = u16::from_le_bytes([
            ctx.zcl_data.get(pos).copied().unwrap_or(0),
            ctx.zcl_data.get(pos + 1).copied().unwrap_or(0),
        ]);
        let status = ctx.zcl_data.get(pos + 2).copied().unwrap_or(0xFF);
        pos += 3;
        if status != 0x00 { continue; }
        let Some(&dtype) = ctx.zcl_data.get(pos) else { break };
        pos += 1;

        match dtype {
            0x42 => {
                let Some(&slen) = ctx.zcl_data.get(pos) else { break };
                pos += 1;
                let len = slen as usize;
                if slen != 0xFF && pos + len <= ctx.zcl_data.len() {
                    let s = String::from_utf8_lossy(&ctx.zcl_data[pos..pos + len]).trim().to_string();
                    if attr_id == 0x0004 { vendor = s; }
                    else if attr_id == 0x0005 { model = s; }                    
                    pos += len;
                }
            }
            0x20 | 0x10 | 0x30 => pos += 1,
            0x21 | 0x29 => pos += 2,
            _ => break,
        }
    }

    if !vendor.is_empty() || !model.is_empty() {
        log_ts!(
            "   └─ [DEVICE INFO 0x{:04X} ({})] Вендор: \"{}\" | Модель: \"{}\"",
            ctx.sender,
            ctx.dev_topic_prefix,
            if vendor.is_empty() { "?" } else { &vendor },
            if model.is_empty() { "?" } else { &model }
        );
    }
}

pub fn handle_time_cluster(ctx: &mut ZclPacketCtx<'_>) {
    if ctx.zcl_data.len() >= 3 {
        let rx_seq = ctx.zcl_data.get(1).copied().unwrap_or(0);
        let cmd = ctx.zcl_data.get(2).copied().unwrap_or(0);
        if cmd == 0x00 {
            ctx.pending_zdo.push(DiscoveryTask::TimeReply(ctx.sender, ctx.src_ep, rx_seq));
        }
    }
}

pub fn send_time_response(host: &mut EzspHost, node_id: u16, ep: u8, rx_seq: u8) {
    let now_unix = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as u32;
    let zigbee_utc = now_unix.saturating_sub(946_684_800);
    let zigbee_local = zigbee_utc + 3 * 3600;

    let mut resp = vec![0x18, rx_seq, 0x01];
    resp.extend_from_slice(&[0x00, 0x00, 0x00, 0xE2]);
    resp.extend_from_slice(&zigbee_utc.to_le_bytes());
    resp.extend_from_slice(&[0x07, 0x00, 0x00, 0x23]);
    resp.extend_from_slice(&zigbee_local.to_le_bytes());

    log_ts!("[TIME] Отправляем текущее время Zigbee устройству 0x{:04X}", node_id);
    host.send_zcl_unicast(node_id, ep, 0x000A, &resp);
}

pub fn maybe_send_default_response(ctx: &mut ZclPacketCtx<'_>) {
    if ctx.zcl_data.len() >= 3 {
        let fctrl = ctx.zcl_data.first().copied().unwrap_or(0);
        let rx_seq = ctx.zcl_data.get(1).copied().unwrap_or(0);
        let cmd = ctx.zcl_data.get(2).copied().unwrap_or(0);

        let is_enroll_req = ctx.cluster_id == 0x0500 && (fctrl & 0x03) == 0x01 && cmd == 0x01;
        let is_time_read = ctx.cluster_id == 0x000A && (fctrl & 0x03) == 0x00 && cmd == 0x00;

        if (fctrl & 0x08) != 0 && (fctrl & 0x10) == 0 && cmd != 0x0B && !is_enroll_req && !is_time_read {
            ctx.pending_zdo.push(DiscoveryTask::ZclDefaultResp(
                ctx.sender, ctx.src_ep, ctx.cluster_id, rx_seq, cmd,
            ));
        }
    }
}
