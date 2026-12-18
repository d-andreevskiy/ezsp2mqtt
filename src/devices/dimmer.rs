use crate::ezsp::EzspHost;
use crate::log_ts;
use std::sync::atomic::{AtomicU8, Ordering};

static ZCL_SEQ: AtomicU8 = AtomicU8::new(1);

fn next_zcl_seq() -> u8 {
    ZCL_SEQ.fetch_add(1, Ordering::Relaxed)
}

fn extract_json_num(payload: &str, key: &str) -> Option<u64> {
    let needle = format!("\"{}\"", key);
    let idx = payload.find(&needle)?;
    let rest = payload[idx + needle.len()..].trim_start();
    let rest = rest.strip_prefix(':')?.trim_start();
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse::<u64>().ok()
}

pub fn handle_mqtt_command(
    host: &mut EzspHost,
    node_id: u16,
    default_ep: u8,
    payload: &str,
) -> bool {
    let trimmed = payload.trim();
    let mut handled = false;

    // 1. Простой текстовый формат: "ON", "OFF", "TOGGLE"
    if !trimmed.starts_with('{') {
        let cmd_id = match trimmed.to_uppercase().as_str() {
            "ON" | "1" | "TRUE" => Some(0x01u8),
            "OFF" | "0" | "FALSE" => Some(0x00u8),
            "TOGGLE" => Some(0x02u8),
            _ => None,
        };
        if let Some(c) = cmd_id {
            let seq = next_zcl_seq();
            log_ts!(
                "[DIMMER 0x{:04X}] EP={} -> OnOff=0x{:02X}",
                node_id,
                default_ep,
                c
            );
            host.send_zcl_unicast(node_id, default_ep, 0x0006, &[0x01, seq, c]);
            let seq_r = next_zcl_seq();
            host.send_zcl_unicast(node_id, default_ep, 0x0006, &[0x00, seq_r, 0x00, 0x00]);
            return true;
        }
        return false;
    }

    // 2. JSON-формат: {"endpoint": 1..3, "state": "ON"|"OFF", "brightness": 0..254, "transition": 3}
    let ep = extract_json_num(trimmed, "endpoint")
        .map(|v| v as u8)
        .unwrap_or(default_ep);

    // Цветовая температура (Cluster 0x0300, Cmd 0x0A = MoveToColorTemperature)
    if let Some(ct) = extract_json_num(trimmed, "color_temp") {
        let mired = (ct as u16).clamp(153, 500);
        let tr_ds: u16 = extract_json_num(trimmed, "transition")
            .map(|v| v as u16)
            .unwrap_or(3);
        let seq = next_zcl_seq();

        let mut zcl = vec![0x01, seq, 0x0A];
        zcl.extend_from_slice(&mired.to_le_bytes());
        zcl.extend_from_slice(&tr_ds.to_le_bytes());

        log_ts!(
            "[DIMMER 0x{:04X}] EP={} -> ColorTemp={} mired",
            node_id,
            ep,
            mired
        );
        host.send_zcl_unicast(node_id, ep, 0x0300, &zcl);
        let seq_r = next_zcl_seq();
        host.send_zcl_unicast(node_id, ep, 0x0008, &[0x00, seq_r, 0x00, 0x00]);

        handled = true;
    }

    // Регулировка яркости (Cluster 0x0008, Cmd 0x04 = MoveToLevelWithOnOff)
    if let Some(bri) = extract_json_num(trimmed, "brightness") {
        let level = bri.min(254) as u8;
        let tr_ds: u16 = extract_json_num(trimmed, "transition")
            .map(|v| v as u16)
            .unwrap_or(3);
        let seq = next_zcl_seq();

        let mut zcl = vec![0x01, seq, 0x04, level];
        zcl.extend_from_slice(&tr_ds.to_le_bytes());

        log_ts!(
            "[DIMMER 0x{:04X}] EP={} -> MoveToLevel={} (tr={}ds)",
            node_id,
            ep,
            level,
            tr_ds
        );
        host.send_zcl_unicast(node_id, ep, 0x0008, &zcl);
        handled = true;
    }

    // Включение / выключение (Cluster 0x0006, Cmd 0x01 = ON, 0x00 = OFF, 0x02 = TOGGLE)
    if let Some(idx) = trimmed.find("\"state\"") {
        let rest = trimmed[idx + 7..].trim_start();
        if let Some(after_colon) = rest.strip_prefix(':') {
            let val_str = after_colon
                .trim_start()
                .trim_start_matches('"')
                .chars()
                .take_while(|c| c.is_ascii_alphabetic())
                .collect::<String>()
                .to_uppercase();

            let cmd_id = match val_str.as_str() {
                "ON" => Some(0x01u8),
                "OFF" => Some(0x00u8),
                "TOGGLE" => Some(0x02u8),
                _ => None,
            };
            if let Some(c) = cmd_id {
                let seq = next_zcl_seq();
                log_ts!("[DIMMER 0x{:04X}] EP={} -> OnOff={}", node_id, ep, val_str);
                host.send_zcl_unicast(node_id, ep, 0x0006, &[0x01, seq, c]);
                let seq_r = next_zcl_seq();
                host.send_zcl_unicast(node_id, ep, 0x0006, &[0x00, seq_r, 0x00, 0x00]);
                handled = true;
            }
        }
    }

    handled
}

