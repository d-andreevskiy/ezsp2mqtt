pub mod callbacks;
pub mod radio;
pub mod setup;

use crate::ash::{ash_randomize, decode_ash_frame, stuff_and_frame};
use crate::devices::{self, DiscoveryTask};
use crate::log_ts;
use crate::mqtt::MqttCommand;
use crate::utils::{gpio_set, is_ash_debug};
use serialport::{DataBits, FlowControl, Parity, StopBits};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::mpsc::Sender;
use std::thread;
use std::time::{Duration, Instant};

const ZIGBEE_PORT: &str = "/dev/ttyUSB1";
const ZIGBEE_BAUD: u32 = 115200;
const ZIGBEE_RESET_GPIO: u32 = 80;
const ZIGBEE_POWER_GPIO: u32 = 101;

fn reset_zigbee() {
    gpio_set(ZIGBEE_POWER_GPIO, 1);
    gpio_set(ZIGBEE_RESET_GPIO, 0);
    thread::sleep(Duration::from_millis(100));
    gpio_set(ZIGBEE_RESET_GPIO, 1);
    thread::sleep(Duration::from_millis(800));
}

pub fn parse_ezsp_v8_frame(payload: &[u8]) -> Option<(u16, &[u8])> {
    if payload.len() >= 5 && payload.get(2) == Some(&0x01) {
        let fid = u16::from_le_bytes([
            payload.get(3).copied().unwrap_or(0),
            payload.get(4).copied().unwrap_or(0),
        ]);
        Some((fid, payload.get(5..).unwrap_or(&[])))
    } else if payload.len() >= 3 {
        Some((
            payload.get(2).copied().unwrap_or(0) as u16,
            payload.get(3..).unwrap_or(&[]),
        ))
    } else {
        None
    }
}

#[derive(Clone, Debug)]
pub struct PendingBind {
    pub src_mac: [u8; 8],
    pub src_ep: u8,
    pub cluster_id: u16,
    pub dst_mac: [u8; 8],
    pub dst_ep: u8,
    pub bind: bool,
    pub last_sent: Option<std::time::Instant>,
}

pub struct EzspHost {
    port: Box<dyn serialport::SerialPort>,
    frm_num: u8,
    ack_num: u8,
    ezsp_seq: u8,
    pub coord_eui64: [u8; 8],
    pub pending_zdo: Vec<DiscoveryTask>,
    pub pending_binds: Vec<PendingBind>,
    pub pending_read_binds: std::collections::HashSet<u16>,
    pub nodes_by_eui: HashMap<[u8; 8], u16>,
    pub eui_by_node: HashMap<u16, [u8; 8]>,
    pub eps_by_node: HashMap<u16, Vec<u8>>,
    pub mqtt_tx: Sender<(String, String)>,
}

impl EzspHost {
    pub fn new(mqtt_tx: Sender<(String, String)>) -> Self {
        reset_zigbee();
        let mut port = serialport::new(ZIGBEE_PORT, ZIGBEE_BAUD)
            .data_bits(DataBits::Eight)
            .parity(Parity::None)
            .stop_bits(StopBits::One)
            .flow_control(FlowControl::Software)
            .timeout(Duration::from_millis(20))
            .open()
            .expect("Не удалось открыть /dev/ttyUSB1");

        let _ = port.clear(serialport::ClearBuffer::All);
        port.write_all(&[0x1A, 0xC0, 0x38, 0xBC, 0x7E]).unwrap();
        port.flush().unwrap();

        let mut host = Self {
            port,
            frm_num: 0,
            ack_num: 0,
            ezsp_seq: 0,
            coord_eui64: [0u8; 8],
            pending_zdo: Vec::new(),
            pending_binds: Vec::new(),
            pending_read_binds: std::collections::HashSet::new(),
            nodes_by_eui: HashMap::new(),
            eui_by_node: HashMap::new(),
            eps_by_node: HashMap::new(),
            mqtt_tx,
        };

        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(2) {
            if let Some((ctrl, _)) = host.read_frame(200) {
                if ctrl == 0xC1 {
                    log_ts!("[ASHv2] Получен RSTACK, канал готов!");
                    break;
                }
            }
        }
        host
    }

