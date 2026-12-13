# rk3328-zigbee

Zigbee 3.0 мост в MQTT и веб-интерфейс на Rust для шлюза на базе **Rockchip RK3328** (Dusun DSGW-210) с радиомодулем **Silicon Labs EFR32MG1B** (EZSP v8 / ASHv2).

## Состав проекта

В репозитории собираются три бинарника:
* `rk3328-zigbee` — работа с UART/ASHv2, стек EZSP v8 и обмен с MQTT.
* `rk3328-button` — опрос кнопки Power и индикация на RGB-кольце через MQTT.
* `rk3328-web` — встроенный веб-сервер (Svelte UI) для управления устройствами, биндингами, картой сети и настройками шлюза.

```text
src/
├── main.rs                 # Инициализация и главный цикл опроса Zigbee
├── button.rs               # Демон кнопки (GPIO 55) и светодиодного кольца
├── web.rs                  # HTTP-сервер, API состояния и веб-интерфейс
├── utils.rs                # Логирование с временем, GPIO и LED
├── ash.rs                  # Транспорт ASHv2 (CRC16, рандомизация, byte-stuffing)
├── mqtt.rs                 # Клиент rumqttc и маршрутизация команд
├── ezsp/
│   ├── mod.rs              # EzspHost и обмен кадрами
│   ├── setup.rs            # Настройка стека, эндпоинты и поднятие сети из NVRAM
│   ├── radio.rs            # Отправка ZDO/ZCL unicast, биндингов и Permit Join
│   └── callbacks.rs        # Обработка асинхронных событий от NCP
└── devices/
    ├── mod.rs              # Диспетчер входящих ZCL-пакетов и команд MQTT
    ├── common.rs           # Базовые кластеры: On/Off (0x0006), Basic (0x0000), Time (0x000A)
    ├── dimmer.rs           # Диммеры и многоканальные реле (On/Off, яркость, цветовая температура)
    ├── lamp.rs             # Яркость (0x0008) и цветовая температура (0x0300)
    ├── motion_sensor.rs    # Датчики движения IAS Zone (0x0500)
    ├── smart_plug.rs       # Энергомониторинг (0x0B04: напряжение, ток, мощность)
    └── tuya_smoke.rs       # Устройства Tuya MCU (0xEF00)
```

## Железо (DSGW-210 / RK3328)

* **UART радиомодуля:** `/dev/ttyUSB1` (`115200 8N1`, программный flow control XON/XOFF)
* **Питание EFR32MG1B:** `/sys/class/gpio/gpio101` (`1` = вкл)
* **Сброс EFR32MG1B:** `/sys/class/gpio/gpio80` (`0` -> `1`)
* **Кнопка Power:** `/sys/class/gpio/gpio55` (удержание >= 2.5 сек открывает сопряжение на 180 сек)
* **RGB-кольцо:** `/sys/class/leds/led0..5:{red,green,blue}` (контроллер AW9523B, яркость `0..255`)

## Сборка и деплой

Для кросс-компиляции под `aarch64` используется тулчейн из Buildroot (путь задаётся в `Makefile`):

```bash
rustup target add aarch64-unknown-linux-gnu
make build   # собрать бинарники в target/aarch64-unknown-linux-gnu/release/
make deploy  # собрать и скопировать на шлюз через scp
```

Запуск с подробным выводом кадров ASHv2 и сырых ZCL-пакетов:
```sh
./rk3328-zigbee --ash
```

## MQTT-топики

Брокер по умолчанию: `127.0.0.1:1883`.
В `<device>` передаётся короткий адрес (`0x12F1`) или полный MAC (`0x00158d00025e526a`).

### Сеть и мост
* `zigbee/bridge/permit_join` — открыть (`"180"`) или закрыть (`"0"`) сопряжение
* `zigbee/bridge/state` — статус шлюза (`"online"`)
* `zigbee/bridge/devices` — список устройств и их каналов
* `zigbee/bridge/map` — таблица маршрутизации и связей (LQI)
* `zigbee/bridge/read_bindings` — запрос таблицы биндингов устройства (по `nwk`)
* `zigbee/bridge/event` — события сети (`{"type":"device_joined"}`)

### Управление (`zigbee/<device>/set`)
* Включение/выключение: `{"state": "ON"}`, `{"state": "OFF"}`, `"TOGGLE"` (опционально `"endpoint": 1..3`)
* Яркость (`0..254`): `{"brightness": 120}`
* Цветовая температура (`153..500` миред): `{"color_temp": 370}`
* Запрос показаний розетки: `{"get": true}`

### Входящие данные от устройств
* `zigbee/<mac>` — репорты состояния и яркости диммеров/ламп (`{"endpoint":3,"state":"ON"}`, `{"endpoint":3,"brightness":254,"brightness_pct":100}`)
* `zigbee/<mac>/occupancy` — движение (`"true"` / `"false"`)
* `zigbee/<mac>/smoke` — датчик дыма (`"true"` / `"false"`)
* `zigbee/<mac>/power` — показания розетки (`{"voltage":229,"current":0.435,"power":98}`)

## Добавление нового устройства

1. Добавить модуль в `src/devices/<name>.rs`.
2. Зарегистрировать его в `src/devices/mod.rs` (`dispatch_incoming_zcl` и/или `dispatch_mqtt_command`).
