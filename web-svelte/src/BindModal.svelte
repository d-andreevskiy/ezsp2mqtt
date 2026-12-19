<script>
  let {
    device = $bindable(null),
    devices = [],
    bindings = null,
    post,
    getEps,
  } = $props();

  let bindForm = $state({
    from_ep: 1,
    to: "",
    to_ep: 1,
    cluster: 6,
  });
  let bindMsg = $state("");

  let dstDevice = $derived(devices.find((x) => x.mac === bindForm.to) || null);

  // Блокируем скролл страницы, пока окно открыто
  $effect(() => {
    document.body.style.overflow = device ? "hidden" : "";
    return () => {
      document.body.style.overflow = "";
    };
  });

  // Автоподстановка первого целевого устройства при открытии окна
  $effect(() => {
    if (device) {
      bindMsg = "";
      bindForm.from_ep = getEps(device)[0];
      if (!bindForm.to || bindForm.to === device.mac) {
        const firstTarget = devices.find(
          (x) =>
            x.mac !== device.mac &&
            (x.type === "light" || x.type === "dimmer" || x.type === "plug"),
        );
        if (firstTarget) {
          bindForm.to = firstTarget.mac;
          bindForm.to_ep = getEps(firstTarget)[0];
        }
      }
    }
  });

  async function submitBind(bindState) {
    if (!device || !bindForm.to) return;
    bindMsg = bindState
      ? "Отправка задачи на привязку..."
      : "Отправка отвязки...";
    await post("/api/zigbee/bind", {
      from: device.mac,
      from_ep: Number(bindForm.from_ep),
      to: bindForm.to,
      to_ep: Number(bindForm.to_ep),
      cluster: Number(bindForm.cluster),
      bind: bindState,
    });
    bindMsg =
      "Команда отправлена (для батарейных устройств нажмите кнопку на нём)";
  }
</script>

{#if device}
  <div
    class="modal-backdrop"
    role="presentation"
    onclick={(e) => {
      if (e.target === e.currentTarget) device = null;
    }}
    onkeydown={(e) => {
      if (e.key === "Escape") device = null;
    }}
  >
    <div class="modal-card">
      <div class="card-head" style="margin-bottom:12px;">
        <div>
          <div class="dev-title">Связи: {device.model || device.mac}</div>
          <div class="dev-sub">{device.mac} ({device.nwk})</div>
        </div>
        <button
          class="badge"
          style="border:none; cursor:pointer;"
          onclick={() => (device = null)}
        >
          ✕
        </button>
      </div>

      <div class="row" style="gap:8px; margin-bottom:10px;">
        <label class="form-group" style="flex:1; margin:0;">
          <span>Канал источника</span>
          <select bind:value={bindForm.from_ep}>
            {#each getEps(device) as ep}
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
          onchange={() => {
            if (dstDevice) bindForm.to_ep = getEps(dstDevice)[0];
          }}
        >
          {#each devices.filter((x) => x.mac !== device.mac) as target (target.mac)}
            <option value={target.mac}>
              {target.model || target.mac} ({target.nwk})
            </option>
          {/each}
        </select>
      </label>

      {#if dstDevice}
        <label class="form-group">
          <span>Канал получателя</span>
          <select bind:value={bindForm.to_ep}>
            {#each getEps(dstDevice) as ep}
              <option value={ep}>EP {ep}</option>
            {/each}
          </select>
        </label>
      {/if}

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
          onclick={() => post("/api/zigbee/read_bindings", { nwk: device.nwk })}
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
        Активные привязки в памяти ({bindings?.nwk?.toLowerCase() ===
        device.nwk?.toLowerCase()
          ? bindings?.items?.length || 0
          : "ожидание..."}):
      </div>

      {#if bindings?.nwk?.toLowerCase() === device.nwk?.toLowerCase()}
        {#if bindings?.items?.length > 0}
          <div
            style="display:flex; flex-direction:column; gap:6px; max-height:180px; overflow-y:auto;"
          >
            {#each bindings.items as item}
              {@const dstDev = devices.find(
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
          <div class="muted-sm">Привязок в памяти устройства нет (0)</div>
        {/if}
      {:else}
        <div class="muted-sm">
          Нажмите кнопку на устройстве, чтобы считать его таблицу привязок
        </div>
      {/if}
    </div>
  </div>
{/if}