    fn send_ack(&mut self) {
        let ctrl = 0x80 | (self.ack_num & 0x07);
        let frame = stuff_and_frame(std::slice::from_ref(&ctrl));
        let _ = self.port.write_all(&frame);
        let _ = self.port.flush();
    }

    pub fn read_frame(&mut self, timeout_ms: u64) -> Option<(u8, Vec<u8>)> {
        let start = Instant::now();
        let mut raw = Vec::new();
        let mut byte = [0u8; 1];

        while start.elapsed() < Duration::from_millis(timeout_ms) {
            if let Ok(1) = self.port.read(&mut byte) {
                let b = byte.first().copied().unwrap_or(0);
                if b == 0x1A {
                    raw.clear();
                    continue;
                }
                raw.push(b);
                if raw.len() > 256 {
                    raw.clear();
                    continue;
                }
                if b == 0x7E && raw.len() > 2 {
                    if let Some((ctrl, payload)) = decode_ash_frame(&raw) {
                        if (ctrl & 0x80) == 0 {
                            let rx_frm = (ctrl >> 4) & 0x07;
                            self.ack_num = (rx_frm + 1) & 0x07;
                            self.send_ack();

                            if let Some((fid, _)) = parse_ezsp_v8_frame(&payload) {
                                if fid != 0x0005 && is_ash_debug() {
                                    log_ts!(
                                        "[ASH IN] ctrl=0x{:02X} fid=0x{:04X} payload={:02X?}",
                                        ctrl,
                                        fid,
                                        payload
                                    );
                                }
                            }
                        }
                        return Some((ctrl, payload));
                    }
                    raw.clear();
                }
            }
        }
        None
    }

    pub fn send_ezsp(&mut self, frame_id: u16, params: &[u8]) -> Option<Vec<u8>> {
        let seq = self.ezsp_seq;
        self.ezsp_seq = self.ezsp_seq.wrapping_add(1);

        let mut ezsp_pkt = Vec::with_capacity(5 + params.len());
        ezsp_pkt.push(seq);
        ezsp_pkt.push(0x00);

        if frame_id == 0x0000 {
            ezsp_pkt.push(0x00);
        } else {
            ezsp_pkt.push(0x01);
            ezsp_pkt.extend_from_slice(&frame_id.to_le_bytes());
        }
        ezsp_pkt.extend_from_slice(params);

        ash_randomize(&mut ezsp_pkt);

        let ctrl = ((self.frm_num & 0x07) << 4) | (self.ack_num & 0x07);
        self.frm_num = (self.frm_num + 1) & 0x07;

        let mut ash_raw = vec![ctrl];
        ash_raw.extend_from_slice(&ezsp_pkt);
        let wire = stuff_and_frame(&ash_raw);

        self.port.write_all(&wire).ok()?;
        self.port.flush().ok()?;

        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(1) {
            if let Some((rx_ctrl, payload)) = self.read_frame(50) {
                if (rx_ctrl & 0x80) != 0 {
                    continue;
                }
                let fctrl = payload.get(1).copied().unwrap_or(0);
                if (fctrl & 0x18) != 0 {
                    callbacks::handle_async_callback(
                        &payload,
                        &mut self.pending_zdo,
                        &mut self.nodes_by_eui,
                        &mut self.eui_by_node,
                        &self.mqtt_tx,
                    );
                    continue;
                }
                if payload.first().copied() != Some(seq) {
                    continue;
                }
                let (_, body) = parse_ezsp_v8_frame(&payload)?;
                return Some(body.to_vec());
            }
        }
        None
    }

    pub fn process_pending_zdo(&mut self) {
        let tasks: Vec<DiscoveryTask> = self.pending_zdo.drain(..).collect();
        for task in tasks {
            devices::execute_discovery_task(self, task);
        }
    }

