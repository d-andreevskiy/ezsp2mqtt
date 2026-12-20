# rk3328-zigbee

Zigbee 3.0 мост в MQTT и веб-интерфейс на Rust + Svelte 5 для шлюза на базе **Rockchip RK3328** (Dusun DSGW-210) с радиомодулем **Silicon Labs EFR32MG1B** (EZSP v8 / ASHv2).

## Состав проекта

В репозитории собираются три бинарника и фронтенд:
* `rk3328-zigbee` — работа с UART/ASHv2, стек EZSP v8, управление ключами/биндингами и обмен с MQTT.
* `rk3328-button` — опрос кнопки Power и индикация на RGB-кольце через MQTT.
* `rk3328-web` — встроенный HTTP/SSE-сервер и веб-интерфейс (`web-svelte/`) для управления устройствами, прямыми связями (Binding), картой сети и сбросом NVRAM.

```text
src/
├── main.rs                 # Инициализация и главный цикл опроса Zigbee
├── button.rs               # Демон кнопки (GPIO 55) и светодиодного кольца
├── web.rs                  # HTTP/SSE-сервер, API состояния и веб-интерфейс
├── quirks.rs               # База устройств (/etc/zigbee_quirks.yaml) и кэш (/etc/zigbee_known.yaml)
├── utils.rs                # Логирование с временем, GPIO и LED
├── ash.rs                  # Транспорт ASHv2 (CRC16, рандомизация, byte-stuffing)
├── mqtt.rs                 # Клиент rumqttc и маршрутизация команд
├── ezsp/
│   ├── mod.rs              # EzspHost, очереди пробуждения (WakeupBind) и обмен кадрами
│   ├── setup.rs            # Настройка стека, эндпоинты и поднятие сети из NVRAM
│   ├── radio.rs            # Отправка ZDO/ZCL unicast, биндингов и Permit Join
│   └── callbacks.rs        # Обработка асинхронных событий и ключей от NCP
└── devices/
    ├── mod.rs              # Диспетчер ZDO/ZCL-пакетов и команд MQTT
    ├── common.rs           # Базовые кластеры: On/Off (0x0006), Basic (0x0000), Time (0x000A)
    ├── dimmer.rs           # Диммеры и лампы (On/Off, яркость 0x0008, цветовая температура 0x0300)
    ├── motion_sensor.rs    # Датчики движения Occupancy (0x0406) и IAS Zone (0x0500)
    ├── smart_plug.rs       # Энергомониторинг (0x0B04: напряжение, ток, мощность)
    └── tuya_smoke.rs       # Устройства Tuya MCU (0xEF00)
```

## Железо и система (DSGW-210 / RK3328)

* **UART радиомодуля:** `/dev/ttyUSB1` (`115200 8N1`, программный flow control XON/XOFF)
* **Питание EFR32MG1B:** `/sys/class/gpio/gpio101` (`1` = вкл)
* **Сброс EFR32MG1B:** `/sys/class/gpio/gpio80` (`0` -> `1`)
* **Кнопка Power:** `/sys/class/gpio/gpio55` (удержание >= 2.5 сек открывает сопряжение на 180 сек)
* **RGB-кольцо:** `/sys/class/leds/led0..5:{red,green,blue}` (контроллер AW9523B, яркость `0..255`)
* **Хранение кэша устройств:** `/etc/zigbee_known.yaml` (сохраняет вендора, модель, эндпоинты, поддержку `color_temp` и `last_nwk`)
* **Служба и логи (Buildroot):** `/etc/init.d/S99zigbee`, вывод пишется в `/var/log/zigbee.log`

## Сборка и деплой

Для сборки фронтенда (Svelte 5 + Vite) и кросс-компиляции Rust под `aarch64`:

```bash
rustup target add aarch64-unknown-linux-gnu
make build   # собрать web-svelte и бинарники в target/aarch64-unknown-linux-gnu/release/
make deploy  # собрать, скопировать на шлюз через scp и перезапустить S99zigbee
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
* `zigbee/bridge/devices` — список устройств, их эндпоинтов и возможностей (`color_temp_eps`)
* `zigbee/bridge/map` — таблица маршрутизации и связей (LQI)
* `zigbee/bridge/read_bindings` — запрос таблицы привязок устройства (с постановкой в очередь пробуждения для батарейных датчиков)
* `zigbee/bridge/bindings` — прочитанные записи привязок устройства
* `zigbee/bridge/bind` / `zigbee/bridge/unbind` — создание и удаление прямых ZDO-привязок (`Binding`) между устройствами
* `zigbee/bridge/remove` — удаление устройства из сети (`Mgmt_Leave_req`) и очистка кэша
* `zigbee/bridge/reset` — полный сброс NVRAM координатора, таблицы ключей и кэша устройств
* `zigbee/bridge/event` — события сети (`{"type":"device_joined"}`)

### Управление (`zigbee/<device>/set`)
* Включение/выключение: `{"state": "ON"}`, `{"state": "OFF"}`, `"TOGGLE"` (опционально `"endpoint": 1..3`)
* Яркость (`0..254`): `{"brightness": 120, "transition": 3}`
* Цветовая температура (`153..500` миред): `{"color_temp": 370, "transition": 3}`
* Запрос показаний розетки: `{"get": true}`

### Входящие данные от устройств
* `zigbee/<mac>` — репорты состояния, яркости и температуры (`{"endpoint":1,"state":"ON","brightness":254,"color_temp":370}`)
* `zigbee/<mac>/occupancy` — движение (`"true"` / `"false"`)
* `zigbee/<mac>/smoke` — датчик дыма (`"true"` / `"false"`)
* `zigbee/<mac>/power` — показания розетки (`{"voltage":229,"current":0.435,"power":98}`)

## Добавление нового устройства

1. Добавить модуль в `src/devices/<name>.rs`.
2. Зарегистрировать его в `src/devices/mod.rs` (`dispatch_incoming_zcl` и/или `dispatch_mqtt_command`).
3. При необходимости добавить правило отображения в `quirks.yaml`.