pub fn handle_dimmer_cluster(ctx: &crate::devices::ZclPacketCtx<'_>) {
    let data = ctx.zcl_data;
    if data.len() < 3 {
        return;
    }

    let fctrl = data[0];
    let cmd = data[2];

    // События поворотного диммера / кнопки Tuya TS004F (Cluster-specific: fctrl & 0x03 == 0x01)
    if (fctrl & 0x03) == 0x01 && data.len() >= 4 {
        let param = data[3];
        let action = match (cmd, param) {
            (0xFC, 0x00) => Some("rotate_right"),
            (0xFC, 0x01) => Some("rotate_left"),
            (0xFD, 0x00) => Some("single"),
            (0xFD, 0x01) => Some("double"),
            (0xFD, 0x02) => Some("hold"),
            _ => None,
        };
        if let Some(act) = action {
            log_ts!(
                "🎛️ [КНОПКА 0x{:04X} ({})] Действие: {}",
                ctx.sender,
                ctx.dev_topic_prefix,
                act
            );
            let _ = ctx.mqtt_tx.send((
                format!("zigbee/{}/action", ctx.dev_topic_prefix),
                act.to_string(),
            ));
            return;
        }
    }

    let cmd = data[2];
    // 0x0A = Report Attributes, 0x01 = Read Attributes Response
    if cmd != 0x0A && cmd != 0x01 {
        return;
    }

    let mut pos = 3;
    while pos + 3 <= data.len() {
        let attr_id = u16::from_le_bytes([data[pos], data[pos + 1]]);
        pos += 2;

        if cmd == 0x01 {
            let status = data[pos];
            pos += 1;
            if status != 0x00 || pos >= data.len() {
                break;
            }
        }

        let data_type = data[pos];
        pos += 1;

        match (ctx.cluster_id, attr_id, data_type) {
            // Cluster 0x0006, Attr 0x0000 (OnOff, Bool = 0x10)
            (0x0006, 0x0000, 0x10) if pos < data.len() => {
                let on = data[pos] != 0;
                pos += 1;
                let state_str = if on { "ON" } else { "OFF" };
                let json = format!(r#"{{"endpoint":{},"state":"{}"}}"#, ctx.src_ep, state_str);
                log_ts!(
                    "[DIMMER 0x{:04X}] EP={} Report -> {}",
                    ctx.sender,
                    ctx.src_ep,
                    json
                );
                let _ = ctx
                    .mqtt_tx
                    .send((format!("zigbee/{}", ctx.dev_topic_prefix), json));
            }
            // Cluster 0x0008, Attr 0x0000 (CurrentLevel, Uint8 = 0x20)
            (0x0008, 0x0000, 0x20) if pos < data.len() => {
                let level = data[pos];
                pos += 1;
                let pct = ((level as u32) * 100 + 127) / 254;
                let json = format!(
                    r#"{{"endpoint":{},"brightness":{},"brightness_pct":{}}}"#,
                    ctx.src_ep, level, pct
                );
                log_ts!(
                    "[DIMMER 0x{:04X}] EP={} Report -> {}",
                    ctx.sender,
                    ctx.src_ep,
                    json
                );
                let _ = ctx
                    .mqtt_tx
                    .send((format!("zigbee/{}", ctx.dev_topic_prefix), json));
            }
            _ => break,
        }
    }
}