    pub fn handle_mqtt_command(&mut self, cmd: MqttCommand) {
        match cmd {
            MqttCommand::PermitJoin(secs) => {
                log_ts!(
                    "[MQTT CMD] {} сопряжение на {} сек",
                    if secs > 0 {
                        "Открываем"
                    } else {
                        "Закрываем"
                    },
                    secs
                );
                self.open_permit_join(secs);
            }
            MqttCommand::Bind(task) => {
                self.queue_or_send_bind(task);
            }
            MqttCommand::DeviceSet { target, payload } => {
                let clean = target
                    .trim()
                    .trim_start_matches("0x")
                    .trim_start_matches("0X");
                let node_id_opt = if clean.len() <= 4 {
                    u16::from_str_radix(clean, 16).ok()
                } else if clean.len() == 16 {
                    u64::from_str_radix(clean, 16).ok().and_then(|v| {
                        let mut le = v.to_be_bytes();
                        le.reverse();
                        self.nodes_by_eui.get(&le).copied()
                    })
                } else {
                    None
                };

                if let Some(node_id) = node_id_opt {
                    let ep = self.device_ep(node_id);
                    let upper = payload.to_uppercase();
                    let handled =
                        crate::devices::smart_plug::handle_mqtt_command(self, node_id, &upper)
                            || crate::devices::dimmer::handle_mqtt_command(
                                self, node_id, ep, &payload,
                            );

                    if !handled {
                        log_ts!(
                            "[MQTT CMD] Неизвестная команда для 0x{:04X}: {}",
                            node_id,
                            payload
                        );
                    }
                } else {
                    log_ts!("[MQTT CMD] Неизвестный адрес устройства: {}", target);
                }
            }
            MqttCommand::Interview(nwk) => {
                log_ts!(
                    "[INTERVIEW] Принудительный опрос устройства 0x{:04X}...",
                    nwk
                );
                let ep = self.device_ep(nwk);
                self.send_zcl_unicast(nwk, ep, 0x0000, &[0x00, 0x03, 0x04, 0x00, 0x05, 0x00]);
                self.pending_zdo
                    .push(crate::devices::DiscoveryTask::ActiveEp(nwk));
            }
            MqttCommand::ReadBindings(nwk) => {
                self.pending_read_binds.insert(nwk);
                log_ts!(
                    "[ZDO BIND READ] Читаем таблицу привязок у 0x{:04X} (добавлено в очередь пробуждения)...",
                    nwk
                );
                self.read_bind_table(nwk, 0);
            }

            MqttCommand::SyncDevices(list) => {
                let mut added = 0usize;
                for (mac, nwk) in list {
                    if !self.nodes_by_eui.contains_key(&mac) {
                        self.nodes_by_eui.insert(mac, nwk);
                        self.eui_by_node.entry(nwk).or_insert(mac);
                        added += 1;
                    }
                }
                if added > 0 {
                    log_ts!(
                        "[MQTT SYNC] Восстановлено {} устройств из кэша брокера",
                        added
                    );
                }
            }
            MqttCommand::RemoveDevice { mac, nwk } => {
                // self.open_permit_join(0);
                let nwk_clean = nwk.trim().trim_start_matches("0x").trim_start_matches("0X");
                let parsed_nwk = u16::from_str_radix(nwk_clean, 16).ok();
                let parsed_mac = crate::utils::parse_eui64_hex(&mac);

                let target_nwk = parsed_nwk
                    .or_else(|| parsed_mac.and_then(|m| self.nodes_by_eui.get(&m).copied()));
                let target_mac = parsed_mac
                    .or_else(|| target_nwk.and_then(|id| self.eui_by_node.get(&id).copied()));

                if let (Some(node_id), Some(eui)) = (target_nwk, target_mac) {
                    // ZDO Mgmt_Leave_req (Cluster 0x0034): seq(1) + IEEE_addr(8, LE) + flags(1: 0x00 = leave without rejoin)
                    let mut payload = Vec::with_capacity(10);
                    payload.push(0x01);
                    payload.extend_from_slice(&eui);
                    payload.push(0x00);

                    log_ts!(
                        "[LEAVE] Отправляем Mgmt_Leave_req (0x0034) устройству 0x{:04X} ({})",
                        node_id,
                        mac
                    );
                    self.send_zdo_request(node_id, 0x0034, &payload);
                    if let Some(eui) = target_mac {
                        for idx in 0..12u8 {
                            if let Some(resp) = self.send_ezsp(0x0071, &[idx]) {
                                if resp.first() == Some(&0x00)
                                    && resp.len() >= 36
                                    && resp[28..36] == eui
                                {
                                    let _ = self.send_ezsp(0x0076, &[idx]);
                                    log_ts!(
                                        "[KEY] Освободили слот {} таблицы ключей для удалённого устройства",
                                        idx
                                    );
                                }
                            }
                        }
                        if let Some(old_nwk) = self.nodes_by_eui.remove(&eui) {
                            self.eui_by_node.remove(&old_nwk);
                            self.eps_by_node.remove(&old_nwk);
                        }
                    }
                }

                if let Some(eui) = target_mac {
                    if let Some(old_nwk) = self.nodes_by_eui.remove(&eui) {
                        self.eui_by_node.remove(&old_nwk);
                        self.eps_by_node.remove(&old_nwk);
                    }
                }
                if let Some(node_id) = target_nwk {
                    self.eui_by_node.remove(&node_id);
                    self.eps_by_node.remove(&node_id);
                }

                crate::devices::forget_device(target_mac, target_nwk);
                crate::devices::publish_bridge_state(self);
            }
            MqttCommand::FactoryReset {} => {
                log_ts!("[RESET] Выполняем полный сброс NVRAM координатора и кэша устройств...");
                let _ = self.send_ezsp(0x0020, &[]); // leaveNetwork
                let _ = self.send_ezsp(0x00B1, &[]); // clearKeyTable
                std::thread::sleep(std::time::Duration::from_millis(600));

                let all_euis: Vec<[u8; 8]> = self.nodes_by_eui.keys().copied().collect();
                for eui in all_euis {
                    let nwk = self.nodes_by_eui.get(&eui).copied();
                    crate::devices::forget_device(Some(eui), nwk);
                }

                self.nodes_by_eui.clear();
                self.eui_by_node.clear();
                self.eps_by_node.clear();
                self.pending_zdo.clear();
                self.pending_binds.clear();
                self.pending_read_binds.clear();

                let _ = std::fs::remove_file("/etc/zigbee_known.yaml");
                self.form_clean_network();
                crate::devices::publish_bridge_state(self);
            }

        }
    }

