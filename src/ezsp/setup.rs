use super::EzspHost;
use crate::log_ts;
use crate::utils::format_eui64_hex;

const FORCED_CHANNEL: u8 = 12;

pub const ZIGBEE_ALLIANCE_09_KEY: [u8; 16] = [
    0x5A, 0x69, 0x67, 0x42, 0x65, 0x65, 0x41, 0x6C, 0x6C, 0x69, 0x61, 0x6E, 0x63, 0x65, 0x30, 0x39,
];

impl EzspHost {
    pub fn configure_stack(&mut self) {
        // let configs = [
        //     (0x0C, 2u16, "STACK_PROFILE"),
        //     (0x0D, 5u16, "SECURITY_LEVEL"),
        //     (0x03, 16u16, "NEIGHBOR_TABLE_SIZE"),
        //     (0x05, 16u16, "ADDRESS_TABLE_SIZE"),
        //     (0x11, 32u16, "MAX_END_DEVICE_CHILDREN"),
        //     (0x1E, 12u16, "KEY_TABLE_SIZE"),
        //     (0x2D, 1u16, "SUPPORTED_NETWORKS"),
        //     (0x32, 8u16, "END_DEVICE_POLL_TIMEOUT"),
        //     (0x33, 8u16, "END_DEVICE_POLL_TIMEOUT_V8"),
        //     (0x34, 6u16, "END_DEVICE_POLL_TIMEOUT_SHIFT"),
        //     (0x30, 0xFFD8u16, "APPLICATION_ZDO_FLAGS"),
        //     (0x36, 180u16, "TRANSIENT_KEY_TIMEOUT_S"),
        //     (0x01, 253u16, "PACKET_BUFFER_COUNT"),
        // ];

        let configs = [
            (0x01, 160u16, "PACKET_BUFFER_COUNT"),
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

    pub fn load_transient_tclk(&mut self) {
        let mut tlk = Vec::with_capacity(24);
        tlk.extend_from_slice(&[0xFF; 8]);
        tlk.extend_from_slice(&ZIGBEE_ALLIANCE_09_KEY);
        if let Some(d) = self.send_ezsp(0x00AF, &tlk) {
            log_ts!(
                "[EZSP] addTransientLinkKey(ZigBeeAlliance09): 0x{:02X}",
                d.first().copied().unwrap_or(0xFF)
            );
        }
    }
    fn set_initial_security(&mut self) {
        let mut nwk_key = [0u8; 16];
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0x123456789ABCDEF0);
        for (i, b) in nwk_key.iter_mut().enumerate() {
            *b = ((nanos >> ((i % 16) * 8)) as u8) ^ (0xA5u8.wrapping_add(i as u8 * 17));
        }

        // 0x1B04 = HAVE_PRECONFIGURED_KEY (0x0100) | HAVE_NETWORK_KEY (0x0200)
        //        | TRUST_CENTER_GLOBAL_LINK_KEY (0x0004) | REQUIRE_ENCRYPTED_KEY (0x0800)
        //        | NO_FRAME_COUNTER_RESET (0x1000)
        let mut sec = Vec::with_capacity(43);
        sec.extend_from_slice(&0x1B04u16.to_le_bytes());
        sec.extend_from_slice(&ZIGBEE_ALLIANCE_09_KEY);
        sec.extend_from_slice(&nwk_key);
        sec.push(0x01);
        sec.extend_from_slice(&[0u8; 8]);

        if let Some(data) = self.send_ezsp(0x0068, &sec) {
            log_ts!(
                "[EZSP] setInitialSecurityState(0x1B04): 0x{:02X}",
                data.first().copied().unwrap_or(0xFF)
            );
        }
        if let Some(data) = self.send_ezsp(0x006F, &0x0030u16.to_le_bytes()) {
            log_ts!(
                "[EZSP] setExtendedSecurityBitmask(0x0030): 0x{:02X}",
                data.first().copied().unwrap_or(0xFF)
            );
        }
        self.load_transient_tclk();
    }

    pub fn form_clean_network(&mut self) {
        log_ts!("[EZSP] Формируем новую чистую сеть Zigbee 3.0...");
        let _ = self.send_ezsp(0x0055, &[0x00, 0x03]);
        let _ = self.send_ezsp(0x0055, &[0x01, 0x02]);
        let _ = self.send_ezsp(0x0055, &[0x07, 0x01]);
        let _ = self.send_ezsp(0x0055, &[0x08, 0x00]);

        self.set_initial_security();

        let mut net = Vec::new();
        net.extend_from_slice(&[0xDE, 0xAD, 0xBE, 0xEF, 0x11, 0x22, 0x33, 0x44]);
        net.extend_from_slice(&0x3B89u16.to_le_bytes());
        net.push(4);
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

    pub fn init_or_form_network(&mut self) {
        if let Some(d) = self.send_ezsp(0x0017, &[0x00, 0x00]) {
            let st = d.first().copied().unwrap_or(0xFF);
            log_ts!("[EZSP] networkInit (из NVRAM): 0x{:02X}", st);
            if st == 0x00 {
                let _ = self.send_ezsp(0x0055, &[0x00, 0x03]); // ALLOW_JOINS | ALLOW_UNSECURED_REJOINS
                let _ = self.send_ezsp(0x0055, &[0x01, 0x02]); // DENY_TC_KEY_REQUESTS (т.к. в прошивке NCP 0 слотов KEY_TABLE)
                let _ = self.send_ezsp(0x0055, &[0x07, 0x01]);
                let _ = self.send_ezsp(0x0055, &[0x08, 0x00]);
                if let Some(ext) = self.send_ezsp(0x006F, &0x0030u16.to_le_bytes()) {
                    log_ts!(
                        "[EZSP] setExtendedSecurityBitmask(0x0030): 0x{:02X}",
                        ext.first().copied().unwrap_or(0xFF)
                    );
                }
                self.load_transient_tclk();

                if let Some(d) = self.send_ezsp(0x002C, &[4i8 as u8]) {
                    log_ts!(
                        "[EZSP] setRadioPower(+4 dBm): 0x{:02X}",
                        d.first().copied().unwrap_or(0xFF)
                    );
                }
                return;
            }
        }

        log_ts!("[EZSP] NVRAM пуст, формируем сеть Zigbee 3.0...");
        let _ = self.send_ezsp(0x0055, &[0x00, 0x03]);
        let _ = self.send_ezsp(0x0055, &[0x01, 0x02]);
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

    pub fn sync_devices_from_ncp(&mut self) {
        log_ts!("[NCP] Читаем список привязанных устройств из NVRAM модема...");
        crate::devices::clear_mesh_links();

        for (mac, nwk) in crate::quirks::get_all_known_nwk() {
            self.nodes_by_eui.insert(mac, nwk);
            self.eui_by_node.insert(nwk, mac);
        }

        // 0. Широковещательная перекличка всех включённых роутеров (лампы, розетки)
        self.send_zdo_broadcast(0x0031, &[0x01, 0x00]);
        std::thread::sleep(std::time::Duration::from_millis(150));

        // 1. Читаем таблицу соседей координатора: EZSP 0x0079 getNeighbor(index)
        for n_idx in 0..16u8 {
            if let Some(d) = self.send_ezsp(0x0079, &[n_idx]) {
                if d.first().copied() == Some(0x00) && d.len() >= 15 {
                    let node_id = u16::from_le_bytes([d[1], d[2]]);
                    let lqi = d[3];
                    let mut mac = [0u8; 8];
                    mac.copy_from_slice(&d[7..15]);
                    if mac != [0u8; 8] && node_id != 0xFFFF {
                        self.nodes_by_eui.insert(mac, node_id);
                        self.eui_by_node.insert(node_id, mac);
                        crate::devices::add_mesh_link(0x0000, node_id, mac, 1, 2, lqi);
                        log_ts!(
                            "   └─ [Router {:02}] MAC={} | NodeID=0x{:04X} | LQI={}",
                            n_idx,
                            format_eui64_hex(&mac),
                            node_id,
                            lqi
                        );
                    }
                }
            }
        }

        // Опрашиваем таблицы соседей у каждого найденного роутера (2-й прыжок mesh-сети)
        let routers: Vec<u16> = self.eui_by_node.keys().copied().collect();
        for r_id in routers {
            self.send_zdo_request(r_id, 0x0031, &[0x01, 0x00]);
        }
        std::thread::sleep(std::time::Duration::from_millis(200));

        // 2. Читаем таблицу дочерних спящих устройств: EZSP 0x004A getChildData(index)
        for c_idx in 0..32u8 {
            if let Some(d) = self.send_ezsp(0x004A, &[c_idx]) {
                if d.first().copied() == Some(0x00) && d.len() >= 12 {
                    let mut mac = [0u8; 8];
                    mac.copy_from_slice(&d[1..9]);
                    let node_id = u16::from_le_bytes([d[10], d[11]]);

                    if mac != [0u8; 8] && node_id != 0xFFFF {
                        self.nodes_by_eui.insert(mac, node_id);
                        self.eui_by_node.insert(node_id, mac);
                        crate::devices::add_mesh_link(0x0000, node_id, mac, 2, 1, 255);
                        log_ts!(
                            "   └─ [Child {:02}] MAC={} | NodeID=0x{:04X}",
                            c_idx,
                            format_eui64_hex(&mac),
                            node_id
                        );
                    }
                }
            }
        }

        // Вычитываем пришедшие ответы 0x8031 из буфера UART до отрисовки дерева
        for _ in 0..10 {
            let _ = self.send_ezsp(0x0005, &[]);
        }

        // 3. Опрашиваем текущий статус (OnOff и Brightness) у всех сетевых роутеров (220В)
        let router_nodes: Vec<u16> = self
            .eui_by_node
            .keys()
            .copied()
            .filter(|&id| id != 0x0000 && id != 0xFFFF)
            .collect();

        for node_id in router_nodes {
            // Пропускаем спящие батарейные устройства (они не в таблице соседей роутеров)
            if let Some(&mac) = self.eui_by_node.get(&node_id) {
                let mac_hex = format_eui64_hex(&mac);
                let (_, _, dev_type, forced_eps) = crate::quirks::resolve_device(&mac_hex, false);
                if dev_type == "sensor" || dev_type == "button" {
                    continue;
                }
                let eps = forced_eps.unwrap_or_else(|| {
                    self.eps_by_node
                        .get(&node_id)
                        .cloned()
                        .unwrap_or_else(|| vec![1])
                });
                for ep in eps {
                    self.send_zcl_unicast(node_id, ep, 0x0006, &[0x00, 0x10, 0x00, 0x00]);
                    std::thread::sleep(std::time::Duration::from_millis(25));
                    self.send_zcl_unicast(node_id, ep, 0x0008, &[0x00, 0x11, 0x00, 0x00]);
                    std::thread::sleep(std::time::Duration::from_millis(25));
                }
            }
        }

        log_ts!(
            "[NCP] Загружено устройств из модема: {} (активных NodeID: {})",
            self.nodes_by_eui.len(),
            self.eui_by_node.len()
        );
    }
}
