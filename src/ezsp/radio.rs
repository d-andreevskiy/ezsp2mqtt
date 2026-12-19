use super::setup::ZIGBEE_ALLIANCE_09_KEY;
use super::EzspHost;
use crate::log_ts;

//const ZIGBEE_TEST_KEY: [u8; 16] = [
//    0xD0, 0xD1, 0xD2, 0xD3, 0xD4, 0xD5, 0xD6, 0xD7, 0xD8, 0xD9, 0xDA, 0xDB, 0xDC, 0xDD, 0xDE, 0xDF,
//];

impl EzspHost {
    pub fn open_permit_join(&mut self, seconds: u8) {
        let _ = self.send_ezsp(0x0055, &[0x00, 0x03]);
        self.load_transient_tclk();

        if seconds > 0 {
            let mut tlk1 = Vec::with_capacity(24);
            tlk1.extend_from_slice(&[0xFF; 8]);
            tlk1.extend_from_slice(&ZIGBEE_ALLIANCE_09_KEY);
            let _ = self.send_ezsp(0x00AF, &tlk1);

            // let mut tlk2 = Vec::with_capacity(24);
            // tlk2.extend_from_slice(&[0xFF; 8]);
            // tlk2.extend_from_slice(&ZIGBEE_TEST_KEY);
            // let _ = self.send_ezsp(0x00AF, &tlk2);
        }

        if let Some(data) = self.send_ezsp(0x0022, &[seconds]) {
            log_ts!(
                "[EZSP] Local permitJoining ({}s): 0x{:02X}",
                seconds,
                data.first().copied().unwrap_or(0xFF)
            );
        }

        let mut bcast = Vec::new();
        bcast.extend_from_slice(&0xFFFCu16.to_le_bytes());
        bcast.extend_from_slice(&0x0000u16.to_le_bytes());
        bcast.extend_from_slice(&0x0036u16.to_le_bytes());
        bcast.extend_from_slice(&[
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x01, 3, 0x01, seconds, 0x01,
        ]);
        let _ = self.send_ezsp(0x0036, &bcast);
    }

    pub fn send_zdo_request(&mut self, node_id: u16, cluster_id: u16, zdo_payload: &[u8]) {
        let mut params = Vec::with_capacity(22 + zdo_payload.len());
        params.push(0x00);
        params.extend_from_slice(&node_id.to_le_bytes());
        params.extend_from_slice(&0x0000u16.to_le_bytes());
        params.extend_from_slice(&cluster_id.to_le_bytes());
        params.push(0x00);
        params.push(0x00);
        params.extend_from_slice(&0x0140u16.to_le_bytes());
        params.extend_from_slice(&0x0000u16.to_le_bytes());
        params.push(0x00);
        params.push(0x01);
        params.push(zdo_payload.len() as u8);
        params.extend_from_slice(zdo_payload);

        let _ = self.send_ezsp(0x0034, &params);
    }

    pub fn send_zcl_unicast(
        &mut self,
        node_id: u16,
        dst_ep: u8,
        cluster_id: u16,
        zcl_payload: &[u8],
    ) {
        let mut params = Vec::with_capacity(22 + zcl_payload.len());
        params.push(0x00);
        params.extend_from_slice(&node_id.to_le_bytes());
        params.extend_from_slice(&0x0104u16.to_le_bytes());
        params.extend_from_slice(&cluster_id.to_le_bytes());
        params.push(0x01);
        params.push(dst_ep);
        params.extend_from_slice(&0x0040u16.to_le_bytes());
        params.extend_from_slice(&0x0000u16.to_le_bytes());
        params.push(0x00);
        params.push(0x01);
        params.push(zcl_payload.len() as u8);
        params.extend_from_slice(zcl_payload);

        let _ = self.send_ezsp(0x0034, &params);
    }

    pub fn send_zdo_broadcast(&mut self, cluster_id: u16, zdo_payload: &[u8]) {
        let mut bcast = Vec::with_capacity(14 + zdo_payload.len());
        bcast.extend_from_slice(&0xFFFDu16.to_le_bytes()); // Все включённые устройства (RxOnWhenIdle)
        bcast.extend_from_slice(&0x0000u16.to_le_bytes());
        bcast.extend_from_slice(&cluster_id.to_le_bytes());
        bcast.push(0x00);
        bcast.push(0x00);
        bcast.extend_from_slice(&0x0140u16.to_le_bytes());
        bcast.extend_from_slice(&0x0000u16.to_le_bytes());
        bcast.push(0x00);
        bcast.push(0x01);
        bcast.push(zdo_payload.len() as u8);
        bcast.extend_from_slice(zdo_payload);

        let _ = self.send_ezsp(0x0036, &bcast);
    }
}