    pub fn device_ep(&self, node_id: u16) -> u8 {
        self.eps_by_node
            .get(&node_id)
            .and_then(|v| v.first().copied())
            .unwrap_or(1)
    }

    pub fn add_device_ep(&mut self, node_id: u16, ep: u8) {
        let list = self.eps_by_node.entry(node_id).or_default();
        if !list.contains(&ep) {
            list.push(ep);
            list.sort_unstable();
        }
    }

    /// Прямая привязка (bind = true -> 0x0021) или отвязка (bind = false -> 0x0022) между двумя устройствами
    pub fn bind_devices(
        &mut self,
        src_mac: [u8; 8],
        src_ep: u8,
        cluster_id: u16,
        dst_mac: [u8; 8],
        dst_ep: u8,
        bind: bool,
    ) -> bool {
        let Some(&src_nwk) = self.nodes_by_eui.get(&src_mac) else {
            return false;
        };

        let mut payload = Vec::with_capacity(22);
        payload.push(0x05); // ZDO sequence
        payload.extend_from_slice(&src_mac);
        payload.push(src_ep);
        payload.extend_from_slice(&cluster_id.to_le_bytes());
        payload.push(0x03); // DstAddrMode = 0x03 (64-bit IEEE address)
        payload.extend_from_slice(&dst_mac);
        payload.push(dst_ep);

        let zdo_cmd = if bind { 0x0021 } else { 0x0022 };
        log_ts!(
            "[ZDO {}] 0x{:04X} (EP={}) [Cluster 0x{:04X}] -> MAC {} (EP={})",
            if bind { "BIND" } else { "UNBIND" },
            src_nwk,
            src_ep,
            cluster_id,
            crate::utils::format_eui64_hex(&dst_mac),
            dst_ep
        );
        self.send_zdo_request(src_nwk, zdo_cmd, &payload);
        true
    }

