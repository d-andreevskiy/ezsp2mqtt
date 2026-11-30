use super::EzspHost;
use crate::log_ts;

const FORCED_CHANNEL: u8 = 12;

pub const ZIGBEE_ALLIANCE_09_KEY: [u8; 16] = [
    0x5A, 0x69, 0x67, 0x42, 0x65, 0x65, 0x41, 0x6C, 0x6C, 0x69, 0x61, 0x6E, 0x63, 0x65, 0x30, 0x39,
];

impl EzspHost {
    pub fn configure_stack(&mut self) {
        let configs = [
            (0x0C, 2u16, "STACK_PROFILE"),
            (0x0D, 5u16, "SECURITY_LEVEL"),
            (0x03, 16u16, "NEIGHBOR_TABLE_SIZE"),
            (0x05, 16u16, "ADDRESS_TABLE_SIZE"),
            (0x11, 32u16, "MAX_END_DEVICE_CHILDREN"),
            (0x1E, 12u16, "KEY_TABLE_SIZE"),
            (0x2D, 1u16, "SUPPORTED_NETWORKS"),
            (0x32, 8u16, "END_DEVICE_POLL_TIMEOUT"),
            (0x33, 8u16, "END_DEVICE_POLL_TIMEOUT_V8"),
            (0x34, 6u16, "END_DEVICE_POLL_TIMEOUT_SHIFT"),
            (0x30, 0xFFD8u16, "APPLICATION_ZDO_FLAGS"),
            (0x36, 180u16, "TRANSIENT_KEY_TIMEOUT_S"),
            (0x01, 253u16, "PACKET_BUFFER_COUNT"),
        ];

        for (id, val, name) in configs {
            let mut p = vec![id];
            p.extend_from_slice(&val.to_le_bytes());
            if let Some(d) = self.send_ezsp(0x0053, &p) {
                let st = d.first().copied().unwrap_or(0xFF);
                log_ts!(
                    "[CFG] {:<30} 0x{:02X} {}",
                    name,
                    st,
                    if st == 0 { "OK" } else { "FAIL" }
                );
            }
        }

        if let Some(d) = self.send_ezsp(0x0058, &[0x04, 0x01, 0x03]) {
            log_ts!(
                "[VAL] KEEP_ALIVE_SUPPORT_ALL: 0x{:02X}",
                d.first().copied().unwrap_or(0xFF)
            );
        }

        let _ = self.send_ezsp(0x0055, &[0x05, 0x51]);
    }

    pub fn register_endpoint_1(&mut self) {
        let in_clusters: [u16; 8] = [
            0x0000, 0x0003, 0x0006, 0x0008, 0x000A, 0x0019, 0x0300, 0xEF00,
        ];
        let out_clusters: [u16; 12] = [
            0x0000, 0x0001, 0x0003, 0x0004, 0x0005, 0x0006, 0x0008, 0x0019, 0x0020, 0x0300, 0x0500,
            0xEF00,
        ];

        let mut params = Vec::new();
        params.push(0x01);
        params.extend_from_slice(&0x0104u16.to_le_bytes());
        params.extend_from_slice(&0x0007u16.to_le_bytes());
        params.push(0x01);
        params.push(in_clusters.len() as u8);
        params.push(out_clusters.len() as u8);

        for c in &in_clusters {
            params.extend_from_slice(&c.to_le_bytes());
        }
        for c in &out_clusters {
            params.extend_from_slice(&c.to_le_bytes());
        }

        if let Some(data) = self.send_ezsp(0x0002, &params) {
            log_ts!(
                "[EZSP] addEndpoint(1): 0x{:02X}",
                data.first().copied().unwrap_or(0xFF)
            );
        }

        let mut gp = Vec::new();
        gp.push(0xF2);
        gp.extend_from_slice(&0xA1E0u16.to_le_bytes());
        gp.extend_from_slice(&0x0061u16.to_le_bytes());
        gp.push(0x01);
        gp.push(0x00);
        gp.push(0x01);
        gp.extend_from_slice(&0x0021u16.to_le_bytes());

        if let Some(data) = self.send_ezsp(0x0002, &gp) {
            log_ts!(
                "[EZSP] addEndpoint(242 GreenPower): 0x{:02X}",
                data.first().copied().unwrap_or(0xFF)
            );
        }
    }

    fn set_initial_security(&mut self) {
        let mut sec = Vec::with_capacity(43);
        sec.extend_from_slice(&0x3904u16.to_le_bytes());
        sec.extend_from_slice(&ZIGBEE_ALLIANCE_09_KEY);
        sec.extend_from_slice(&[0u8; 16]);
        sec.push(0x00);
        sec.extend_from_slice(&[0u8; 8]);

        if let Some(data) = self.send_ezsp(0x0068, &sec) {
            log_ts!(
                "[EZSP] setInitialSecurityState(0x3904): 0x{:02X}",
                data.first().copied().unwrap_or(0xFF)
            );
        }
        if let Some(data) = self.send_ezsp(0x006F, &0x0030u16.to_le_bytes()) {
            log_ts!(
                "[EZSP] setExtendedSecurityBitmask(0x0030): 0x{:02X}",
                data.first().copied().unwrap_or(0xFF)
            );
        }
    }

    pub fn init_or_form_network(&mut self) {
        if let Some(d) = self.send_ezsp(0x0017, &[0x00, 0x00]) {
            let st = d.first().copied().unwrap_or(0xFF);
            log_ts!("[EZSP] networkInit (из NVRAM): 0x{:02X}", st);
            if st == 0x00 {
                let _ = self.send_ezsp(0x0055, &[0x00, 0x03]);
                let _ = self.send_ezsp(0x0055, &[0x07, 0x01]);
                let _ = self.send_ezsp(0x0055, &[0x08, 0x00]);
                return;
            }
        }

        log_ts!("[EZSP] NVRAM пуст, формируем сеть Zigbee 3.0...");
        let _ = self.send_ezsp(0x0055, &[0x00, 0x03]);
        let _ = self.send_ezsp(0x0055, &[0x07, 0x01]);
        let _ = self.send_ezsp(0x0055, &[0x08, 0x00]);

        self.set_initial_security();

        let mut net = Vec::new();
        net.extend_from_slice(&[0xDE, 0xAD, 0xBE, 0xEF, 0x11, 0x22, 0x33, 0x44]);
        net.extend_from_slice(&0x3B89u16.to_le_bytes());
        net.push(20);
        net.push(FORCED_CHANNEL);
        net.push(0x00);
        net.extend_from_slice(&0x0000u16.to_le_bytes());
        net.push(0x00);
        net.extend_from_slice(&0x07FFF800u32.to_le_bytes());

        if let Some(d) = self.send_ezsp(0x001E, &net) {
            log_ts!(
                "[EZSP] formNetwork: 0x{:02X}",
                d.first().copied().unwrap_or(0xFF)
            );
        }
    }
}
