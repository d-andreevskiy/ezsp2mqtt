<script>
  import { onMount } from "svelte";

  let tab = $state("devices");
  let online = $state(false);
  let lteApn = $state("internet");
  let editMode = $state(false);

  let ethForm = $state({
    mode: "dhcp",
    ip: "10.0.0.1/24",
    gw: "10.0.0.254",
    dns: "8.8.8.8",
  });

  let bindForm = $state({ from: "", from_ep: 1, to: "", to_ep: 1, cluster: 6 });
  let bindMsg = $state("");

  let gw = $state({
    permit_join: 0,
    devices: [],
    links: [],
    network: {
      eth: { link: "—", ip: "—", gw: "—" },
      lte: { model: "—", tech: "—", operator: "—", signal: "—", ip: "—" },
    },
  });

  let sortedDevices = $derived(
    [...gw.devices].sort((a, b) => a.mac.localeCompare(b.mac)),
  );
  let srcDevice = $derived(sortedDevices.find((d) => d.mac === bindForm.from));
  let dstDevice = $derived(sortedDevices.find((d) => d.mac === bindForm.to));

  const ch = (d, ep) => d.channels?.[ep] || {};
  const getEps = (d) =>
    d?.endpoints?.length ? d.endpoints : Array.of(d?.ep || 1);

  async function refresh() {
    try {
      const r = await fetch("/api/state");
      if (r.ok) {
        gw = await r.json();
        online = true;
        if (!bindForm.from && sortedDevices.length > 0)
          bindForm.from = sortedDevices[0].mac;
        if (!bindForm.to && sortedDevices.length > 1)
          bindForm.to = sortedDevices[1].mac;
      }
    } catch {
      online = false;
    }
  }

  const post = (url, body) =>
    fetch(url, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(body),
    });

  async function sendCmd(mac, payload) {
    const dev = gw.devices.find((d) => d.mac === mac);
    if (dev) {
      dev.channels ??= {};
      dev.channels[payload.endpoint] ??= {};
      if (payload.state) dev.channels[payload.endpoint].state = payload.state;
      if (payload.brightness !== undefined) {
        dev.channels[payload.endpoint].brightness = payload.brightness;
        dev.channels[payload.endpoint].state =
          payload.brightness > 0 ? "ON" : "OFF";
      }
    }
    await post("/api/zigbee/cmd", { mac, payload });
  }

  async function toggleJoin() {
    const seconds = gw.permit_join > 0 ? 0 : 180;
    gw.permit_join = seconds;
    await post("/api/zigbee/permit_join", { seconds });
  }

  async function submitBind(bind) {
    if (!bindForm.from || !bindForm.to) return;
    await post("/api/zigbee/bind", {
      from: bindForm.from,
      from_ep: +bindForm.from_ep,
      to: bindForm.to,
      to_ep: +bindForm.to_ep,
      cluster: +bindForm.cluster,
      bind,
    });
    bindMsg = bind
      ? "Задача привязки отправлена (если источник на батарейке — нажмите на нём кнопку)"
      : "Задача отвязки отправлена";
    setTimeout(() => (bindMsg = ""), 6000);
  }

  async function removeDevice(d) {
    if (!confirm(`Забыть устройство ${d.model || d.mac} (${d.nwk})?`)) return;
    gw.devices = gw.devices.filter((item) => item.mac !== d.mac);
    await post("/api/zigbee/remove", { mac: d.mac, nwk: d.nwk });
  }

  let bindModalDev = $state(null);

  async function openBindModal(d) {
    bindModalDev = d;
    bindForm.from = d.mac;
    bindForm.from_ep = getEps(d)[0];
    if (!bindForm.to || bindForm.to === d.mac) {
      const firstTarget = sortedDevices.find(
        (x) =>
          x.mac !== d.mac &&
          (x.type === "light" || x.type === "dimmer" || x.type === "plug"),
      );
      if (firstTarget) {
        bindForm.to = firstTarget.mac;
        bindForm.to_ep = getEps(firstTarget)[0];
      }
    }
    if (d.nwk && d.nwk !== "—") {
      await post("/api/zigbee/read_bindings", { nwk: d.nwk });
    }
  }

  onMount(() => {
    refresh();
    const id = setInterval(refresh, 1500);
    return () => clearInterval(id);
  });

  $effect(() => {
    document.body.style.overflow = bindModalDev ? "hidden" : "";
    return () => {
      document.body.style.overflow = "";
    };
  });
