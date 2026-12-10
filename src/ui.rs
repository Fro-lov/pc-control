use crate::win_api::RouterNetInfo;
use qrcode::render::svg;
use qrcode::QrCode;

pub fn render_qr_svg(url: &str) -> String {
    QrCode::new(url.as_bytes())
        .map(|c| {
            c.render::<svg::Color>()
                .min_dimensions(220, 220)
                .dark_color(svg::Color("#0f1117"))
                .light_color(svg::Color("#ffffff"))
                .build()
        })
        .unwrap_or_default()
}

pub fn render_qr_page(
    net: &RouterNetInfo,
    port: u16,
    token: &str,
    enabled: bool,
    device_name: Option<&str>,
    device_id: Option<&str>,
    ip_changed: bool,
    old_ip: Option<&str>,
) -> String {
    let primary_ip = net.lan_ip.as_str();
    let extra_ips = &net.extra_ips;
    let main_url = format!("http://{}:{}/auth?token={}", primary_ip, port, token);
    let main_svg = render_qr_svg(&main_url);
    let main_card = format!(
        r#"<div class="qr-card main">
            <div class="qr-ip">Wi-Fi / Роутер: {ip}:{port}</div>
            <div class="qr-box">{svg}</div>
            <div class="qr-url"><code>{url}</code></div>
        </div>"#,
        ip = escape_html(primary_ip),
        port = port,
        svg = main_svg,
        url = escape_html(&main_url),
    );

    let extra_block = if extra_ips.is_empty() {
        String::new()
    } else {
        let mut items = String::new();
        for ip in extra_ips {
            let u = format!("http://{}:{}/auth?token={}", ip, port, token);
            let s = render_qr_svg(&u);
            items.push_str(&format!(
                r#"<div class="qr-card">
                    <div class="qr-ip">{ip}:{port}</div>
                    <div class="qr-box">{svg}</div>
                    <div class="qr-url"><code>{url}</code></div>
                </div>"#,
                ip = escape_html(ip),
                port = port,
                svg = s,
                url = escape_html(&u),
            ));
        }
        format!(
            r#"<details class="extra-nets">
                <summary>Другие сети (VPN / доп. интерфейсы: {cnt})</summary>
                <div class="grid" style="margin-top:14px">{items}</div>
            </details>"#,
            cnt = extra_ips.len(),
            items = items
        )
    };

    let status_badge = if enabled {
        r#"<span class="badge ok">Сервер активен</span>"#
    } else {
        r#"<span class="badge off">Сервер на паузе (включите в трее)</span>"#
    };
    let ip_changed_banner = if ip_changed {
        let old_label = escape_html(old_ip.unwrap_or("прежний"));
        let new_label = escape_html(primary_ip);
        format!(
            r#"<div class="ip-alert">
                <b>Локальный IP компьютера изменился ({old_label} → {new_label})!</b><br>
                Отсканируйте QR-код на телефоне заново, чтобы обновить адрес. Чтобы это больше не повторялось — закрепите постоянный IP в роутере по инструкции ниже.
            </div>"#,
            old_label = old_label,
            new_label = new_label
        )
    } else {
        String::new()
    };

    let gw_html = match net.gateway_ip.as_deref() {
        Some(gw) => format!(
            r#"<a href="http://{gw}" target="_blank" style="color:#58a6ff">http://{gw}</a>"#,
            gw = escape_html(gw)
        ),
        None => "<code>192.168.0.1</code> или <code>192.168.1.1</code>".to_string(),
    };
    let mac_html = net
        .mac_addr
        .as_deref()
        .map(escape_html)
        .unwrap_or_else(|| "см. в настройках сети".to_string());
    let router_open_attr = if ip_changed { " open" } else { "" };
    let router_cls = if ip_changed {
        "extra-nets router-highlight"
    } else {
        "extra-nets"
    };
    let router_help_block = format!(
        r#"<details class="{cls}"{open_attr}>
            <summary>Как закрепить постоянный IP компьютера в роутере</summary>
            <div style="margin-top:12px;font-size:13px;color:#8b949e;line-height:1.6">
              1. Откройте настройки роутера в браузере: {gw_html}<br>
              2. Перейдите в раздел <b>LAN / DHCP → Резервация IP (DHCP Reservation / Привязка MAC и IP)</b>.<br>
              3. Добавьте правило с данными этого компьютера:<br>
              &nbsp;&nbsp;• <b>IP-адрес:</b> <code>{ip_esc}</code><br>
              &nbsp;&nbsp;• <b>MAC-адрес:</b> <code>{mac_html}</code>
            </div>
        </details>"#,
        cls = router_cls,
        open_attr = router_open_attr,
        gw_html = gw_html,
        ip_esc = escape_html(primary_ip),
        mac_html = mac_html,
    );

    let heading = match device_name {
        Some(n) => format!("Подключение устройства: {}", escape_html(n)),
        None => "Подключение смартфона к PC Control".to_string(),
    };

    let device_block = if let Some(did) = device_id {
        let dname = escape_html(device_name.unwrap_or("Мой телефон"));
        let did_esc = escape_html(did);
        format!(
            r#"<div class="dev-box">
                <label for="devName">Название устройства (если не менять — будет «Мой телефон»):</label>
                <div class="dev-row">
                  <input type="text" id="devName" value="{dname}" placeholder="Мой телефон">
                  <button type="button" onclick="saveDevName()">Сохранить</button>
                </div>
                <div class="dev-wait" id="devWait">Ожидание сканирования QR-кода... После входа на телефоне эта страница автоматически вернётся в пульт.</div>
            </div>
            <script>
              const devId = "{did_esc}";
              let timer = null;
              async function saveDevName() {{
                const name = document.getElementById('devName').value.trim() || 'Мой телефон';
                await fetch('/api/devices/rename', {{
                  method: 'POST',
                  headers: {{'Content-Type':'application/json'}},
                  body: JSON.stringify({{ id: devId, name }})
                }});
              }}
              document.getElementById('devName').addEventListener('change', saveDevName);
              setInterval(async () => {{
                try {{
                  const r = await fetch('/api/devices/status?id=' + encodeURIComponent(devId));
                  if (r.ok) {{
                    const d = await r.json();
                    if (d.activated) {{
                      await saveDevName();
                      location.replace('/');
                    }}
                  }}
                }} catch (e) {{}}
              }}, 1500);
            </script>"#,
            dname = dname,
            did_esc = did_esc,
        )
    } else {
        String::new()
    };

    format!(
        r#"<!doctype html>
<html lang="ru">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>PC Control — Подключение</title>
<style>
  body {{
    margin: 0; padding: 24px; background: #0d1117; color: #e6edf3;
    font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
  }}
  .wrap {{ max-width: 720px; margin: 0 auto; }}
  .head {{ display: flex; align-items: center; justify-content: space-between; flex-wrap: wrap; gap: 12px; margin-bottom: 18px; }}
  h1 {{ margin: 0; font-size: 21px; }}
  .badge {{ font-size: 13px; padding: 6px 12px; border-radius: 999px; font-weight: 600; }}
  .badge.ok {{ background: #1a472a; color: #56d364; border: 1px solid #2ea043; }}
  .badge.off {{ background: #491a1a; color: #ff7b72; border: 1px solid #da3633; }}
  .note {{
    background: #161b22; border: 1px solid #30363d; border-radius: 12px;
    padding: 14px 16px; margin-bottom: 18px; font-size: 14px; color: #8b949e; line-height: 1.5;
  }}
  .note b {{ color: #e6edf3; }}
  .grid {{ display: grid; grid-template-columns: repeat(auto-fit, minmax(250px, 1fr)); gap: 16px; }}
  .qr-card {{
    background: #161b22; border: 1px solid #30363d; border-radius: 14px;
    padding: 18px; text-align: center;
  }}
  .qr-card.main {{ max-width: 360px; margin: 0 auto; border-color: #2b456b; }}
  .qr-ip {{ font-size: 15px; font-weight: 700; margin-bottom: 12px; color: #58a6ff; }}
  .qr-box {{ display: inline-block; background: #fff; padding: 12px; border-radius: 12px; }}
  .qr-url {{ margin-top: 12px; word-break: break-all; font-size: 11px; color: #8b949e; }}
  .extra-nets {{
    margin-top: 18px; background: #161b22; border: 1px solid #30363d;
    border-radius: 12px; padding: 12px 16px;
  }}
  .extra-nets summary {{ cursor: pointer; font-weight: 600; font-size: 13px; color: #8b949e; }}
  .actions {{ margin-top: 18px; display: flex; gap: 10px; flex-wrap: wrap; align-items: center; justify-content: center; }}
  button, .btn-link {{
    padding: 10px 16px; border-radius: 10px; border: 1px solid #30363d;
    background: #21262d; color: #e6edf3; font-weight: 600; cursor: pointer;
    text-decoration: none; font-size: 14px; display: inline-block;
  }}
  .btn-primary {{ background: #1f6feb; border-color: #1f6feb; color: #fff; }}
  button:hover, .btn-link:hover {{ opacity: .9; }}
  .dev-box {{
    background: #161b22; border: 1px solid #2b456b; border-radius: 12px;
    padding: 14px 16px; margin-bottom: 18px;
  }}
  .dev-box label {{ display: block; font-size: 13px; color: #8b949e; margin-bottom: 8px; }}
  .dev-row {{ display: flex; gap: 8px; }}
  .dev-row input {{
    flex: 1; padding: 10px 12px; border-radius: 10px; border: 1px solid #30363d;
    background: #0d1117; color: #e6edf3; font-size: 14px; outline: none;
  }}
  .dev-wait {{ margin-top: 10px; font-size: 12px; color: #58a6ff; }}
  .ip-alert {{
    background: #2b2111; border: 1px solid #9e6a03; color: #f2cc60;
    border-radius: 12px; padding: 14px 16px; margin-bottom: 18px; font-size: 14px; line-height: 1.5;
  }}
  .router-highlight {{ border-color: #9e6a03 !important; background: #1c1912 !important; }}
  .router-highlight summary {{ color: #f2cc60 !important; }}
</style>
</head>
<body>
<div class="wrap">
  <div class="head">
    <h1>{heading}</h1>
    {status_badge}
  </div>
  {ip_changed_banner}
  <div class="note">
    1. Отсканируйте QR-код камерой телефона (в домашнем Wi-Fi) и откройте ссылку в <b>Google Chrome</b>.<br>
    2. Вход выполнится автоматически — токен сохранится в защищённую <b>HttpOnly cookie</b>.<br>
    3. Страница <code>/qr</code> доступна только локально с этого ПК (<code>127.0.0.1</code>).<br>
    4. Если Windows спросила разрешение на доступ к сети — выберите <b>Частные сети</b> и нажмите Разрешить.<br>
    5. Токен для ручного ввода: <code>{token_html}</code>
  </div>
  {device_block}
  {main_card}
  {router_help_block}
  {extra_block}
  <div class="actions">
    <a class="btn-link btn-primary" href="/auth?token={token_html}">Открыть пульт на этом ПК</a>
    <a class="btn-link" href="/">← Назад в пульт</a>
    <form method="POST" action="/qr/rotate">
      <button type="submit">Сбросить общий токен</button>
    </form>
  </div>
</div>
</body>
</html>"#,
        heading = heading,
        status_badge = status_badge,
        ip_changed_banner = ip_changed_banner,
        device_block = device_block,
        main_card = main_card,
        router_help_block = router_help_block,
        extra_block = extra_block,
        token_html = escape_html(token)
    )
}

pub const LOGIN_HTML: &str = r###"<!doctype html>
<html lang="ru">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1,maximum-scale=1">
<meta name="theme-color" content="#0d1117">
<title>PC Control — Вход</title>
<style>
  body {
    margin: 0; min-height: 100vh; display: flex; align-items: center; justify-content: center;
    padding: 18px; background: #0d1117; color: #e6edf3;
    font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
  }
  .card {
    width: 100%; max-width: 380px; background: #161b22; border: 1px solid #30363d;
    border-radius: 16px; padding: 22px;
  }
  h1 { margin: 0 0 8px; font-size: 20px; }
  p { margin: 0 0 16px; font-size: 13px; color: #8b949e; line-height: 1.45; }
  input {
    width: 100%; box-sizing: border-box; padding: 12px; border-radius: 10px;
    border: 1px solid #30363d; background: #0d1117; color: #e6edf3;
    font-size: 15px; margin-bottom: 12px; outline: none;
  }
  input:focus { border-color: #58a6ff; }
  button {
    width: 100%; padding: 12px; border: 0; border-radius: 10px;
    background: #1f6feb; color: #fff; font-size: 15px; font-weight: 600; cursor: pointer;
  }
  .err { color: #ff7b72; font-size: 13px; margin-top: 10px; display: none; }
</style>
</head>
<body>
  <div class="card">
    <h1>PC Control</h1>
    <p>Отсканируйте QR-код из трея на ПК или введите токен доступа вручную.</p>
    <input type="password" id="tok" placeholder="Токен доступа..." autocomplete="current-password">
    <button onclick="doLogin()">Войти</button>
    <div class="err" id="err"></div>
  </div>
<script>
async function doLogin() {
  const token = document.getElementById('tok').value.trim();
  const err = document.getElementById('err');
  err.style.display = 'none';
  try {
    const r = await fetch('/api/login', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ token })
    });
    if (r.ok) {
      location.replace('/');
    } else {
      const d = await r.json().catch(() => ({}));
      err.textContent = d.error || 'Неверный токен';
      err.style.display = 'block';
    }
  } catch (e) {
    err.textContent = 'Ошибка соединения';
    err.style.display = 'block';
  }
}
document.getElementById('tok').addEventListener('keydown', e => { if (e.key === 'Enter') doLogin(); });
</script>
</body>
</html>"###;

pub const DASHBOARD_HTML: &str = r###"<!doctype html>
<html lang="ru">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1,maximum-scale=5,user-scalable=yes">
<meta name="theme-color" content="#0d1117">
<meta name="apple-mobile-web-app-capable" content="yes">
<meta name="apple-mobile-web-app-status-bar-style" content="black-translucent">
<link rel="manifest" href="/manifest.json">
<link rel="icon" href="/icon.png">
<link rel="apple-touch-icon" href="/icon.png">
<title>PC Control</title>
<style>
  :root {
    --bg: #0d1117;
    --card: #161b22;
    --inset: #0f141b;
    --border: #2b323b;
    --text: #e6edf3;
    --muted: #8b949e;
    --accent: #4493f8;
    --danger: #d9383a;
    --warn: #c68416;
    --ok: #2ea043;
  }
  * { box-sizing: border-box; }
  body {
    margin: 0; padding: 14px 14px 32px;
    background: var(--bg); color: var(--text);
    font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
    max-width: 540px; margin-inline: auto;
  }
  header {
    display: flex; align-items: center; justify-content: space-between;
    margin-bottom: 12px; padding: 2px 2px;
  }
  .brand { display: flex; align-items: center; gap: 10px; }
  .dot {
    width: 10px; height: 10px; border-radius: 50%; background: var(--ok);
    box-shadow: 0 0 0 3px rgba(46,160,67,.2); transition: background .2s, box-shadow .2s;
  }
  .dot.offline {
    background: var(--danger);
    box-shadow: 0 0 0 3px rgba(217,56,58,.25);
  }
  button:disabled { opacity: .45; cursor: not-allowed; pointer-events: none; }
  h1 { font-size: 18px; margin: 0; font-weight: 700; letter-spacing: -.01em; }
  .pill {
    font-size: 12px; color: var(--muted); background: var(--card);
    border: 1px solid var(--border); border-radius: 999px; padding: 5px 11px;
  }
  .card {
    background: var(--card); border: 1px solid var(--border);
    border-radius: 16px; padding: 14px; margin-bottom: 12px;
  }
  .card-title {
    font-size: 11px; font-weight: 700; text-transform: uppercase; letter-spacing: .07em;
    color: var(--muted); margin-bottom: 10px; display: flex; justify-content: space-between; align-items: center;
  }
  .grid { display: grid; grid-template-columns: 1fr 1fr; gap: 10px; }
  .stat {
    background: var(--inset); border: 1px solid var(--border);
    border-radius: 12px; padding: 11px;
  }
  .stat.full { grid-column: 1 / -1; }
  .stat-label { font-size: 12px; color: var(--muted); }
  .stat-val { font-size: 21px; font-weight: 700; margin-top: 3px; font-variant-numeric: tabular-nums; }
  .stat-sub { font-size: 11px; color: var(--muted); margin-top: 3px; }
  .bar { height: 5px; background: #21262d; border-radius: 4px; overflow: hidden; margin-top: 7px; }
  .bar > div { height: 100%; background: var(--accent); transition: width .25s ease; }
  .row { display: flex; gap: 8px; flex-wrap: wrap; }
  button, select, input[type="search"], textarea {
    padding: 11px 12px; border: 0; border-radius: 11px; font-size: 14px;
    color: var(--text); background: #21262d; touch-action: manipulation;
  }
  button {
    flex: 1; min-width: 100px; font-weight: 600; cursor: pointer;
    border: 1px solid rgba(255,255,255,.06);
  }
  select { flex: 0 0 auto; border: 1px solid var(--border); font-weight: 600; }
  input[type="search"], textarea {
    width: 100%; background: var(--inset); border: 1px solid var(--border);
    margin-bottom: 10px; outline: none; font-family: inherit;
  }
  input[type="search"]:focus, textarea:focus { border-color: var(--accent); }
  button:active { opacity: .82; transform: scale(.985); }
  .btn-primary { background: #1f6feb; color: #fff; }
  .btn-danger { background: var(--danger); color: #fff; }
  .btn-warn { background: var(--warn); color: #fff; }
  .btn-ok { background: var(--ok); color: #fff; }
  .btn-xs { flex: 0 0 auto; min-width: auto; padding: 5px 9px; font-size: 12px; border-radius: 8px; }
  .shot-wrap {
    margin-top: 10px; display: none; position: relative;
    cursor: zoom-in; border-radius: 12px; overflow: hidden; border: 1px solid var(--border);
  }
  .shot-wrap img { width: 100%; display: block; }
  .shot-hint {
    position: absolute; bottom: 8px; right: 8px;
    background: rgba(13,17,23,.85); color: #fff; font-size: 11px;
    padding: 4px 9px; border-radius: 7px; border: 1px solid var(--border);
  }
  .msg {
    font-size: 13px; padding: 10px 12px; border-radius: 11px;
    background: #162030; border: 1px solid #2b456b; color: #cfe2ff;
    margin-bottom: 12px; display: none;
  }
  .toggle { display: flex; align-items: center; gap: 6px; font-size: 12px; color: var(--muted); }
  .list-box { max-height: 240px; overflow-y: auto; display: flex; flex-direction: column; gap: 6px; }
  .app-item {
    display: flex; align-items: center; justify-content: space-between; gap: 8px;
    background: var(--inset); border: 1px solid var(--border); border-radius: 10px; padding: 8px 10px;
  }
  .app-ico { width: 22px; height: 22px; border-radius: 5px; flex: 0 0 22px; object-fit: contain; }
  .app-info { min-width: 0; flex: 1; }
  .app-name { font-size: 13px; font-weight: 600; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .app-sub { font-size: 11px; color: var(--muted); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .badge {
    display: inline-block; font-size: 10px; padding: 1px 6px; border-radius: 999px;
    background: #1f6feb33; color: #79c0ff; margin-left: 5px; vertical-align: middle;
  }
  .badge.tray { background: #30363d; color: #8b949e; }
  .tiles-group-title {
    font-size: 11px; color: var(--muted); text-transform: uppercase; letter-spacing: .05em; margin: 10px 0 6px;
  }
  .tiles-group-title:first-child { margin-top: 0; }
  .tiles-grid { display: grid; grid-template-columns: repeat(3, 1fr); gap: 8px; }
  .tile-btn {
    display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 6px;
    padding: 10px 6px; background: var(--inset); border: 1px solid var(--border); border-radius: 11px;
    min-width: 0; min-height: 76px; text-align: center;
  }
  .tile-btn img { width: 30px; height: 30px; object-fit: contain; }
  .tile-btn span {
    font-size: 11px; font-weight: 500; line-height: 1.2; width: 100%;
    display: -webkit-box; -webkit-line-clamp: 2; -webkit-box-orient: vertical; overflow: hidden;
  }
  .start-grid { display: grid; grid-template-columns: 1fr 1fr; gap: 8px; max-height: 260px; overflow-y: auto; }
  .start-btn {
    display: flex; align-items: center; gap: 8px; text-align: left; padding: 9px 10px;
    font-size: 13px; font-weight: 500; background: var(--inset); border: 1px solid var(--border);
    border-radius: 10px; min-width: 0;
  }
  .start-btn img { width: 20px; height: 20px; flex: 0 0 20px; object-fit: contain; }
  .start-btn span { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }

  details {
    background: var(--card); border: 1px solid var(--border);
    border-radius: 14px; padding: 12px 14px; margin-bottom: 10px;
  }
  summary {
    cursor: pointer; font-size: 13px; font-weight: 600; color: var(--text);
    list-style: none; display: flex; justify-content: space-between; align-items: center;
  }
  summary::-webkit-details-marker { display: none; }
  summary::after { content: "▾"; color: var(--muted); font-size: 14px; }
  details[open] summary::after { content: "▴"; }
  .mod-list { margin-top: 12px; display: flex; flex-direction: column; gap: 8px; }
  .mod-row {
    display: flex; align-items: center; justify-content: space-between;
    padding: 9px 10px; background: var(--inset); border: 1px solid var(--border); border-radius: 10px;
    font-size: 13px;
  }
  .mod-row input[type="checkbox"] { width: 18px; height: 18px; accent-color: var(--accent); }
  .guide { margin-top: 10px; font-size: 13px; color: var(--muted); line-height: 1.55; }
  .guide b { color: var(--text); }

  .lightbox {
    display: none; position: fixed; inset: 0; z-index: 9999;
    background: rgba(8, 10, 14, 0.96); flex-direction: column;
  }
  .lightbox.open { display: flex; }
  .lb-bar {
    display: flex; align-items: center; gap: 8px; padding: 10px 12px;
    background: #141821; border-bottom: 1px solid var(--border);
  }
  .lb-bar button { padding: 8px 10px; font-size: 13px; min-width: auto; }
  .lb-title { flex: 1; font-size: 12px; color: var(--muted); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .lb-stage {
    flex: 1; overflow: auto; display: flex; align-items: center; justify-content: center;
    padding: 8px; -webkit-overflow-scrolling: touch;
  }
  .lb-stage.zoom100 { align-items: flex-start; justify-content: flex-start; }
  .lb-stage img { max-width: 100%; max-height: 100%; object-fit: contain; border-radius: 4px; }
  .lb-stage.zoom100 img { max-width: none; max-height: none; }
</style>
</head>
<body>
  <header>
    <div class="brand">
      <span class="dot" id="connDot"></span>
      <h1>PC Control</h1>
      <span class="pill" id="verBadge">v--</span>
    </div>
    <span class="pill" id="uptime">Uptime: --</span>
  </header>

  <div class="card" id="updateBanner" style="display:none;border-color:#2b456b;background:#162030">
    <div style="display:flex;align-items:center;justify-content:space-between;gap:10px;flex-wrap:wrap">
      <div style="font-size:13px" id="updateText">Доступно обновление</div>
      <button class="btn-primary btn-xs" id="updateBtn" onclick="triggerUpdate()">Скачать, а затем установить обновление</button>
    </div>
  </div>

  <div class="msg" id="msg"></div>

  <div class="card">
    <div class="card-title">
      <span>Ресурсы и температура</span>
      <label class="toggle"><input type="checkbox" id="autoRefresh" checked> Авто (5с)</label>
    </div>
    <div class="grid">
      <div class="stat">
        <div class="stat-label">CPU</div>
        <div class="stat-val" id="cpuVal">--%</div>
        <div class="stat-sub" id="cpuSub">Ядер: --</div>
        <div class="bar"><div id="cpuBar" style="width:0%"></div></div>
      </div>
      <div class="stat">
        <div class="stat-label">RAM</div>
        <div class="stat-val" id="ramVal">--%</div>
        <div class="stat-sub" id="ramSub">-- / -- ГБ</div>
        <div class="bar"><div id="ramBar" style="width:0%"></div></div>
      </div>
      <div class="stat" id="gpuCard">
        <div class="stat-label" id="gpuTitle">GPU</div>
        <div class="stat-val" id="gpuTemp">--°C</div>
        <div class="stat-sub" id="gpuSub">--</div>
        <div class="bar"><div id="gpuBar" style="width:0%"></div></div>
      </div>
      <div class="stat" id="netCard" style="display:none">
        <div class="stat-label">Сеть</div>
        <div class="stat-val" id="netDown">↓ 0 КБ/с</div>
        <div class="stat-sub" id="netUp">↑ 0 КБ/с</div>
      </div>
    </div>
    <div class="row" style="margin-top:10px">
      <button id="refreshBtn" onclick="refreshStats()">Обновить</button>
    </div>
  </div>

  <div class="card">
    <div class="card-title"><span>Питание и экран</span></div>
    <div class="row">
      <select id="shutdownDelay" aria-label="Таймер">
        <option value="10" selected>10 сек</option>
        <option value="900">15 мин</option>
        <option value="1800">30 мин</option>
        <option value="3600">60 мин</option>
      </select>
      <button class="btn-danger" onclick="confirmShutdown()">Выключить</button>
      <button class="btn-warn" onclick="confirmPower('reboot', 'Перезагрузить ПК через 10 секунд?')">Рестарт</button>
    </div>
    <div class="row" style="margin-top:8px">
      <button onclick="sendPower('lock')">Блок (Win+L)</button>
      <button onclick="sendPower('monitor_off')">Выкл. монитор</button>
    </div>
    <div class="row" style="margin-top:8px">
      <button onclick="confirmPower('sleep', 'Перевести ПК в спящий режим?')">Сон</button>
      <button class="btn-ok" onclick="sendPower('cancel')">Отменить таймер</button>
    </div>
  </div>

  <div class="card" id="modScreenshot" style="display:none">
    <div class="card-title"><span>Экран</span></div>
    <div class="row">
      <select id="shotFmt" aria-label="Формат">
        <option value="jpeg" selected>JPG (быстро)</option>
        <option value="png">PNG (чётко)</option>
      </select>
      <button class="btn-primary" onclick="takeScreenshot()">Снять экран</button>
      <button id="dlBtn" style="display:none" onclick="downloadScreenshot()">Скачать</button>
    </div>
    <div class="shot-wrap" id="shotWrap" onclick="openLightbox()">
      <img id="shotImg" alt="Скриншот">
      <span class="shot-hint">Нажмите для просмотра во весь экран</span>
    </div>
  </div>

  <div class="card" id="modClipboard" style="display:none">
    <div class="card-title"><span>Буфер обмена (Телефон ↔ ПК)</span></div>
    <textarea id="clipText" rows="2" placeholder="Введите текст или ссылку для ПК..."></textarea>
    <div class="row">
      <button class="btn-primary" onclick="sendClipboard()">На ПК</button>
      <button onclick="readClipboard()">С ПК</button>
      <button onclick="copyLocalClip()">Копировать</button>
    </div>
  </div>

  <div class="card" id="modRunning" style="display:none">
    <div class="card-title">
      <span>Открытые приложения</span>
      <span id="appsCount">0</span>
    </div>
    <div class="list-box" id="runningBox"></div>
  </div>

  <div class="card" id="modStart" style="display:none">
    <div class="card-title">
      <span>Пуск (закреплённые и поиск)</span>
      <button class="btn-xs" onclick="loadStartApps(true)">Обновить</button>
    </div>
    <input type="search" id="appSearch" placeholder="Поиск программы..." oninput="filterStartApps()">
    <div id="startBox"></div>
  </div>

  <div class="card">
    <div class="card-title">
      <span>Подключённые устройства</span>
      <button class="btn-xs btn-primary" id="addDevBtn" style="display:none" onclick="addDevicePrompt()">+ Добавить устройство</button>
    </div>
    <div class="list-box" id="devicesBox"><div class="stat-sub">Нет добавленных устройств</div></div>
  </div>

  <details>
    <summary>Настройки модулей (вкл / выкл без нагрузки)</summary>
    <div class="mod-list">
      <label class="mod-row"><span>Скриншот экрана</span><input type="checkbox" id="sw_screenshot" onchange="saveModules()"></label>
      <label class="mod-row"><span>Скорость сети</span><input type="checkbox" id="sw_network" onchange="saveModules()"></label>
      <label class="mod-row"><span>Буфер обмена</span><input type="checkbox" id="sw_clipboard" onchange="saveModules()"></label>
      <label class="mod-row"><span>Открытые приложения</span><input type="checkbox" id="sw_running_apps" onchange="saveModules()"></label>
      <label class="mod-row"><span>Быстрый запуск (Пуск)</span><input type="checkbox" id="sw_start_menu" onchange="saveModules()"></label>
    </div>
  </details>

  <details>
    <summary>Настройки</summary>
    <div class="mod-list">
      <label class="mod-row"><span>Автозапуск вместе с Windows</span><input type="checkbox" id="sw_autostart" onchange="saveModules()"></label>
      <label class="mod-row"><span>Открывать панель управления на ПК даже когда добавлено устройство</span><input type="checkbox" id="sw_open_on_start" onchange="saveModules()"></label>
      <label class="mod-row"><span>Автообновление при запуске</span><input type="checkbox" id="sw_auto_update" onchange="saveModules()"></label>
    </div>
  </details>

  <details>
    <summary>Как вынести на экран телефона (Chrome)</summary>
    <div class="guide">
      1. Откройте этот пульт в браузере <b>Google Chrome</b> на смартфоне.<br>
      2. Нажмите на меню <b>⋮</b> (три точки в правом верхнем углу).<br>
      3. Выберите <b>«Добавить на гл. экран»</b> → <b>«Установить»</b> (или <b>«Добавить»</b>).<br>
      4. На рабочем столе телефона появится иконка <b>PC Control</b> — она будет открываться как отдельное приложение без адресной строки.
    </div>
  </details>

  <div class="lightbox" id="lightbox" onclick="if(event.target.id==='lbStage') closeLightbox()">
    <div class="lb-bar">
      <span class="lb-title" id="lbTitle">Скриншот</span>
      <button onclick="toggleZoom()" id="zoomBtn">1:1</button>
      <button class="btn-primary" onclick="takeScreenshot()">Обновить</button>
      <button onclick="downloadScreenshot()">Скачать</button>
      <button class="btn-danger" onclick="closeLightbox()">✕</button>
    </div>
    <div class="lb-stage" id="lbStage">
      <img id="lbImg" alt="Полноэкранный скриншот" ondblclick="toggleZoom()">
    </div>
  </div>

<script>
let currentModules = { screenshot: true, network: false, clipboard: false, running_apps: false, start_menu: false };
let startLoaded = false;

function esc(s) {
  return String(s || '').replace(/[&<>"']/g, c => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
}

function showMsg(text) {
  const el = document.getElementById('msg');
  el.textContent = text;
  el.style.display = 'block';
}

function fmtUptime(sec) {
  const h = Math.floor(sec / 3600);
  const m = Math.floor((sec % 3600) / 60);
  return `${h}ч ${m}м`;
}

function fmtSpeed(bps) {
  if (bps >= 1024 * 1024) return (bps / (1024 * 1024)).toFixed(1) + ' МБ/с';
  return Math.round(bps / 1024) + ' КБ/с';
}

function fmtRem(sec) {
  if (sec >= 60) return Math.ceil(sec / 60) + ' мин';
  return sec + ' сек';
}

async function apiFetch(url, opts = {}) {
  const r = await fetch(url, opts);
  if (r.status === 401) {
    location.replace('/login');
    throw new Error('Unauthorized');
  }
  return r;
}

function applyModulesUI(m, autoUpd, autostart, openStart) {
  currentModules = m;
  document.getElementById('sw_screenshot').checked = !!m.screenshot;
  document.getElementById('sw_network').checked = !!m.network;
  document.getElementById('sw_clipboard').checked = !!m.clipboard;
  document.getElementById('sw_running_apps').checked = !!m.running_apps;
  document.getElementById('sw_start_menu').checked = !!m.start_menu;
  if (autoUpd !== undefined) document.getElementById('sw_auto_update').checked = !!autoUpd;
  if (autostart !== undefined) document.getElementById('sw_autostart').checked = !!autostart;
  if (openStart !== undefined) document.getElementById('sw_open_on_start').checked = !!openStart;

  document.getElementById('modScreenshot').style.display = m.screenshot ? 'block' : 'none';
  document.getElementById('netCard').style.display = m.network ? 'block' : 'none';
  document.getElementById('gpuCard').classList.toggle('full', !m.network);
  document.getElementById('modClipboard').style.display = m.clipboard ? 'block' : 'none';
  document.getElementById('modRunning').style.display = m.running_apps ? 'block' : 'none';
  document.getElementById('modStart').style.display = m.start_menu ? 'block' : 'none';

  if (m.start_menu && !startLoaded) {
    startLoaded = true;
    loadStartApps(false);
  }
}

async function saveModules() {
  const payload = {
    screenshot: document.getElementById('sw_screenshot').checked,
    network: document.getElementById('sw_network').checked,
    clipboard: document.getElementById('sw_clipboard').checked,
    running_apps: document.getElementById('sw_running_apps').checked,
    start_menu: document.getElementById('sw_start_menu').checked,
    auto_update: document.getElementById('sw_auto_update').checked,
    autostart: document.getElementById('sw_autostart').checked,
    open_on_start_with_devices: document.getElementById('sw_open_on_start').checked
  };
  try {
    const r = await apiFetch('/api/modules', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload)
    });
    if (r.ok) {
      const res = await r.json();
      applyModulesUI(res.modules || res, res.auto_update, res.autostart, res.open_on_start_with_devices);
      refreshStats();
    }
  } catch (e) {}
}

async function triggerUpdate() {
  const btn = document.getElementById('updateBtn');
  btn.disabled = true;
  btn.textContent = 'Обновление...';
  try {
    const r = await apiFetch('/api/update', { method: 'POST' });
    const d = await r.json();
    showMsg(d.message || 'Скачиваю и устанавливаю обновление...');
  } catch (e) {
    showMsg('Ошибка обновления');
    btn.disabled = false;
    btn.textContent = 'Скачать, а затем установить обновление';
  }
}

function setOnlineState(online) {
  const dot = document.getElementById('connDot');
  dot.classList.toggle('offline', !online);
  document.querySelectorAll('button').forEach(b => {
    if (b.id !== 'refreshBtn') b.disabled = !online;
  });
  if (!online) {
    showMsg('Нет связи с ПК (компьютер выключен или пропал Wi-Fi)');
  }
}

function renderDevices(devices, isLocal) {
  const addBtn = document.getElementById('addDevBtn');
  const box = document.getElementById('devicesBox');
  addBtn.style.display = isLocal ? 'inline-block' : 'none';
  if (!devices || !devices.length) {
    box.innerHTML = '<div class="stat-sub">Пока нет добавленных устройств</div>';
    return;
  }
  let html = devices.map(dev => {
    const seen = dev.last_seen_unix ? new Date(dev.last_seen_unix * 1000).toLocaleString() : 'ещё не входило';
    const sub = `${dev.last_ip || 'IP неизвестен'} · ${seen}`;
    const curBadge = dev.is_current ? '<span class="badge" style="background:#1a472a;color:#56d364">это устройство</span>' : '';
    const delBtn = isLocal ? `<button class="btn-xs btn-danger" onclick="removeDevice('${esc(dev.id)}')">✕</button>` : '';
    const qrBtn = isLocal ? `<button class="btn-xs" onclick="location.href='/qr?device=${encodeURIComponent(dev.id)}'">QR</button>` : '';
    return `
      <div class="app-item">
        <div class="app-info">
          <div class="app-name">${esc(dev.name)}${curBadge}</div>
          <div class="app-sub">${esc(sub)}</div>
        </div>
        ${qrBtn}
        ${delBtn}
      </div>`;
  }).join('');
  if (devices.some(d => d.is_current)) {
    html += `<div class="row" style="margin-top:8px"><button class="btn-danger" onclick="unlinkSelf()">Отвязать этот телефон</button></div>`;
  }
  box.innerHTML = html;
}

async function unlinkSelf() {
  if (!confirm('Отвязать это устройство от ПК и выйти?')) return;
  try {
    const r = await apiFetch('/api/devices/unlink', { method: 'POST' });
    if (r.ok) location.replace('/login');
  } catch (e) {}
}

async function addDevicePrompt() {
  try {
    const r = await apiFetch('/api/devices/add', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ name: 'Мой телефон' })
    });
    const d = await r.json();
    if (r.ok && d.id) {
      location.href = '/qr?device=' + encodeURIComponent(d.id);
    } else {
      showMsg(d.error || 'Ошибка добавления');
    }
  } catch (e) {}
}

async function removeDevice(id) {
  if (!confirm('Отозвать доступ у этого устройства?')) return;
  try {
    const r = await apiFetch('/api/devices/remove', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ id })
    });
    if (r.ok) refreshStats();
  } catch (e) {}
}

function renderRunning(running) {
  const box = document.getElementById('runningBox');
  const cnt = document.getElementById('appsCount');
  if (!running || !running.apps) return;
  const winByProc = {};
  (running.windows || []).forEach(w => {
    if (w.pid && !winByProc[w.pid]) winByProc[w.pid] = w.title;
  });
  cnt.textContent = running.apps.length;
  box.innerHTML = running.apps.map(a => {
    const badge = a.has_window ? '<span class="badge">окно</span>' : '<span class="badge tray">фон/трей</span>';
    const sub = a.title ? `${a.title} · ${a.mem_mb} МБ` : `${a.mem_mb} МБ · процессов: ${a.count}`;
    const ico = a.exe ? `<img class="app-ico" src="/api/app-icon?path=${encodeURIComponent(a.exe)}" alt="" onerror="this.style.display='none'">` : '';
    return `
      <div class="app-item">
        ${ico}
        <div class="app-info">
          <div class="app-name">${esc(a.name)}${badge}</div>
          <div class="app-sub">${esc(sub)}</div>
        </div>
        <button class="btn-xs btn-danger" onclick="closeApp('${esc(a.proc)}')">✕</button>
      </div>`;
  }).join('');
}

async function closeApp(proc) {
  if (!confirm(`Закрыть ${proc}?`)) return;
  const r = await apiFetch('/api/close', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ proc })
  });
  const d = await r.json();
  showMsg(d.message || 'Готово');
  setTimeout(refreshStats, 800);
}

let startData = { pinned: [], all: [] };
async function loadStartApps(force = false) {
  const r = await apiFetch('/api/apps' + (force ? '?refresh=1' : ''));
  if (!r.ok) return;
  startData = await r.json();
  filterStartApps();
}

function filterStartApps() {
  const q = (document.getElementById('appSearch').value || '').trim().toLowerCase();
  const box = document.getElementById('startBox');
  if (q) {
    const list = (startData.all || []).filter(a => a.name.toLowerCase().includes(q)).slice(0, 40);
    window._launchTargets = list;
    box.innerHTML = list.length
      ? '<div class="start-grid">' + list.map((a, i) => `<button class="start-btn" onclick="launchApp(${i})"><img src="/api/app-icon?path=${encodeURIComponent(a.path)}" alt="" onerror="this.style.display='none'"><span>${esc(a.name)}</span></button>`).join('') + '</div>'
      : '<div class="stat-sub">Ничего не найдено</div>';
    return;
  }
  const groups = startData.pinned || [];
  if (!groups.length) {
    const fb = (startData.all || []).slice(0, 24);
    window._launchTargets = fb;
    box.innerHTML = '<div class="start-grid">' + fb.map((a, i) => `<button class="start-btn" onclick="launchApp(${i})"><img src="/api/app-icon?path=${encodeURIComponent(a.path)}" alt="" onerror="this.style.display='none'"><span>${esc(a.name)}</span></button>`).join('') + '</div>';
    return;
  }
  const flat = [];
  let html = '';
  groups.forEach(g => {
    html += `<div class="tiles-group-title">${esc(g.name)}</div><div class="tiles-grid">`;
    (g.tiles || []).forEach(t => {
      const idx = flat.length;
      flat.push(t);
      html += `<button class="tile-btn" onclick="launchApp(${idx})"><img src="/api/app-icon?path=${encodeURIComponent(t.path)}" alt="" onerror="this.style.display='none'"><span>${esc(t.name)}</span></button>`;
    });
    html += '</div>';
  });
  window._launchTargets = flat;
  box.innerHTML = html;
}

async function launchApp(idx) {
  const item = (window._launchTargets || [])[idx];
  if (!item || !confirm(`Запустить «${item.name}»?`)) return;
  const r = await apiFetch('/api/launch', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ path: item.path })
  });
  const d = await r.json();
  showMsg(d.message || 'Запущено');
}

async function readClipboard() {
  const r = await apiFetch('/api/clipboard');
  const d = await r.json();
  document.getElementById('clipText').value = d.text || '';
  showMsg(d.text ? 'Буфер ПК загружен' : 'Буфер ПК пуст');
}

async function sendClipboard() {
  const text = document.getElementById('clipText').value;
  const r = await apiFetch('/api/clipboard', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ text })
  });
  const d = await r.json();
  showMsg(d.ok ? 'Скопировано в буфер ПК' : 'Ошибка');
}

async function copyLocalClip() {
  const el = document.getElementById('clipText');
  try { await navigator.clipboard.writeText(el.value); showMsg('Скопировано в буфер телефона'); }
  catch (e) { el.select(); document.execCommand('copy'); showMsg('Скопировано'); }
}

async function refreshStats() {
  try {
    const r = await apiFetch('/api/stats');
    if (!r.ok) { setOnlineState(false); return; }
    setOnlineState(true);
    const d = await r.json();
    if (d.version) document.getElementById('verBadge').textContent = 'v' + d.version;
    if (d.modules) applyModulesUI(d.modules, d.auto_update, d.autostart, d.open_on_start_with_devices);
    if (d.update && d.update.update_available) {
      document.getElementById('updateBanner').style.display = 'block';
      const stMap = { downloading: 'Скачивание...', installing: 'Установка и перезапуск...' };
      document.getElementById('updateText').textContent = stMap[d.update.status] || (`Доступна версия v${d.update.latest_version}`);
    } else {
      document.getElementById('updateBanner').style.display = 'none';
    }

    document.getElementById('uptime').textContent = 'Uptime: ' + fmtUptime(d.uptime_sec);
    document.getElementById('cpuVal').textContent = d.cpu_pct + '%';
    document.getElementById('cpuSub').textContent = 'Ядер: ' + d.cpu_cores;
    document.getElementById('cpuBar').style.width = Math.min(100, d.cpu_pct) + '%';

    document.getElementById('ramVal').textContent = d.ram_pct + '%';
    document.getElementById('ramSub').textContent = `${d.ram_used_gb} / ${d.ram_total_gb} ГБ`;
    document.getElementById('ramBar').style.width = Math.min(100, d.ram_pct) + '%';

    if (d.gpu) {
      document.getElementById('gpuTitle').textContent = d.gpu.name || 'GPU';
      document.getElementById('gpuTemp').textContent = d.gpu.temp_c !== null ? (d.gpu.temp_c + '°C') : '--';
      document.getElementById('gpuSub').textContent = `${d.gpu.load_pct ?? '--'}% · ${d.gpu.vram_used_mb ?? '--'}/${d.gpu.vram_total_mb ?? '--'} МБ`;
      document.getElementById('gpuBar').style.width = Math.min(100, d.gpu.load_pct || 0) + '%';
    } else {
      document.getElementById('gpuTemp').textContent = 'N/A';
      document.getElementById('gpuSub').textContent = 'Нет данных GPU';
    }

    if (d.net) {
      document.getElementById('netDown').textContent = '↓ ' + fmtSpeed(d.net.down_bps || 0);
      document.getElementById('netUp').textContent = '↑ ' + fmtSpeed(d.net.up_bps || 0);
    }

    if (d.running) renderRunning(d.running);
    renderDevices(d.devices || [], !!d.is_local);

    if (d.power_pending) {
      showMsg(`Активен таймер (${d.power_pending}): осталось ${fmtRem(d.power_remaining_sec)}.`);
    }
  } catch (e) {
    setOnlineState(false);
  }
}

let lastShotUrl = null;
let lastShotExt = 'jpg';
async function takeScreenshot() {
  const fmt = document.getElementById('shotFmt').value;
  showMsg('Снимаю экран...');
  try {
    const r = await apiFetch('/api/screenshot?fmt=' + encodeURIComponent(fmt) + '&ts=' + Date.now());
    if (!r.ok) {
      const err = await r.json().catch(() => ({}));
      showMsg('Ошибка: ' + (err.error || r.status));
      return;
    }
    lastShotExt = fmt === 'png' ? 'png' : 'jpg';
    const blob = await r.blob();
    if (lastShotUrl) URL.revokeObjectURL(lastShotUrl);
    lastShotUrl = URL.createObjectURL(blob);
    document.getElementById('shotImg').src = lastShotUrl;
    document.getElementById('lbImg').src = lastShotUrl;
    document.getElementById('lbTitle').textContent = 'Скриншот ' + new Date().toLocaleTimeString();
    document.getElementById('shotWrap').style.display = 'block';
    document.getElementById('dlBtn').style.display = 'block';
    document.getElementById('msg').style.display = 'none';
  } catch (e) {
    showMsg('Ошибка: ' + e.message);
  }
}

function openLightbox() { if (lastShotUrl) document.getElementById('lightbox').classList.add('open'); }
function closeLightbox() { document.getElementById('lightbox').classList.remove('open'); }
function toggleZoom() {
  const st = document.getElementById('lbStage');
  const zoomed = st.classList.toggle('zoom100');
  document.getElementById('zoomBtn').textContent = zoomed ? 'Вписать' : '1:1';
}
function downloadScreenshot() {
  if (!lastShotUrl) return;
  const a = document.createElement('a');
  a.href = lastShotUrl;
  a.download = 'pc_screen_' + new Date().toISOString().slice(0,19).replace(/[:T]/g,'-') + '.' + lastShotExt;
  a.click();
}
function confirmShutdown() {
  const sec = parseInt(document.getElementById('shutdownDelay').value, 10) || 10;
  const label = sec >= 60 ? `${sec / 60} мин` : `${sec} сек`;
  if (confirm(`Выключить ПК через ${label}?`)) sendPower('shutdown', sec);
}
function confirmPower(action, text) { if (confirm(text)) sendPower(action); }
async function sendPower(action, delaySec = 10) {
  const r = await apiFetch('/api/power', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ action, delay_sec: delaySec })
  });
  const d = await r.json();
  showMsg(d.message || 'Готово');
}

document.addEventListener('keydown', e => { if (e.key === 'Escape') closeLightbox(); });
refreshStats();
setInterval(() => {
  if (document.getElementById('autoRefresh').checked && !document.hidden) refreshStats();
}, 5000);
</script>
</body>
</html>"###;

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}
