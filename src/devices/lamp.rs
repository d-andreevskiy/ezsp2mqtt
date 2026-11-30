use crate::devices::next_zcl_seq;
use crate::ezsp::EzspHost;
use crate::log_ts;

pub fn handle_mqtt_command(host: &mut EzspHost, node_id: u16, payload: &str) {
    // 1. Яркость (Cluster 0x0008 Level Control, 0..254)
    if let Some(idx) = payload.find("\"brightness\"") {
        let num_str: String = payload[idx + 12..]
            .chars()
            .skip_while(|c| !c.is_ascii_digit())
            .take_while(|c| c.is_ascii_digit())
            .collect();
        if let Ok(lvl) = num_str.parse::<u8>() {
            let seq = next_zcl_seq();
            log_ts!("[LAMP 0x{:04X}] Яркость: {}", node_id, lvl);
            host.send_zcl_unicast(node_id, 1, 0x0008, &[0x01, seq, 0x04, lvl, 0x0A, 0x00]);
        }
    }

    // 2. Цветовая температура (Cluster 0x0300 Color Control, 153..454 миред)
    if let Some(idx) = payload.find("\"color_temp\"") {
        let num_str: String = payload[idx + 12..]
            .chars()
            .skip_while(|c| !c.is_ascii_digit())
            .take_while(|c| c.is_ascii_digit())
            .collect();
        if let Ok(temp) = num_str.parse::<u16>() {
            let clamped = temp.clamp(153, 454);
            let [t_lo, t_hi] = clamped.to_le_bytes();
            let seq = next_zcl_seq();
            log_ts!("[LAMP 0x{:04X}] Цветовая температура: {} миред", node_id, clamped);
            host.send_zcl_unicast(node_id, 1, 0x0300, &[0x01, seq, 0x0A, t_lo, t_hi, 0x0A, 0x00]);
        }
    }
}
