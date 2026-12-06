use crate::devices::{next_zcl_seq, ZclPacketCtx};
use crate::ezsp::EzspHost;
use crate::log_ts;

pub fn handle_mqtt_command(host: &mut EzspHost, node_id: u16, upper_payload: &str) -> bool {
    if upper_payload.contains("GET") || upper_payload.contains("MEASURE") {
        let seq = next_zcl_seq();
        log_ts!("[PLUG 0x{:04X}] Запрашиваем V / A / W (Cluster 0x0B04)", node_id);
        host.send_zcl_unicast(
            node_id,
            1,
            0x0B04,
            &[0x00, seq, 0x00, 0x05, 0x05, 0x08, 0x05, 0x0B, 0x05],
        );
        return true;
    }
    false
}


pub fn handle_electrical_cluster(ctx: &ZclPacketCtx<'_>) {
    if ctx.zcl_data.len() < 4 { return; }
    let fctrl = ctx.zcl_data.first().copied().unwrap_or(0);
    let hdr_len = if (fctrl & 0x04) != 0 { 5 } else { 3 };
    let cmd = ctx.zcl_data.get(hdr_len - 1).copied().unwrap_or(0);

    if cmd == 0x01 || cmd == 0x0A {
        let mut pos = hdr_len;
        let mut voltage = None;
        let mut current_ma = None;
        let mut power_w = None;

        while pos + 3 <= ctx.zcl_data.len() {
            let attr_id = u16::from_le_bytes([
                ctx.zcl_data.get(pos).copied().unwrap_or(0),
                ctx.zcl_data.get(pos + 1).copied().unwrap_or(0),
            ]);
            pos += 2;

            if cmd == 0x01 {
                let status = ctx.zcl_data.get(pos).copied().unwrap_or(0xFF);
                pos += 1;
                if status != 0x00 { continue; }
            }

            let Some(&dtype) = ctx.zcl_data.get(pos) else { break };
            pos += 1;

            if (dtype == 0x21 || dtype == 0x29) && pos + 2 <= ctx.zcl_data.len() {
                let raw = u16::from_le_bytes([
                    ctx.zcl_data.get(pos).copied().unwrap_or(0),
                    ctx.zcl_data.get(pos + 1).copied().unwrap_or(0),
                ]);
                pos += 2;
                match attr_id {
                    0x0505 => voltage = Some(raw),
                    0x0508 => current_ma = Some(raw),
                    0x050B => power_w = Some(raw as i16),
                    _ => {}
                }
            } else {
                break;
            }
        }

        if voltage.is_some() || current_ma.is_some() || power_w.is_some() {
            let v = voltage.unwrap_or(0);
            let a = current_ma.unwrap_or(0) as f32 / 1000.0;
            let w = power_w.unwrap_or(0);
            log_ts!(
                "⚡ [РОЗЕТКА 0x{:04X} ({})] Напряжение: {} В | Ток: {:.3} А | Мощность: {} Вт",
                ctx.sender, ctx.dev_topic_prefix, v, a, w
            );
            let _ = ctx.mqtt_tx.send((
                format!("zigbee/{}/power", ctx.dev_topic_prefix),
                format!(r#"{{"voltage":{},"current":{:.3},"power":{}}}"#, v, a, w),
            ));
        }
    }
}
