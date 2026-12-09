let appState = {
  permit_join: 0,
  devices: [],
  links: [],
  network: {
    eth: { link: "—", ip: "—", gw: "—", mode: "dhcp" },
    lte: { model: "—", tech: "—", operator: "—", signal: "—", ip: "—", apn: "internet" }
  }
};


function switchTab(id, btn) {
  document.querySelectorAll('.tab').forEach(t => t.classList.remove('active'));
  document.querySelectorAll('nav button').forEach(b => b.classList.remove('active'));
  document.getElementById('tab-' + id).classList.add('active');
  btn.classList.add('active');
}

function toggleStaticFields() {
  const isStatic = document.getElementById('eth-mode').value === 'static';
  document.getElementById('static-fields').classList.toggle('hidden', !isStatic);
}

function render() {
  const joinBtn = document.getElementById('btn-join');
  if (appState.permit_join > 0) {
    joinBtn.classList.add('active');
    joinBtn.textContent = `Поиск устройств (${appState.permit_join}с)...`;
  } else {
    joinBtn.classList.remove('active');
    joinBtn.textContent = '+ Добавить устройство';
  }

  const grid = document.getElementById('devices-grid');
  grid.innerHTML = appState.devices.map(d => {
    let badge = `<span class="badge">LQI ${d.lqi || 0}</span>`;
    let body = '';

    if (d.type === 'sensor') {
      const occ = d.occupancy ? 'ДВИЖЕНИЕ' : 'Спокойно';
      badge = `<span class="badge ${d.occupancy ? 'motion' : 'clear'}">${occ}</span>`;
      body = `
          <div class="row">
            <span class="muted-sm">Батарея: ${d.battery ?? '—'}%</span>
            <span class="muted-sm">LQI: ${d.lqi ?? 0}</span>
          </div>`;
    } else {
      const eps = (d.endpoints && d.endpoints.length) ? d.endpoints : [d.ep || 1];
      body = eps.map((ep, idx) => {
        const ch = (d.channels && d.channels[ep]) ? d.channels[ep] : {};
        const isOn = ch.state === 'ON';
        const bri = ch.brightness ?? 0;
        const pct = Math.round(bri / 2.54);
        const label = eps.length > 1 ? `Канал ${ep}: ` : '';

        return `
              <div style="${idx > 0 ? 'padding-top:10px; border-top:1px solid var(--border);' : ''} display:flex; flex-direction:column; gap:8px;">
                <button class="toggle-btn ${isOn ? 'on' : ''}" onclick="sendCmd('${d.mac}', {endpoint:${ep}, state:'${isOn ? 'OFF' : 'ON'}'})">
                  ${label}${isOn ? 'ВКЛЮЧЕНО' : 'ВЫКЛЮЧЕНО'}
                </button>
                ${d.type === 'dimmer' ? `
                  <div class="row">
                    <span class="muted-sm">${label}Яркость</span>
                    <span class="muted-sm">${pct}%</span>
                  </div>
                  <input type="range" min="0" max="254" value="${bri}"
                         onchange="sendCmd('${d.mac}', {endpoint:${ep}, brightness: Number(this.value), transition: 3})">
                ` : ''}
              </div>`;
      }).join('');
    }


    return `
        <div class="card">
          <div class="card-head">
            <div>
              <div class="dev-title">${d.vendor || 'Zigbee'} ${d.model || ''}</div>
              <div class="dev-sub">${d.mac} (${d.nwk})</div>
            </div>
            ${badge}
          </div>
          <div class="controls">${body}</div>
        </div>`;
  }).join('');

  const tree = document.getElementById('mesh-tree');
  tree.innerHTML = appState.links.map(l => `
      <div class="tree-node">
        <div><strong>[${l.to}] ${l.kind}</strong> <span class="tree-mac">${l.mac}</span></div>
        <span class="badge">LQI: ${l.lqi}</span>
      </div>`).join('');

  if (appState.network) {
    const e = appState.network.eth;
    document.getElementById('eth-link').textContent = e.link;
    document.getElementById('eth-ip').textContent = e.ip;
    document.getElementById('eth-gw').textContent = e.gw;

    const l = appState.network.lte;
    document.getElementById('lte-model').textContent = l.model;
    document.getElementById('lte-tech').textContent = l.tech;
    document.getElementById('lte-op').textContent = l.operator;
    document.getElementById('lte-sig').textContent = l.signal;
    document.getElementById('lte-ip').textContent = l.ip;
    if (!document.getElementById('lte-apn').matches(':focus')) {
      document.getElementById('lte-apn').value = l.apn || '';
    }
  }
}

async function fetchState() {
  try {
    const r = await fetch('/api/state');
    if (r.ok) {
      appState = await r.json();
      document.getElementById('conn-dot').classList.remove('offline');
      render();
    }
  } catch (_) {
    render();
  }
}

async function sendCmd(mac, payload) {
  const dev = appState.devices.find(d => d.mac === mac);
  if (dev) {
    const ep = payload.endpoint || 1;
    if (!dev.channels) dev.channels = {};
    if (!dev.channels[ep]) dev.channels[ep] = {};
    if (payload.state) dev.channels[ep].state = payload.state;
    if (payload.brightness !== undefined) {
      dev.channels[ep].brightness = payload.brightness;
      dev.channels[ep].state = payload.brightness > 0 ? 'ON' : 'OFF';
    }
    render();
  }
  await fetch('/api/zigbee/cmd', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ mac, payload })
  }).catch(() => {});
}


async function toggleJoin() {
  const sec = appState.permit_join > 0 ? 0 : 180;
  appState.permit_join = sec;
  render();
  await fetch('/api/zigbee/permit_join', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ seconds: sec })
  }).catch(() => { });
}

async function saveEth() {
  const body = {
    type: 'eth',
    mode: document.getElementById('eth-mode').value,
    ip: document.getElementById('eth-static-ip').value,
    gw: document.getElementById('eth-static-gw').value,
    dns: document.getElementById('eth-static-dns').value
  };
  await fetch('/api/network', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(body)
  });
  alert('Настройки Ethernet отправлены');
}

async function saveLte() {
  const body = {
    type: 'lte',
    apn: document.getElementById('lte-apn').value
  };
  await fetch('/api/network', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(body)
  });
  alert('Настройки APN отправлены');
}

render();
setInterval(fetchState, 1500);