</script>

<header>
  <div class="brand">
    <span class="dot" class:offline={!online}></span>
    <span>RK3328 Gateway</span>
  </div>
  <nav>
    <button class:active={tab === "devices"} onclick={() => (tab = "devices")}>
      Устройства
    </button>
    <button class:active={tab === "bind"} onclick={() => (tab = "bind")}>
      Связи
    </button>
    <button class:active={tab === "mesh"} onclick={() => (tab = "mesh")}>
      Карта сети
    </button>
    <button class:active={tab === "network"} onclick={() => (tab = "network")}>
      WAN / LTE
    </button>
  </nav>

  <div style="display:flex; align-items:center; gap:8px;">
    {#if tab === "devices"}
      <button
        class="btn-join"
        class:active={editMode}
        onclick={() => (editMode = !editMode)}
      >
        {editMode ? "Готово" : "Редактировать"}
      </button>
    {/if}
    <button
      class="btn-join"
      class:active={gw.permit_join > 0}
      onclick={toggleJoin}
    >
      {gw.permit_join > 0
        ? `Поиск (${gw.permit_join}с)...`
        : "+ Добавить устройство"}
    </button>
  </div>
</header>

<main>
  {#if tab === "devices"}
    <section class="grid">
      {#each sortedDevices as d, i (`${d.mac}-${i}`)}
        <div class="card">
          <div class="card-head">
            <div>
              <div class="dev-title">
                {d.vendor &&
                !d.vendor.startsWith("_TZ") &&
                d.vendor !== "Zigbee"
                  ? `${d.vendor} `
                  : ""}{d.model || "Устройство"}
              </div>
              <div class="dev-sub">{d.mac} ({d.nwk})</div>
            </div>
            {#if d.type === "sensor"}
              <span class="badge {d.occupancy ? 'motion' : 'clear'}">
                {d.occupancy ? "ДВИЖЕНИЕ" : "Спокойно"}
              </span>
            {:else}
              <span class="badge">LQI {d.lqi || 0}</span>
            {/if}
            <button
              class="badge"
              style="border:none; cursor:pointer;"
              title="Настроить прямые связи (Binding)"
              onclick={() => openBindModal(d)}
            >
              Связи
            </button>

            {#if editMode}
              <button
                class="badge"
                style="border:none; cursor:pointer; background:#3a1d24; color:#ff8a9b;"
                title="Забыть устройство"
                onclick={() => removeDevice(d)}
              >
                ✕
              </button>
            {/if}
          </div>

          {#if d.type === "sensor"}
            <div class="controls">
              <div class="row">
                <span class="muted-sm">Батарея: {d.battery ?? "—"}%</span>
                <span class="muted-sm">LQI: {d.lqi ?? 0}</span>
              </div>
            </div>
          {:else if d.type === "button"}
            <div class="controls">
              <div class="row">
                <span class="muted-sm">Действие: {d.action || "ожидание"}</span>
                <span class="muted-sm">Батарея: {d.battery ?? "—"}%</span>
              </div>
            </div>
          {:else if d.type === "light" || d.type === "plug" || d.type === "dimmer"}
            {@const eps = getEps(d)}
            <div class="controls">
              {#each eps as ep, idx (`${ep}-${idx}`)}
                {@const c = ch(d, ep)}
                {@const label = eps.length > 1 ? `Канал ${ep}: ` : ""}
                <div class="ch-block" class:ch-sep={idx > 0}>
                  <button
                    class="toggle-btn"
                    class:on={c.state === "ON"}
                    onclick={() =>
                      sendCmd(d.mac, {
                        endpoint: ep,
                        state: c.state === "ON" ? "OFF" : "ON",
                      })}
                  >
                    {label}{c.state === "ON" ? "ВКЛЮЧЕНО" : "ВЫКЛЮЧЕНО"}
                  </button>
                  {#if d.type === "dimmer"}
                    <div class="row">
                      <span class="muted-sm">{label}Яркость</span>
                      <span class="muted-sm">
                        {Math.round((c.brightness || 0) / 2.54)}%
                      </span>
                    </div>
                    <input
                      type="range"
                      min="0"
                      max="254"
                      value={c.brightness || 0}
                      onchange={(e) =>
                        sendCmd(d.mac, {
                          endpoint: ep,
                          brightness: +e.target.value,
                          transition: 3,
                        })}
                    />
                  {/if}
                </div>
              {/each}
            </div>
          {:else}
            <div class="controls">
              <div class="row">
                <span class="muted-sm">Неизвестное устройство</span>
                <button
                  class="badge"
                  style="border:none; cursor:pointer;"
                  onclick={() => post("/api/zigbee/interview", { nwk: d.nwk })}
                >
                  Опросить
                </button>
              </div>
            </div>
          {/if}
        </div>
      {/each}
    </section>
  {:else if tab === "bind"}
    <section class="mesh-box" style="max-width: 560px; margin: 0 auto;">
      <h3 class="mesh-title">
        Прямой Zigbee Binding (Устройство → Устройство)
      </h3>
      <p class="muted-sm" style="margin-bottom: 16px;">
        Связывает выключатель или датчик напрямую со светильником или каналом
        диммера. Работает без участия шлюза.
      </p>

      <label class="form-group">
        <span>Источник (Кнопка / Датчик)</span>
        <select
          bind:value={bindForm.from}
          onchange={() => (bindForm.from_ep = getEps(srcDevice)[0])}
        >
          {#each sortedDevices as d (d.mac)}
            <option value={d.mac}>
              {d.vendor}
              {d.model} — {d.mac} ({d.nwk})
            </option>
          {/each}
        </select>
      </label>

      <label class="form-group">
        <span>Канал (Endpoint) источника</span>
        <select bind:value={bindForm.from_ep}>
          {#each getEps(srcDevice) as ep}
            <option value={ep}>Endpoint {ep}</option>
          {/each}
        </select>
      </label>

      <label class="form-group">
        <span>Получатель (Лампа / Диммер / Реле)</span>
        <select
          bind:value={bindForm.to}
          onchange={() => (bindForm.to_ep = getEps(dstDevice)[0])}
        >
          {#each sortedDevices as d (d.mac)}
            <option value={d.mac}>
              {d.vendor}
              {d.model} — {d.mac} ({d.nwk})
            </option>
          {/each}
        </select>
      </label>

      <label class="form-group">
        <span>Канал (Endpoint) получателя</span>
        <select bind:value={bindForm.to_ep}>
          {#each getEps(dstDevice) as ep}
            <option value={ep}>Канал / Endpoint {ep}</option>
          {/each}
        </select>
      </label>

      <label class="form-group">
        <span>Кластер управления</span>
        <select bind:value={bindForm.cluster}>
          <option value={6}>0x0006 — Вкл / Выкл (On/Off)</option>
          <option value={8}>0x0008 — Яркость (Level Control)</option>
        </select>
      </label>

      <div class="row" style="margin-top: 16px;">
        <button
          class="btn-save"
          style="flex:1;"
          onclick={() => submitBind(true)}
        >
          Связать (Bind)
        </button>
        <button
          class="toggle-btn"
          style="flex:1;"
          onclick={() => submitBind(false)}
        >
          Отвязать (Unbind)
        </button>
      </div>

      {#if bindMsg}
        <div
          class="badge motion"
          style="margin-top: 14px; padding: 10px; border-radius: 8px; white-space: normal;"
        >
          {bindMsg}
        </div>
      {/if}
    </section>

    <section class="mesh-box" style="max-width: 560px; margin: 16px auto 0;">
      <div class="row" style="margin-bottom: 12px;">
        <h3 class="mesh-title" style="margin: 0;">
          Привязки в памяти устройства
        </h3>
        <button
          class="badge"
          style="border: none; cursor: pointer;"
          onclick={() => {
            const src = gw.devices.find((d) => d.mac === bindForm.from);
            if (src) post("/api/zigbee/read_bindings", { nwk: src.nwk });
          }}
        >
          Прочитать с устройства
        </button>
      </div>

      {#if gw.bindings?.items?.length}
        <div style="display: flex; flex-direction: column; gap: 8px;">
          {#each gw.bindings.items as b, i (i)}
            {@const fromDev = gw.devices.find((d) => d.mac === b.from)}
            {@const toDev = gw.devices.find((d) => d.mac === b.to)}
            <div
              class="row"
              style="padding: 8px 12px; background: rgba(255,255,255,0.03); border-radius: 8px;"
            >
              <span class="muted-sm">
                <b>{fromDev ? `${fromDev.vendor} ${fromDev.model}` : b.from}</b>
                (EP {b.from_ep}) →
                <b>{toDev ? `${toDev.vendor} ${toDev.model}` : b.to}</b> (EP {b.to_ep})
                [0x{b.cluster.toString(16).padStart(4, "0")}]
              </span>
              <button
                class="badge"
                style="border: none; cursor: pointer; color: #f87171;"
                onclick={() => post("/api/zigbee/bind", { ...b, bind: false })}
              >
                Отвязать
              </button>
            </div>
          {/each}
        </div>
      {:else}
        <p class="muted-sm">
          Нажмите «Прочитать с устройства», чтобы загрузить таблицу Binding
          выбранного источника.
        </p>
      {/if}
    </section>
  {:else if tab === "mesh"}
    <section class="mesh-box">
      <h3 class="mesh-title">Топология Zigbee Mesh</h3>
      <div class="mesh-root">
        [0x0000] Координатор RK3328 (Канал 20, PAN 0x5650)
      </div>
      {#each gw.links as l (`${l.from}-${l.to}`)}
        <div class="tree-node">
          <div>
            <strong>[{l.to}] {l.kind}</strong>
            <span class="tree-mac">{l.mac}</span>
          </div>
          <span class="badge">LQI: {l.lqi}</span>
        </div>
      {/each}
    </section>
  {:else if tab === "network"}
    <section class="grid">
      <div class="card">
        <div class="dev-title">Проводной WAN (Ethernet eth0)</div>
        <div class="stat-line">
          <span>Статус линка</span><strong>{gw.network.eth.link}</strong>
        </div>
        <div class="stat-line">
          <span>IP-адрес</span><strong>{gw.network.eth.ip}</strong>
        </div>
        <div class="stat-line">
          <span>Шлюз</span><strong>{gw.network.eth.gw}</strong>
        </div>
        <label class="form-group mt-8">
          <span>Режим IPv4</span>
          <select bind:value={ethForm.mode}>
            <option value="dhcp">Автоматически (DHCP)</option>
            <option value="static">Статический IP</option>
          </select>
        </label>
        {#if ethForm.mode === "static"}
          <label class="form-group">
            <span>IP / Маска</span><input type="text" bind:value={ethForm.ip} />
          </label>
          <label class="form-group">
            <span>Шлюз</span><input type="text" bind:value={ethForm.gw} />
          </label>
          <label class="form-group">
            <span>DNS</span><input type="text" bind:value={ethForm.dns} />
          </label>
        {/if}
        <button
          class="btn-save"
          onclick={() => post("/api/network", { type: "eth", ...ethForm })}
        >
          Применить Ethernet
        </button>
      </div>

      <div class="card">
        <div class="dev-title">Сотовый модем (LTE)</div>
        <div class="stat-line">
          <span>Модель</span><strong>{gw.network.lte.model}</strong>
        </div>
        <div class="stat-line">
          <span>Тип сети</span><strong>{gw.network.lte.tech}</strong>
        </div>
        <div class="stat-line">
          <span>Оператор</span><strong>{gw.network.lte.operator}</strong>
        </div>
        <div class="stat-line">
          <span>Сигнал</span><strong>{gw.network.lte.signal}</strong>
        </div>
        <div class="stat-line">
          <span>Интерфейс / IP</span><strong>{gw.network.lte.ip}</strong>
        </div>
        <label class="form-group mt-8">
          <span>Точка доступа (APN)</span>
          <input type="text" bind:value={lteApn} />
        </label>
        <button
          class="btn-save"
          onclick={() => post("/api/network", { type: "lte", apn: lteApn })}
        >
          Сохранить APN
        </button>
      </div>
    </section>
  {/if}
  {#if bindModalDev}
    <div
      class="modal-backdrop"
      onclick={(e) => {
        if (e.target === e.currentTarget) bindModalDev = null;
      }}
    >
      <div class="modal-card">
        <div class="card-head" style="margin-bottom:12px;">
          <div>
            <div class="dev-title">
              Связи: {bindModalDev.model || bindModalDev.mac}
            </div>
            <div class="dev-sub">{bindModalDev.mac} ({bindModalDev.nwk})</div>
          </div>
          <button
            class="badge"
            style="border:none; cursor:pointer;"
            onclick={() => (bindModalDev = null)}
          >
            ✕
          </button>
        </div>

        <div class="row" style="gap:8px; margin-bottom:10px;">
          <label class="form-group" style="flex:1; margin:0;">
            <span>Канал источника</span>
            <select bind:value={bindForm.from_ep}>
              {#each getEps(bindModalDev) as ep}
                <option value={ep}>EP {ep}</option>
              {/each}
            </select>
          </label>
          <label class="form-group" style="flex:1; margin:0;">
            <span>Кластер</span>
            <select bind:value={bindForm.cluster}>
              <option value={6}>0x0006 (Вкл/Выкл)</option>
              <option value={8}>0x0008 (Яркость)</option>
              <option value={768}>0x0300 (Цвет)</option>
            </select>
          </label>
        </div>

        <label class="form-group">
          <span>Получатель (Лампа / Диммер / Розетка)</span>
          <select
            bind:value={bindForm.to}
            onchange={() => (bindForm.to_ep = getEps(dstDevice)[0])}
          >
            {#each sortedDevices.filter((x) => x.mac !== bindModalDev.mac) as target (target.mac)}
              <option value={target.mac}>
                {target.model || target.mac} ({target.nwk})
              </option>
            {/each}
          </select>
        </label>

        <label class="form-group">
          <span>Канал получателя</span>
          <select bind:value={bindForm.to_ep}>
            {#each getEps(dstDevice) as ep}
              <option value={ep}>EP {ep}</option>
            {/each}
          </select>
        </label>

        <div class="row" style="gap:8px; margin-top:12px;">
          <button
            class="toggle-btn on"
            style="flex:1;"
            onclick={() => submitBind(true)}
          >
            + Связать
          </button>
          <button
            class="toggle-btn"
            style="flex:1;"
            onclick={() =>
              post("/api/zigbee/read_bindings", { nwk: bindModalDev.nwk })}
          >
            Прочитать память
          </button>
        </div>

        {#if bindMsg}
          <div class="muted-sm" style="margin-top:8px; color:#7ce38b;">
            {bindMsg}
          </div>
        {/if}

        <hr style="border:none; border-top:1px solid #2b313d; margin:14px 0;" />

        <div class="dev-sub" style="margin-bottom:8px;">
          Активные привязки в памяти ({gw.bindings?.nwk === bindModalDev.nwk
            ? gw.bindings?.items?.length || 0
            : "ожидание..."}):
        </div>

        {#if gw.bindings?.nwk === bindModalDev.nwk && gw.bindings?.items?.length > 0}
          <div
            style="display:flex; flex-direction:column; gap:6px; max-height:180px; overflow-y:auto;"
          >
            {#each gw.bindings.items as item}
              {@const dstDev = sortedDevices.find(
                (x) => x.mac.toLowerCase() === item.to.toLowerCase(),
              )}
              <div
                class="row"
                style="background:#161920; padding:6px 10px; border-radius:8px;"
              >
                <span class="muted-sm">
                  EP {item.from_ep} → {dstDev ? dstDev.model : item.to} (EP {item.to_ep})
                  [0x{item.cluster.toString(16).padStart(4, "0")}]
                </span>
                <button
                  class="badge"
                  style="border:none; cursor:pointer; background:#3a1d24; color:#ff8a9b;"
                  onclick={() =>
                    post("/api/zigbee/bind", {
                      from: item.from,
                      from_ep: item.from_ep,
                      to: item.to,
                      to_ep: item.to_ep,
                      cluster: item.cluster,
                      bind: false,
                    })}
                >
                  Отвязать
                </button>
              </div>
            {/each}
          </div>
        {:else}
          <div class="muted-sm">
            Нажмите кнопку на устройстве, чтобы считать его таблицу привязок
          </div>
        {/if}
      </div>
    </div>
  {/if}
</main>
