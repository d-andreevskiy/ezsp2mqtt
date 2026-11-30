use crate::devices::ZclPacketCtx;
use crate::log_ts;

pub fn handle_tuya_cluster(ctx: &ZclPacketCtx<'_>) {
    log_ts!(
        "[TUYA 0xEF00] От 0x{:04X} ({}): {:02X?}",
        ctx.sender, ctx.dev_topic_prefix, ctx.zcl_data
    );

    if ctx.zcl_data.len() >= 10 {
        let cmd = ctx.zcl_data.get(2).copied().unwrap_or(0);
        if cmd == 0x01 || cmd == 0x02 {
            let dp_id = ctx.zcl_data.get(5).copied().unwrap_or(0);
            let dp_val = ctx.zcl_data.get(9).copied().unwrap_or(0);
            if dp_id == 1 {
                let smoke = dp_val == 0;
                log_ts!(
                    "🔥 [ДАТЧИК ДЫМА 0x{:04X} ({})] {}",
                    ctx.sender,
                    ctx.dev_topic_prefix,
                    if smoke { "ТРЕВОГА ДЫМА!" } else { "норма" }
                );
                let _ = ctx.mqtt_tx.send((
                    format!("zigbee/{}/smoke", ctx.dev_topic_prefix),
                    if smoke { "true".to_string() } else { "false".to_string() },
                ));
            }
        }
    }
}