    pub fn queue_or_send_bind(&mut self, mut task: PendingBind) -> bool {
        // Удаляем дубликаты для той же связки
        self.pending_binds.retain(|t| {
            !(t.src_mac == task.src_mac
                && t.src_ep == task.src_ep
                && t.cluster_id == task.cluster_id
                && t.dst_mac == task.dst_mac
                && t.dst_ep == task.dst_ep)
        });

        // Если устройство уже есть в оперативной таблице — сразу пробуем отправить
        if let Some(&src_nwk) = self.nodes_by_eui.get(&task.src_mac) {
            task.last_sent = Some(std::time::Instant::now());
            self.bind_devices(
                task.src_mac,
                task.src_ep,
                task.cluster_id,
                task.dst_mac,
                task.dst_ep,
                task.bind,
            );
            log_ts!(
                "[BIND QUEUE] Задача для 0x{:04X} поставлена в очередь (нажмите кнопку на устройстве)",
                src_nwk
            );
        } else {
            log_ts!(
                "[BIND QUEUE] Задача для {} поставлена в очередь ожидания пробуждения",
                crate::utils::format_eui64_hex(&task.src_mac)
            );
        }

        self.pending_binds.push(task);
        true
    }

    /// Вызывается при приходе любого пакета от node_id — пока устройство не уснуло (окно ~2с)
    pub fn flush_pending_binds_for_node(&mut self, node_id: u16) {
        let Some(&mac) = self.eui_by_node.get(&node_id) else {
            return;
        };
        let now = std::time::Instant::now();
        let mut to_send = Vec::new();

        if self.pending_read_binds.remove(&node_id) {
            log_ts!(
                "[WAKEUP] Устройство 0x{:04X} проснулось — отправляем отложенный ZDO 0x0033...",
                node_id
            );
            self.send_zdo_request(node_id, 0x0033, &[0x01, 0x00]);
        }

        for t in &mut self.pending_binds {
            if t.src_mac == mac {
                let recently_sent = t
                    .last_sent
                    .map(|ts| now.duration_since(ts) < std::time::Duration::from_secs(3))
                    .unwrap_or(false);
                if !recently_sent {
                    t.last_sent = Some(now);
                    to_send.push(t.clone());
                }
            }
        }

        for t in to_send {
            self.send_zcl_unicast(
                node_id,
                t.src_ep,
                0x0006,
                &[0x00, 0x07, 0x02, 0x04, 0x80, 0x30, 0x00],
            );

            log_ts!(
                "[BIND WAKEUP] Устройство 0x{:04X} проснулось -> отправляем отложенный Bind/Unbind!",
                node_id
            );
            // Переключаем кнопки Tuya/HOBEIAN в режим прямого управления (Attr 0x8004 = 0x00, Enum8 = 0x30)
            self.send_zcl_unicast(
                node_id,
                t.src_ep,
                0x0006,
                &[0x00, 0x07, 0x02, 0x04, 0x80, 0x30, 0x00],
            );

            self.bind_devices(
                t.src_mac,
                t.src_ep,
                t.cluster_id,
                t.dst_mac,
                t.dst_ep,
                t.bind,
            );
        }
    }

    pub fn read_bind_table(&mut self, nwk: u16, start_idx: u8) {
        log_ts!(
            "[ZDO BIND READ] Читаем таблицу привязок у 0x{:04X} (index={})...",
            nwk,
            start_idx
        );
        self.send_zdo_request(nwk, 0x0033, &[0x01, start_idx]);
    }
}
