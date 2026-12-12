mod ash;
mod devices;
mod ezsp;
mod mqtt;
mod quirks;
mod utils;

use ezsp::EzspHost;
use mqtt::start_mqtt_worker;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::Duration;
use utils::{format_eui64_hex, pulse_led, ASH_DEBUG};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--ash" || a == "-v") {
        ASH_DEBUG.store(true, Ordering::Relaxed);
    }

    log_ts!("=== Запуск Zigbee-шлюза RK3328 (EZSP v8 + MQTT) ===");

    quirks::init();
    let (mqtt_tx, mqtt_rx) = start_mqtt_worker();
    let mut ezsp = EzspHost::new(mqtt_tx);

    let proto_ver = match ezsp.send_ezsp(0x0000, &[0x08]) {
        Some(data) if data.len() >= 4 => {
            let sv = u16::from_le_bytes([
                data.get(2).copied().unwrap_or(0),
                data.get(3).copied().unwrap_or(0),
            ]);
            log_ts!(
                "[EZSP] Протокол v{}, StackType=0x{:02X}, EmberZNet v{:X}.{:X}.{:X}.{:X}",
                data.first().unwrap_or(&0),
                data.get(1).unwrap_or(&0),
                (sv >> 12) & 0xF,
                (sv >> 8) & 0xF,
                (sv >> 4) & 0xF,
                sv & 0xF
            );
            data.first().copied().unwrap_or(0)
        }
        _ => {
            log_ts!("[EZSP] Нет ответа на version(8)!");
            return;
        }
    };

    if proto_ver < 8 {
        return;
    }

    if let Some(eui) = ezsp.send_ezsp(0x0026, &[]) {
        if eui.len() >= 8 {
            ezsp.coord_eui64.copy_from_slice(&eui[..8]);
            log_ts!("[COORD] MAC: {}", format_eui64_hex(&ezsp.coord_eui64));
        }
    }

    ezsp.configure_stack();
    ezsp.register_endpoint_1();
    ezsp.init_or_form_network();
    thread::sleep(Duration::from_millis(800));
    ezsp.sync_devices_from_ncp();
    // Ставим в очередь автоопрос эндпоинтов (Active_EP_req 0x0005) для всех известных устройств
    let known_nodes: Vec<u16> = ezsp.eui_by_node.keys().copied().collect();
    for nwk in known_nodes {
        // Читаем ManufacturerName (0x0004) и ModelIdentifier (0x0005)
        ezsp.send_zcl_unicast(nwk, 1, 0x0000, &[0x00, 0x03, 0x04, 0x00, 0x05, 0x00]);
        ezsp.pending_zdo.push(devices::DiscoveryTask::ActiveEp(nwk));
    }

    devices::print_mesh_topology();
    devices::publish_bridge_state(&ezsp);
    let nodes: Vec<u16> = ezsp.eui_by_node.keys().copied().collect();
    for nwk in nodes {
        let ep = ezsp.device_ep(nwk);
        ezsp.send_zcl_unicast(nwk, ep, 0x0006, &[0x00, 0x01, 0x00, 0x00]);
        ezsp.send_zcl_unicast(nwk, ep, 0x0008, &[0x00, 0x02, 0x00, 0x00]);
    }

    if let Some(resp) = ezsp.send_ezsp(0x0028, &[]) {
        if resp.len() >= 14 {
            let pan = u16::from_le_bytes([
                resp.get(10).copied().unwrap_or(0),
                resp.get(11).copied().unwrap_or(0),
            ]);
            log_ts!(
                "[CHECK] status=0x{:02X} PAN=0x{:04X} txPower={} dBm channel={}",
                resp.first().unwrap_or(&0),
                pan,
                resp.get(12).copied().unwrap_or(0) as i8,
                resp.get(13).unwrap_or(&0)
            );
        }
    }

    pulse_led("led0:blue");
    log_ts!("=== Слушаем эфир Zigbee + MQTT (127.0.0.1:1883) ===");

    loop {
        let _ = ezsp.send_ezsp(0x0005, &[]);
        ezsp.process_pending_zdo();
        while let Ok(cmd) = mqtt_rx.try_recv() {
            ezsp.handle_mqtt_command(cmd);
        }
        thread::sleep(Duration::from_millis(20));
    }
}
